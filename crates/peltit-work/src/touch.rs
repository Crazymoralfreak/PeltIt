// SPDX-License-Identifier: Apache-2.0

//! A map that is changed in another program. It gets a folder of its own,
//! so whatever picture appears there is its next version: PixelIt writes
//! beside the original unless it is told to write over it.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use peltit_texture::Image;

/// The folder of all such maps, in the folder of the files of a project.
pub const MAPS: &str = "maps";
/// How often a file that cannot be read is tried: it may be half written.
const TRIES: u32 = 10;

/// Whether `path` is a copy that was made here.
pub fn is_copy(path: &Path) -> bool {
    let above = path.parent().and_then(Path::parent);
    let named = |f: &Path| f.file_name().is_some_and(|n| n == MAPS);
    above.is_some_and(named) && path.with_extension("copy").is_file()
}

/// A new folder in `maps` for a file with this name.
pub fn place(maps: &Path, stem: &str) -> Result<PathBuf, String> {
    let fault = |e: std::io::Error| format!("{}: {e}", maps.display());
    fs::create_dir_all(maps).map_err(fault)?;
    for i in 1..100_000 {
        let folder = maps.join(i.to_string());
        match fs::create_dir(&folder) {
            Ok(()) => {
                let file = folder.join(format!("{stem}.png"));
                fs::write(file.with_extension("copy"), "").map_err(fault)?;
                return Ok(file);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(fault(e)),
        }
    }
    Err("no free name for a folder".to_owned())
}

fn ends_as_png(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

/// Copies a picture to a folder of its own as PNG, which PixelIt reads.
pub fn copy(from: &Path, maps: &Path) -> Result<PathBuf, String> {
    let image = Image::read(from).map_err(|e| e.to_string())?;
    let stem = from.file_stem().unwrap_or_default().to_string_lossy();
    let file = place(maps, &stem)?;
    put(from, &image, &file)?;
    Ok(file)
}

/// Writes over `file`, whole or not at all.
fn put(from: &Path, image: &Image, file: &Path) -> Result<(), String> {
    if !ends_as_png(from) {
        return image.write_png(file, true).map_err(|e| e.to_string());
    }
    let temporary = file.with_extension("new");
    let done = fs::copy(from, &temporary).and_then(|_| fs::rename(&temporary, file));
    done.map_err(|e| {
        let _ = fs::remove_file(&temporary);
        format!("{}: {e}", file.display())
    })
}

type State = (u64, Option<SystemTime>);

fn state(file: &Path) -> Option<State> {
    let data = fs::metadata(file).ok()?;
    Some((data.len(), data.modified().ok()))
}

/// The pictures in `folder` and right below it.
fn pictures(folder: &Path, deep: bool, out: &mut HashMap<PathBuf, State>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if deep {
                pictures(&path, false, out);
            }
        } else if path.extension().is_some_and(|e| {
            let e = e.to_string_lossy().to_lowercase();
            peltit_texture::EXTENSIONS.contains(&e.as_str())
        }) && let Some(state) = state(&path)
        {
            out.insert(path, state);
        }
    }
}

enum News {
    Changed,
    Stop,
}

/// Brings new versions of a map until it is dropped.
pub struct Touch {
    news: Sender<News>,
    thread: Option<JoinHandle<()>>,
    _watcher: RecommendedWatcher,
}

impl Touch {
    /// `changed` hears each time `file` has become another picture, or why
    /// the new one could not be taken.
    pub fn start(
        file: &Path,
        quiet: Duration,
        mut changed: impl FnMut(Result<(), String>) + Send + 'static,
    ) -> Result<Self, String> {
        let folder = file.parent().ok_or("no folder")?.to_owned();
        let file = file.to_owned();
        let (news, incoming) = mpsc::channel();
        let tell = news.clone();
        let handler = move |event: notify::Result<notify::Event>| {
            if !event.is_ok_and(|e| matches!(e.kind, EventKind::Access(_))) {
                let _ = tell.send(News::Changed);
            }
        };
        let mut watcher = notify::recommended_watcher(handler).map_err(|e| e.to_string())?;
        watcher
            .watch(&folder, RecursiveMode::Recursive)
            .map_err(|e| e.to_string())?;
        let mut known = HashMap::new();
        pictures(&folder, true, &mut known);
        let work = move || {
            while let Ok(News::Changed) = incoming.recv() {
                let mut tries = 0;
                loop {
                    // Until nothing has happened for a while.
                    match incoming.recv_timeout(quiet) {
                        Ok(News::Changed) => continue,
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(News::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                    }
                    let mut now = HashMap::new();
                    pictures(&folder, true, &mut now);
                    let new = now.iter().filter(|(p, s)| known.get(*p) != Some(*s));
                    let Some((path, _)) = new.max_by_key(|(_, s)| s.1) else {
                        break;
                    };
                    let done = Image::read(path)
                        .map_err(|e| e.to_string())
                        .and_then(|image| {
                            if *path == file {
                                return Ok(());
                            }
                            put(path, &image, &file)
                        });
                    tries += 1;
                    if done.is_err() && tries < TRIES {
                        continue;
                    }
                    if done.is_ok()
                        && let Some(state) = state(&file)
                    {
                        now.insert(file.clone(), state);
                    }
                    known = now;
                    changed(done);
                    break;
                }
            }
        };
        let thread = std::thread::Builder::new()
            .name("touch".to_owned())
            .spawn(work)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            news,
            thread: Some(thread),
            _watcher: watcher,
        })
    }
}

impl Drop for Touch {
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

    fn plain(value: u16) -> Image {
        let mut image = Image::new(4, 4, 3);
        image.data.fill(value);
        image
    }

    #[test]
    fn a_new_version_replaces_the_map() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("карта.png");
        plain(1000).write_png(&from, true).unwrap();
        let maps = dir.path().join("files").join(MAPS);
        let file = copy(&from, &maps).unwrap();
        assert!(is_copy(&file) && !is_copy(&from));
        // The next one gets a folder of its own.
        assert_ne!(copy(&from, &maps).unwrap(), file);
        let (send, news) = mpsc::channel();
        let quiet = Duration::from_millis(100);
        let touch = Touch::start(&file, quiet, move |r| drop(send.send(r))).unwrap();
        // As PixelIt does it: into a folder beside the original.
        let beside = file.with_file_name("PixelIt");
        fs::create_dir(&beside).unwrap();
        for (i, name) in ["карта.png", "карта (1).png"].iter().enumerate() {
            let value = 2000 + i as u16;
            plain(value).write_png(&beside.join(name), true).unwrap();
            assert_eq!(news.recv_timeout(LONG).unwrap(), Ok(()));
            assert_eq!(Image::read(&file).unwrap().data[0], value);
        }
        // Over the map itself, and by a program that writes it bit by bit.
        let bytes = {
            let whole = dir.path().join("whole.png");
            plain(3000).write_png(&whole, true).unwrap();
            fs::read(whole).unwrap()
        };
        fs::write(&file, &bytes[..bytes.len() / 2]).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        fs::write(&file, &bytes).unwrap();
        assert_eq!(news.recv_timeout(LONG).unwrap(), Ok(()));
        assert_eq!(Image::read(&file).unwrap().data[0], 3000);
        // Its own writing is no news.
        assert!(news.recv_timeout(Duration::from_millis(500)).is_err());
        // What is no picture is told once, and the map stays.
        fs::write(beside.join("bad.png"), "x").unwrap();
        assert!(news.recv_timeout(LONG).unwrap().is_err());
        assert_eq!(Image::read(&file).unwrap().data[0], 3000);
        assert!(!fs::read(&from).unwrap().is_empty());
        drop(touch);
        drop(dir);
    }
}
