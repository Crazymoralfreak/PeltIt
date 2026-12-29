// SPDX-License-Identifier: Apache-2.0

//! A folder that is watched: the system tells of each change, so nothing
//! runs while nothing happens.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use peltit_mesh::Format;

use crate::files::asset_name;
use crate::run::{Task, assets};

/// How long a file must stay as it is before it is taken: one that is being
/// copied keeps changing.
pub const QUIET: Duration = Duration::from_millis(1500);

enum News {
    Changed(Vec<PathBuf>),
    /// The system lost count of the changes.
    Lost,
    Stop,
}

/// Watches until it is dropped.
pub struct Watch {
    news: Sender<News>,
    thread: Option<JoinHandle<()>>,
    _watcher: RecommendedWatcher,
}

/// The folder of an asset and its name in small letters.
type Group = (PathBuf, String);

fn group(file: &Path) -> Option<Group> {
    Format::of(file)?;
    let folder = file.parent()?.to_owned();
    Some((folder, asset_name(file).to_lowercase()))
}

/// Tells a file from the same one after a change.
fn state(file: &Path) -> Option<(u64, Option<SystemTime>)> {
    let data = std::fs::metadata(file).ok()?;
    Some((data.len(), data.modified().ok()))
}

/// The asset if all its files are whole; an error if it must wait.
fn whole(at: &Group) -> Result<Option<Task>, ()> {
    let mut all = assets(&at.0, false).into_iter();
    let Some(task) = all.find(|t| t.name.to_lowercase() == at.1) else {
        return Ok(None);
    };
    for file in task.models.values() {
        // One that is still written is empty or locked.
        let ready = state(file).is_some_and(|s| s.0 > 0) && std::fs::File::open(file).is_ok();
        if !ready {
            return Err(());
        }
    }
    Ok(Some(task))
}

type States = Vec<(PathBuf, Option<(u64, Option<SystemTime>)>)>;

fn states(task: &Task) -> States {
    let all = task.models.values();
    all.map(|f| (f.clone(), state(f))).collect()
}

impl Watch {
    /// `found` hears of the assets of `folder` that are new or have changed.
    /// What lies in `written` is left out.
    pub fn start(
        folder: &Path,
        deep: bool,
        written: Vec<PathBuf>,
        quiet: Duration,
        mut found: impl FnMut(Vec<Task>) + Send + 'static,
    ) -> Result<Self, String> {
        let fault = |e: notify::Error| e.to_string();
        let (news, incoming) = mpsc::channel();
        let tell = news.clone();
        let handler = move |event: notify::Result<notify::Event>| {
            let news = match event {
                Ok(e) if e.need_rescan() => News::Lost,
                Ok(e) if matches!(e.kind, EventKind::Access(_)) => return,
                Ok(e) => News::Changed(e.paths),
                Err(_) => News::Lost,
            };
            // Fails only once the thread has ended.
            let _ = tell.send(news);
        };
        let mut watcher = notify::recommended_watcher(handler).map_err(fault)?;
        let mode = if deep {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        watcher.watch(folder, mode).map_err(fault)?;
        let folder = folder.to_owned();
        let mut known: HashMap<Group, States> = HashMap::new();
        let place = |task: &Task| task.models.values().next().and_then(|f| group(f));
        for task in assets(&folder, deep) {
            if let Some(at) = place(&task) {
                known.insert(at, states(&task));
            }
        }
        let work = move || {
            let mut waits: HashMap<Group, Instant> = HashMap::new();
            loop {
                let next = waits.values().min().copied();
                let news = match next {
                    None => incoming.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    Some(at) => incoming.recv_timeout(at.saturating_duration_since(Instant::now())),
                };
                let later = Instant::now() + quiet;
                match news {
                    Ok(News::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                    Ok(News::Changed(paths)) => {
                        let mut all: BTreeSet<Group> = BTreeSet::new();
                        for path in paths {
                            if deep && path.is_dir() {
                                // A folder that was moved here comes as one.
                                let inner = assets(&path, true);
                                all.extend(inner.iter().filter_map(place));
                            }
                            all.extend(group(&path));
                        }
                        waits.extend(all.into_iter().map(|g| (g, later)));
                    }
                    Ok(News::Lost) => {
                        let all = assets(&folder, deep);
                        waits.extend(all.iter().filter_map(place).map(|g| (g, later)));
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }
                let now = Instant::now();
                let due: Vec<Group> = waits
                    .iter()
                    .filter(|w| *w.1 <= now)
                    .map(|w| w.0.clone())
                    .collect();
                let mut ready = Vec::new();
                for at in due {
                    let Ok(task) = whole(&at) else {
                        waits.insert(at, later);
                        continue;
                    };
                    waits.remove(&at);
                    let Some(task) = task else {
                        known.remove(&at);
                        continue;
                    };
                    let new = states(&task);
                    if known.get(&at) != Some(&new) && !task.is_in(&written, &folder) {
                        ready.push(task);
                    }
                    known.insert(at, new);
                }
                if !ready.is_empty() {
                    ready.sort_by(|a, b| a.models.values().cmp(b.models.values()));
                    found(ready);
                }
            }
        };
        let thread = std::thread::Builder::new()
            .name("watch".to_owned())
            .spawn(work)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            news,
            thread: Some(thread),
            _watcher: watcher,
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.news.send(News::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn what_comes_and_changes_is_found_once() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_owned();
        let out = folder.join("out");
        std::fs::create_dir(&out).unwrap();
        std::fs::write(folder.join("old.obj"), "v 0 0 0").unwrap();
        let (tell, heard) = mpsc::channel();
        let quiet = Duration::from_millis(300);
        let watch = Watch::start(&folder, true, vec![out.clone()], quiet, move |t| {
            tell.send(t).unwrap();
        })
        .unwrap();
        std::fs::write(folder.join("note.txt"), "x").unwrap();
        std::fs::write(out.join("SM_a.obj"), "v 0 0 0").unwrap();
        // Two parts of one asset that come one after the other.
        std::fs::write(folder.join("a_low.obj"), "v 0 0 0").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(folder.join("a_high.obj"), "v 0 0 0").unwrap();
        let found = heard.recv_timeout(LONG).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].name.as_str(), found[0].models.len()), ("a", 2));
        std::fs::write(folder.join("old.obj"), "v 0 0 0\nv 1 1 1").unwrap();
        assert_eq!(heard.recv_timeout(LONG).unwrap()[0].name, "old");
        let sub = folder.join("deeper");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("b.obj"), "v 0 0 0").unwrap();
        assert_eq!(heard.recv_timeout(LONG).unwrap()[0].name, "b");
        assert!(heard.recv_timeout(Duration::from_millis(900)).is_err());
        drop(watch);
        assert!(heard.recv().is_err());
    }
}
