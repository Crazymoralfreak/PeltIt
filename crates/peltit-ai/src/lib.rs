// SPDX-License-Identifier: Apache-2.0

//! The neural networks of PeltIt. All of it is optional: what is not
//! downloaded is reported as [`Fault::Missing`], and the rest of the
//! program does without.

pub mod catalog;
pub mod chat;
pub mod comfy;
mod helper;
pub mod install;
mod picture;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use helper::Helper;
use install::Store;
use peltit_worker::protocol::{Answer, Request};

pub use picture::{Enlarge, Holds, Quality};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// This item of the catalogue is not installed.
    Missing(&'static str),
    Network(String),
    /// The file is not the one that the catalogue names.
    Damaged,
    Disk(String),
    /// Bytes that are needed on the disk, and those that are free.
    Room(u64, u64),
    /// The process with the networks could not start, or it broke down.
    Helper(String),
    /// The network itself says no.
    Model(String),
    /// The result would be wider than any texture may be.
    TooLarge,
    Cancelled,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::Missing(id) => {
                let name = catalog::find(id).map_or(*id, |i| i.name);
                write!(f, "{name} is not installed; see `peltit models`")
            }
            Fault::Network(reason) => write!(f, "the download failed: {reason}"),
            Fault::Damaged => write!(f, "the downloaded file is not the expected one"),
            Fault::Disk(reason) => write!(f, "{reason}"),
            Fault::Room(needed, free) => {
                let gb = |b: &u64| *b as f64 / 1e9;
                let (needed, free) = (gb(needed), gb(free));
                write!(
                    f,
                    "{needed:.1} GB are needed on the disk, {free:.1} are free"
                )
            }
            Fault::Helper(reason) => write!(f, "the process with the model failed: {reason}"),
            Fault::Model(reason) => write!(f, "the model failed: {reason}"),
            Fault::TooLarge => write!(f, "the result would be too large"),
            Fault::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for Fault {}

/// How long the process stays when nobody needs it; it holds memory of the
/// graphics card.
const STAY: Duration = Duration::from_secs(60);

pub struct Ai {
    pub store: Store,
    /// PeltIt itself.
    program: PathBuf,
    helper: Arc<Mutex<Option<Helper>>>,
    uses: Arc<AtomicU64>,
}

impl Ai {
    /// `folder` holds what was downloaded.
    pub fn new(folder: PathBuf) -> Self {
        let program = std::env::current_exe().unwrap_or_default();
        Self::with(folder, program)
    }

    pub fn with(folder: PathBuf, program: PathBuf) -> Self {
        Self {
            store: Store::new(folder),
            program,
            helper: Arc::default(),
            uses: Arc::default(),
        }
    }

    /// Ends the process, so its files can be replaced or deleted.
    pub fn rest(&self) {
        *self.helper.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Lends the process for one job. After a failure it is ended.
    fn work<T>(&self, job: impl FnOnce(&mut Helper) -> Result<T, Fault>) -> Result<T, Fault> {
        let mut place = self.helper.lock().unwrap_or_else(PoisonError::into_inner);
        let mut helper = match place.take() {
            Some(helper) => helper,
            None => Helper::start(&self.program)?,
        };
        let done = job(&mut helper)?;
        *place = Some(helper);
        let turn = self.uses.fetch_add(1, Ordering::Relaxed) + 1;
        let (uses, own) = (Arc::clone(&self.uses), Arc::downgrade(&self.helper));
        std::thread::spawn(move || {
            std::thread::sleep(STAY);
            if uses.load(Ordering::Relaxed) == turn
                && let Some(place) = own.upgrade()
            {
                *place.lock().unwrap_or_else(PoisonError::into_inner) = None;
            }
        });
        Ok(done)
    }
}

fn wrong(answer: &Answer, request: &Request) -> Fault {
    Fault::Helper(format!("{answer:?} is no answer to {request:?}"))
}
