// SPDX-License-Identifier: Apache-2.0

//! Starts the process that runs the networks and talks to it.

use std::io::{BufReader, BufWriter};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use peltit_worker::protocol::{self, Answer, Request};

use crate::Fault;

/// How often a waiting call asks whether it is still wanted.
const LOOK: Duration = Duration::from_millis(50);

pub struct Helper {
    child: Mutex<Child>,
    to: BufWriter<ChildStdin>,
    from: BufReader<ChildStdout>,
}

fn broken(e: impl std::fmt::Display) -> Fault {
    Fault::Helper(e.to_string())
}

impl Helper {
    pub fn start(program: &Path) -> Result<Self, Fault> {
        let mut command = Command::new(program);
        command
            .arg(peltit_worker::ARGUMENT)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(NO_WINDOW);
        }
        let mut child = command.spawn().map_err(broken)?;
        let to = child.stdin.take().ok_or(broken("no input"))?;
        let from = child.stdout.take().ok_or(broken("no output"))?;
        Ok(Self {
            child: Mutex::new(child),
            to: BufWriter::with_capacity(1 << 20, to),
            from: BufReader::with_capacity(1 << 20, from),
        })
    }

    /// Asks for something and waits for it. When `go_on` says no, the
    /// process is ended; after an error it is of no more use.
    pub fn ask(
        &mut self,
        request: &Request,
        pixels: &[u16],
        go_on: &(dyn Fn() -> bool + Sync),
    ) -> Result<(Answer, Vec<u16>), Fault> {
        let (done, wait) = mpsc::channel::<()>();
        let child = &self.child;
        let (to, from) = (&mut self.to, &mut self.from);
        let result = std::thread::scope(|scope| {
            scope.spawn(move || {
                while wait.recv_timeout(LOOK) == Err(RecvTimeoutError::Timeout) {
                    if !go_on() {
                        let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
                        let _ = child.kill();
                        return;
                    }
                }
            });
            let result = (|| {
                protocol::send(to, request, pixels)?;
                let answer = protocol::header::<Answer>(from)?
                    .ok_or_else(|| std::io::Error::other("the process has ended"))?;
                let out = protocol::pixels(from, answer.samples())?;
                Ok((answer, out))
            })();
            drop(done);
            result
        });
        if !go_on() {
            return Err(Fault::Cancelled);
        }
        match result.map_err(|e: std::io::Error| broken(e))? {
            (Answer::Failed { reason }, _) => Err(Fault::Model(reason)),
            done => Ok(done),
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let child = self.child.get_mut().unwrap_or_else(PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
    }
}
