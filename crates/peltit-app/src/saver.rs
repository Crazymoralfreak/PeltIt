// SPDX-License-Identifier: Apache-2.0

//! Writes files away from the thread that draws the window: a slow or full
//! disk must never stop it.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use peltit_project::Project;
use peltit_settings::{Paths, Settings};
use peltit_tools::chats::{self, Chat};

/// The journal is started over once it is this long; one older copy is kept.
const JOURNAL_LIMIT: u64 = 1024 * 1024;

enum Job {
    Settings(Box<Settings>),
    Layout(String),
    Brushes(String),
    Journal(String),
    /// Names and contents of the files of a problem report.
    Report(PathBuf, Vec<(String, String)>),
    Project(PathBuf, Box<Project>),
    /// The copy for a crash and where its project belongs; None removes it.
    Copy(PathBuf, Option<Box<(Project, PathBuf)>>),
    Chat(Box<Chat>),
    /// The chat with this id goes.
    DropChat(String),
}

/// What the writer tells the window.
#[derive(Debug, PartialEq)]
pub enum Written {
    Report(PathBuf),
    Project(PathBuf, Box<Project>),
    ProjectFailed(String),
    Failed(String),
}

pub struct Saver {
    queue: Option<Sender<Job>>,
    pub written: Receiver<Written>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    /// `wake` is called when there is something in `written`.
    pub fn new(paths: &Paths, wake: impl Fn() + Send + 'static) -> Self {
        let (queue, incoming) = channel::<Job>();
        let (tell, written) = channel();
        let paths = paths.clone();
        let thread = std::thread::Builder::new()
            .name("files".into())
            .spawn(move || {
                while let Ok(first) = incoming.recv() {
                    // A dragged slider sends many settings; the last counts.
                    let mut jobs = vec![first];
                    jobs.extend(incoming.try_iter());
                    let mut settings = None;
                    let mut layout = None;
                    let mut brushes: Option<String> = None;
                    let mut lines = String::new();
                    let mut news = Vec::new();
                    for job in jobs {
                        match job {
                            Job::Settings(s) => settings = Some(s),
                            Job::Layout(l) => layout = Some(l),
                            Job::Brushes(b) => brushes = Some(b),
                            Job::Journal(l) => lines.push_str(&l),
                            Job::Project(path, project) => {
                                news.push(match peltit_project::save(&path, &project, None) {
                                    Ok(()) => Written::Project(path, project),
                                    Err(e) => Written::ProjectFailed(e.to_string()),
                                });
                            }
                            Job::Copy(path, Some(copy)) => {
                                let (project, home) = *copy;
                                if let Err(e) = peltit_project::save(&path, &project, Some(&home)) {
                                    news.push(Written::Failed(e.to_string()));
                                }
                            }
                            Job::Copy(path, None) => {
                                let _ = fs::remove_file(path);
                            }
                            Job::Chat(chat) => {
                                if let Err(e) = chats::save(&paths.chats_dir(), &chat) {
                                    news.push(Written::Failed(e.to_string()));
                                }
                            }
                            Job::DropChat(id) => {
                                if let Err(e) = chats::delete(&paths.chats_dir(), &id) {
                                    news.push(Written::Failed(e.to_string()));
                                }
                            }
                            Job::Report(path, files) => {
                                news.push(match write_archive(&path, &files) {
                                    Ok(()) => Written::Report(path),
                                    Err(e) => Written::Failed(e.to_string()),
                                });
                            }
                        }
                    }
                    let mut note = |result: io::Result<()>| {
                        if let Err(e) = result {
                            news.push(Written::Failed(e.to_string()));
                        }
                    };
                    if let Some(s) = settings {
                        note(peltit_settings::save(&paths.settings_file(), &s));
                    }
                    if let Some(l) = layout {
                        note(replace(&paths.layout_file(), l.as_bytes()));
                    }
                    if let Some(b) = brushes {
                        note(replace(&paths.brushes_file(), b.as_bytes()));
                    }
                    if !lines.is_empty() {
                        // A journal that cannot be written is not worth a
                        // message: that would be a line for the journal.
                        let _ = append(&paths.journal_file(), &lines);
                    }
                    if !news.is_empty() {
                        for n in news {
                            let _ = tell.send(n);
                        }
                        wake();
                    }
                }
            })
            .ok();
        Self {
            queue: Some(queue),
            written,
            thread,
        }
    }

    fn send(&self, job: Job) {
        if let Some(queue) = &self.queue {
            // The thread ends only with this value.
            let _ = queue.send(job);
        }
    }

    pub fn settings(&self, settings: Settings) {
        self.send(Job::Settings(Box::new(settings)));
    }

    pub fn layout(&self, text: String) {
        self.send(Job::Layout(text));
    }

    pub fn brushes(&self, text: String) {
        self.send(Job::Brushes(text));
    }

    pub fn journal(&self, line: String) {
        self.send(Job::Journal(line));
    }

    pub fn project(&self, path: PathBuf, project: Project) {
        self.send(Job::Project(path, Box::new(project)));
    }

    /// Writes or removes the copy for a crash.
    pub fn copy(&self, path: PathBuf, copy: Option<(Project, PathBuf)>) {
        self.send(Job::Copy(path, copy.map(Box::new)));
    }

    pub fn chat(&self, chat: Chat) {
        self.send(Job::Chat(Box::new(chat)));
    }

    pub fn drop_chat(&self, id: String) {
        self.send(Job::DropChat(id));
    }

    pub fn report(&self, path: PathBuf, files: Vec<(String, String)>) {
        self.send(Job::Report(path, files));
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

/// Writes the whole of `file` or leaves it as it was.
pub(crate) fn replace(file: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = file.with_extension("tmp");
    fs::write(&temporary, data)?;
    fs::rename(&temporary, file)
}

fn append(file: &Path, lines: &str) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    if fs::metadata(file).is_ok_and(|m| m.len() > JOURNAL_LIMIT) {
        fs::rename(file, file.with_extension("old.log"))?;
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?
        .write_all(lines.as_bytes())
}

fn write_archive(path: &Path, files: &[(String, String)]) -> io::Result<()> {
    let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    for (name, text) in files {
        zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .map_err(io::Error::other)?;
        zip.write_all(text.as_bytes())?;
    }
    let data = zip.finish().map_err(io::Error::other)?.into_inner();
    replace(path, &data)
}
