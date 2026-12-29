// SPDX-License-Identifier: Apache-2.0

//! The conversations, each in a file of its own.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use peltit_ai::chat::{Message, Role};
use serde::{Deserialize, Serialize};

/// The conversations that are kept.
pub const MOST: usize = 100;
const TITLE: usize = 60;
const LARGEST: u64 = 32 << 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chat {
    pub id: String,
    pub title: String,
    /// Unix time of the last change.
    pub changed: u64,
    pub messages: Vec<Message>,
}

fn now() -> u128 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map(|d| d.as_millis()).unwrap_or_default()
}

impl Chat {
    pub fn new() -> Self {
        Self {
            id: format!("{:x}", now()),
            ..Self::default()
        }
    }

    /// Named after the first line of the user.
    pub fn touch(&mut self) {
        self.changed = (now() / 1000) as u64;
        if self.title.is_empty() {
            let first = self.messages.iter().find(|m| m.role == Role::User);
            let line = first.and_then(|m| m.content.trim().lines().next());
            self.title = line.unwrap_or_default().chars().take(TITLE).collect();
        }
    }
}

fn file(folder: &Path, id: &str) -> Option<PathBuf> {
    let plain = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric());
    plain.then(|| folder.join(format!("{id}.json")))
}

/// All conversations, the last one first. What cannot be read is passed by.
pub fn list(folder: &Path) -> Vec<Chat> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out: Vec<Chat> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter(|e| e.metadata().is_ok_and(|m| m.len() <= LARGEST))
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .filter(|c: &Chat| file(folder, &c.id).is_some())
        .collect();
    out.sort_by(|a, b| (b.changed, &b.id).cmp(&(a.changed, &a.id)));
    out
}

/// Writes a conversation as a whole, and lets go of the oldest ones.
pub fn save(folder: &Path, chat: &Chat) -> std::io::Result<()> {
    let path = file(folder, &chat.id).ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(folder)?;
    let part = path.with_extension("tmp");
    let mut out = std::fs::File::create(&part)?;
    out.write_all(&serde_json::to_vec(chat)?)?;
    out.sync_all()?;
    drop(out);
    std::fs::rename(&part, &path)?;
    for old in list(folder).into_iter().skip(MOST) {
        let _ = delete(folder, &old.id);
    }
    Ok(())
}

pub fn delete(folder: &Path, id: &str) -> std::io::Result<()> {
    let path = file(folder, id).ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::remove_file(path)
}
