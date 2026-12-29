// SPDX-License-Identifier: Apache-2.0

//! The part of PeltIt that runs neural networks. It is the same program,
//! started once more as `peltit --worker`: when a model or a driver fails
//! badly, it takes only this process with it, never the window.

mod denoise;
mod enlarge;
pub mod protocol;

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use ort::environment::Environment;

use denoise::Denoiser;
use enlarge::Model;
use protocol::{Answer, Request};

/// The argument that starts the process.
pub const ARGUMENT: &str = "--worker";

/// Why something could not be done, as the library says it.
#[derive(Debug)]
struct Fault(String);

impl Fault {
    fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    fn of(e: impl std::fmt::Display) -> Self {
        Self(e.to_string())
    }
}

#[derive(Default)]
struct Worker {
    environment: Option<Environment>,
    model: Option<(PathBuf, bool, Model)>,
    denoiser: Option<(PathBuf, Denoiser)>,
}

/// Makes Windows look beside the library for what it needs, before it finds
/// the older DirectML of the system.
#[cfg(windows)]
fn look_beside(file: &Path) {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetDllDirectoryW(path: *const u16) -> i32;
    }
    if let Some(folder) = file.parent() {
        let folder: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the text ends with a zero and lives through the call.
        unsafe { SetDllDirectoryW(folder.as_ptr()) };
    }
}

#[cfg(not(windows))]
fn look_beside(_: &Path) {}

impl Worker {
    fn answer(&mut self, request: Request, pixels: &[u16]) -> Result<(Answer, Vec<u16>), Fault> {
        match request {
            Request::Open {
                runtime,
                model,
                side,
                cpu,
            } => {
                let same = |m: &(PathBuf, bool, Model)| m.0 == model && m.1 == cpu;
                if !self.model.as_ref().is_some_and(same) {
                    self.model = None;
                    look_beside(&runtime);
                    if self.environment.is_none() {
                        self.environment = Some(enlarge::environment(&runtime)?);
                    }
                    let environment = self.environment.as_ref();
                    let environment = environment.ok_or(Fault::new("no runtime"))?;
                    let open = Model::open(environment, &model, side, cpu)?;
                    self.model = Some((model, cpu, open));
                }
                let (_, _, open) = self.model.as_ref().ok_or(Fault::new("no model"))?;
                let answer = Answer::Open {
                    side: open.side,
                    card: open.card,
                };
                Ok((answer, Vec::new()))
            }
            Request::Enlarge { side, shrink } => {
                let (_, _, model) = self.model.as_mut().ok_or(Fault::new("no model"))?;
                let out = model.run(pixels, side, shrink)?;
                Ok((made(&out, model.card), out))
            }
            Request::Denoise {
                library,
                width,
                height,
                channels,
                cpu,
            } => {
                let same = |d: &(PathBuf, Denoiser)| d.0 == library && d.1.is_for(cpu);
                if !self.denoiser.as_ref().is_some_and(same) {
                    self.denoiser = None;
                    look_beside(&library);
                    let new = Denoiser::new(&library, cpu)?;
                    self.denoiser = Some((library, new));
                }
                let (_, own) = self.denoiser.as_ref().ok_or(Fault::new("no library"))?;
                let out = own.run(pixels, width, height, channels)?;
                Ok((made(&out, own.card), out))
            }
        }
    }
}

fn made(out: &[u16], card: bool) -> Answer {
    Answer::Pixels {
        count: out.len(),
        card,
    }
}

fn serve(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    let mut worker = Worker::default();
    while let Some(request) = protocol::header::<Request>(from)? {
        let pixels = protocol::pixels(from, request.samples())?;
        let (answer, out) = worker.answer(request, &pixels).unwrap_or_else(|e| {
            let reason = e.0;
            (Answer::Failed { reason }, Vec::new())
        });
        protocol::send(to, &answer, &out)?;
    }
    Ok(())
}

/// Does what the standard input asks for, until it ends.
pub fn run() -> io::Result<()> {
    let mut from = BufReader::with_capacity(1 << 20, io::stdin().lock());
    let mut to = BufWriter::with_capacity(1 << 20, io::stdout().lock());
    serve(&mut from, &mut to)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn it_answers_without_any_library() {
        let mut asked = Vec::new();
        let enlarge = Request::Enlarge { side: 2, shrink: 1 };
        protocol::send(&mut asked, &enlarge, &[7; 12]).unwrap();
        let denoise = Request::Denoise {
            library: "no such library".into(),
            width: 2,
            height: 1,
            channels: 1,
            cpu: true,
        };
        protocol::send(&mut asked, &denoise, &[1, 2]).unwrap();
        let mut said = Vec::new();
        serve(&mut asked.as_slice(), &mut said).unwrap();
        let mut said = said.as_slice();
        for _ in 0..2 {
            let answer = protocol::header::<Answer>(&mut said).unwrap().unwrap();
            assert!(matches!(answer, Answer::Failed { .. }), "{answer:?}");
        }
        assert!(protocol::header::<Answer>(&mut said).unwrap().is_none());
    }

    #[test]
    fn what_is_too_large_or_no_header_ends_it() {
        let huge = Request::Enlarge {
            side: u32::MAX,
            shrink: 1,
        };
        assert_eq!(huge.samples(), None);
        for asked in [&b"\x04\x00\x00\x00nope"[..], &[0xff; 8]] {
            assert!(serve(&mut { asked }, &mut Vec::new()).is_err());
        }
        serve(&mut io::empty(), &mut Vec::new()).unwrap();
    }

    #[test]
    fn pixels_arrive_as_they_were_sent() {
        let sent: Vec<u16> = (0..1_200_000u32).map(|x| x as u16).collect();
        let mut wire = Vec::new();
        protocol::send(&mut wire, &made(&sent, true), &sent).unwrap();
        let mut wire = wire.as_slice();
        let answer = protocol::header::<Answer>(&mut wire).unwrap().unwrap();
        assert_eq!(protocol::pixels(&mut wire, answer.samples()).unwrap(), sent);
    }
}
