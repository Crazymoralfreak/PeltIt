// SPDX-License-Identifier: Apache-2.0

//! Writes the settings away from the thread that draws the window.

use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use peltit_settings::Settings;

pub struct Saver {
    queue: Option<Sender<Settings>>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn new(file: PathBuf) -> Self {
        let (queue, incoming) = channel::<Settings>();
        let thread = std::thread::Builder::new()
            .name("settings".into())
            .spawn(move || {
                while let Ok(mut settings) = incoming.recv() {
                    // A dragged slider sends many; the last one counts.
                    while let Ok(newer) = incoming.try_recv() {
                        settings = newer;
                    }
                    if let Err(e) = peltit_settings::save(&file, &settings) {
                        eprintln!("peltit: the settings were not saved: {e}");
                    }
                }
            })
            .ok();
        Self {
            queue: Some(queue),
            thread,
        }
    }

    pub fn save(&self, settings: Settings) {
        if let Some(queue) = &self.queue {
            // The thread ends only with this value.
            let _ = queue.send(settings);
        }
    }
}

impl Drop for Saver {
    /// Waits for the last write.
    fn drop(&mut self) {
        self.queue = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
