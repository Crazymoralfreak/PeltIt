// SPDX-License-Identifier: Apache-2.0

use std::fs;
use std::io::{Cursor, Read as _, Write as _};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;

use crate::{FORMAT, Op, Project};

const GRAPH: &str = "project.json";
/// A graph is text of some kilobytes; a file may claim anything.
const GRAPH_LIMIT: u64 = 64 << 20;
const FILE_LIMIT: u64 = 8 << 30;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("the file is damaged: {0}")]
    Damaged(String),
    #[error("the project was made by a newer PeltIt")]
    Newer,
}

#[derive(Serialize, Deserialize)]
struct Document {
    format: u32,
    /// Where the project belongs; only in copies made for a crash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    home: Option<PathBuf>,
    #[serde(flatten)]
    project: Project,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    pub project: Project,
    /// For a copy made for a crash: where the project was saved.
    pub home: Option<PathBuf>,
}

/// Rewrites the paths of the models and images.
pub(crate) fn repath(project: &mut Project, change: impl Fn(&Path) -> PathBuf) {
    // An empty path stands for a model that is not chosen yet.
    let change = |p: &Path| {
        if p.as_os_str().is_empty() {
            PathBuf::new()
        } else {
            change(p)
        }
    };
    for node in &mut project.nodes {
        match &mut node.op {
            Op::Model { path, more, .. } => {
                for p in std::iter::once(path).chain(more) {
                    *p = change(p);
                }
            }
            Op::Bake { how } => {
                let images = how.transfers.iter_mut().map(|t| &mut t.path);
                for p in images
                    .chain(&mut how.decal.color)
                    .chain(&mut how.decal.normal)
                {
                    *p = change(p);
                }
            }
            Op::Export { how } => {
                if let Some(folder) = &mut how.folder {
                    *folder = change(folder);
                }
            }
            Op::Material { layers, .. } => {
                let nodes = layers.iter_mut().flat_map(|l| &mut l.graph.nodes);
                for node in nodes {
                    if let peltit_graph::Op::Image { path, .. } = &mut node.op {
                        *path = change(path);
                    }
                }
            }
            Op::Maps {
                folder: Some(folder),
            }
            | Op::Files { folder, .. } => *folder = change(folder),
            _ => {}
        }
    }
}

/// `path` as seen from `folder`, with slashes that every system reads, if it
/// lies in it.
fn inside(path: &Path, folder: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(folder).ok()?;
    let names: Option<Vec<&str>> = rest.components().map(|c| c.as_os_str().to_str()).collect();
    names.map(|n| PathBuf::from(n.join("/")))
}

/// All files and folders that the project names, read or written.
pub fn paths(project: &Project) -> Vec<PathBuf> {
    let found = std::cell::RefCell::new(Vec::new());
    repath(&mut project.clone(), |p| {
        found.borrow_mut().push(p.to_owned());
        p.to_owned()
    });
    found.into_inner()
}

/// The bytes of a project file for `folder`. `home` marks a copy made for a
/// crash.
pub fn write(
    project: &Project,
    folder: Option<&Path>,
    home: Option<&Path>,
) -> Result<Vec<u8>, Error> {
    let mut project = project.clone();
    if let Some(folder) = folder {
        repath(&mut project, |p| {
            inside(p, folder).unwrap_or_else(|| p.to_owned())
        });
    }
    let document = Document {
        format: FORMAT,
        home: home.map(Path::to_owned),
        project,
    };
    let text = serde_json::to_vec_pretty(&document).map_err(std::io::Error::other)?;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(GRAPH, SimpleFileOptions::default())
        .map_err(std::io::Error::other)?;
    zip.write_all(&text)?;
    Ok(zip.finish().map_err(std::io::Error::other)?.into_inner())
}

/// Reads the bytes of a project that lies in `folder`.
pub fn read(bytes: &[u8], folder: Option<&Path>) -> Result<Loaded, Error> {
    let damaged = |e: String| Error::Damaged(e);
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| damaged(e.to_string()))?;
    let mut text = Vec::new();
    zip.by_name(GRAPH)
        .map_err(|e| damaged(e.to_string()))?
        .take(GRAPH_LIMIT + 1)
        .read_to_end(&mut text)
        .map_err(|e| damaged(e.to_string()))?;
    if text.len() as u64 > GRAPH_LIMIT {
        return Err(damaged("the graph is too large".to_owned()));
    }
    // The version first: a newer graph may have nodes unknown here.
    #[derive(Deserialize)]
    struct Version {
        format: u32,
    }
    let version: Version = serde_json::from_slice(&text).map_err(|e| damaged(e.to_string()))?;
    if version.format > FORMAT {
        return Err(Error::Newer);
    }
    let Document {
        home, mut project, ..
    } = serde_json::from_slice(&text).map_err(|e| damaged(e.to_string()))?;
    project.check().map_err(damaged)?;
    if let Some(folder) = folder {
        repath(&mut project, |p| {
            let plain = p
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::ParentDir));
            if plain { folder.join(p) } else { p.to_owned() }
        });
    }
    Ok(Loaded { project, home })
}

pub fn load(path: &Path) -> Result<Loaded, Error> {
    if fs::metadata(path)?.len() > FILE_LIMIT {
        return Err(Error::Damaged("the file is too large".to_owned()));
    }
    read(&fs::read(path)?, path.parent())
}

/// Writes the whole project or leaves the file as it was.
pub fn save(path: &Path, project: &Project, home: Option<&Path>) -> Result<(), Error> {
    // A copy for a crash is read elsewhere, so its paths are whole.
    let folder = path.parent().filter(|_| home.is_none());
    let bytes = write(project, folder, home)?;
    Ok(replace(path, &bytes)?)
}

/// Writes a file as a whole or leaves it as it was.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let done = (|| {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(bytes)?;
        // On the disk before the old one goes: power may fail in between.
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    done
}
