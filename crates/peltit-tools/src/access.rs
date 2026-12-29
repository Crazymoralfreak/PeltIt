// SPDX-License-Identifier: Apache-2.0

//! What an agent may touch.

use std::path::{Component, Path, PathBuf};

use peltit_project::Project;
use peltit_settings::Agents;
use peltit_work::files::is_network;

use crate::Refusal;

pub struct Access<'a> {
    pub agents: &'a Agents,
    /// Folders of the program that may be read too: its library.
    pub library: Vec<PathBuf>,
}

/// Where `path` really is, also when it is not there yet. None if that
/// cannot be told.
fn settled(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut rest = Vec::new();
    let mut now = path;
    loop {
        if let Ok(real) = now.canonicalize() {
            return Some(rest.iter().rev().fold(real, |at, name| at.join(name)));
        }
        // A link to nowhere would lead a new file somewhere else.
        if now.symlink_metadata().is_ok() {
            return None;
        }
        rest.push(now.file_name()?);
        now = now.parent()?;
    }
}

/// `..` hides where a path leads, and a colon in a name is a hidden stream
/// of a file on Windows.
fn is_plain(path: &Path) -> bool {
    path.components().all(|c| match c {
        Component::ParentDir => false,
        Component::Normal(name) => !cfg!(windows) || !name.to_string_lossy().contains(':'),
        _ => true,
    })
}

fn lies_in(path: &Path, folders: &[PathBuf]) -> bool {
    // Only asking for a file on another computer already tells it who asks.
    if is_network(path) && !folders.iter().any(|f| path.starts_with(f)) {
        return false;
    }
    let Some(real) = settled(path).filter(|_| is_plain(path)) else {
        return false;
    };
    let mut folders = folders.iter().filter_map(|f| f.canonicalize().ok());
    folders.any(|f| real.starts_with(f))
}

fn closed(path: &Path) -> Refusal {
    let text = format!(
        "{} is not in a folder that is open to agents; the user can open one in PeltIt, Assistant, Set up",
        path.display()
    );
    Refusal::new("folder", text)
}

impl Access<'_> {
    pub fn read(&self, path: &Path) -> Result<(), Refusal> {
        if lies_in(path, &self.agents.folders) || lies_in(path, &self.library) {
            Ok(())
        } else {
            Err(closed(path))
        }
    }

    /// Whether files may be written into a folder.
    pub fn folder(&self, path: &Path) -> Result<(), Refusal> {
        if lies_in(path, &self.agents.folders) {
            Ok(())
        } else {
            Err(closed(path))
        }
    }

    /// Whether this file may be written.
    pub fn write(&self, path: &Path) -> Result<(), Refusal> {
        self.folder(path)?;
        if path.exists() && !self.agents.overwrite {
            let text = format!(
                "{} exists, and the user does not allow agents to replace files; choose another name",
                path.display()
            );
            return Err(Refusal::new("overwrite", text));
        }
        Ok(())
    }

    /// Whether all files that a graph names may be touched.
    pub fn graph(&self, graph: &Project) -> Result<(), Refusal> {
        let all = peltit_project::paths(graph);
        all.iter().try_for_each(|path| self.read(path))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_open_folders_are_touched() {
        let dir = tempfile::tempdir().unwrap();
        let (open, other) = (dir.path().join("open"), dir.path().join("open too"));
        std::fs::create_dir(&open).unwrap();
        std::fs::create_dir(&other).unwrap();
        std::fs::write(open.join("a.png"), b"a").unwrap();
        let mut agents = Agents::default();
        let library = Vec::new;
        let shut = Access {
            agents: &agents,
            library: library(),
        };
        assert!(shut.read(&open.join("a.png")).is_err());
        agents.folders = vec![open.clone()];
        let access = Access {
            agents: &agents,
            library: library(),
        };
        assert!(access.read(&open.join("a.png")).is_ok());
        assert!(access.write(&open.join("new/b.png")).is_ok());
        assert_eq!(
            access.write(&open.join("a.png")).unwrap_err().code,
            "overwrite"
        );
        for shut in [
            other.join("a.png"),
            open.join("../open too/a.png"),
            PathBuf::from("a.png"),
            PathBuf::from(r"\\server\share\a.png"),
            dir.path().to_owned(),
        ] {
            assert_eq!(access.read(&shut).unwrap_err().code, "folder", "{shut:?}");
        }
        #[cfg(windows)]
        assert!(access.write(&open.join("a.txt:hidden")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_does_not_lead_out() {
        let dir = tempfile::tempdir().unwrap();
        let (open, other) = (dir.path().join("open"), dir.path().join("other"));
        std::fs::create_dir(&open).unwrap();
        std::fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, open.join("link")).unwrap();
        std::os::unix::fs::symlink(other.join("none"), open.join("file")).unwrap();
        let agents = Agents {
            folders: vec![open.clone()],
            ..Agents::default()
        };
        let access = Access {
            agents: &agents,
            library: Vec::new(),
        };
        assert!(access.write(&open.join("link/a.png")).is_err());
        assert!(access.write(&open.join("file")).is_err());
    }
}
