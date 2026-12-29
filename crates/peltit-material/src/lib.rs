// SPDX-License-Identifier: Apache-2.0

//! Materials: what they are, where they are kept, and how those of other
//! programs become ones. Files of materials come from strangers, so nothing
//! in them is trusted: sizes are limited and paths stay in their folder.

mod ball;
mod builtin;
mod import;
mod library;
mod look;
mod mtlx;
mod names;
mod scheme;
mod sheet;
pub mod substance;
mod wear;

use std::path::PathBuf;

use peltit_graph::{Channel, Graph, ImageKind, Op};
use serde::{Deserialize, Serialize};

pub use ball::{ball, picture};
pub use builtin::{Builtin, material as builtin};
pub use import::{Found, Set, SetFile, import, look, sets};
pub use library::{Entry, Library};
pub use look::{Look, Mask, Smart};
pub use names::{Role, guess};
pub use peltit_paint::island;
pub use scheme::{Fill, Scheme};
pub use sheet::{Patch, Shown, Square, Stage, Studio, Tools, wear};
pub use wear::{Adjust, Layer, Trouble};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{file}: {reason}", file = .file.display())]
    Io { file: PathBuf, reason: String },
    #[error("the file is damaged: {0}")]
    Damaged(String),
    #[error("the file is too large")]
    TooLarge,
    #[error("the material was made by a newer PeltIt")]
    Newer,
    #[error("there is no material in it")]
    Empty,
    /// Only Substance Painter opens these.
    #[error("smart materials of Substance Painter are closed to other programs")]
    Painter,
    /// They need a program of Adobe, which is not there.
    #[error("sbsrender of Adobe is needed to open Substance files")]
    Substance,
    #[error("the tool of Adobe failed: {0}")]
    Tool(String),
    #[error("stopped")]
    Cancelled,
}

fn io(file: &std::path::Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |e| Error::Io {
        file: file.to_owned(),
        reason: e.to_string(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// A folder of the library; it is not one on the disk.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favourite: bool,
    pub graph: Graph,
}

/// Something of the source that did not come along.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loss {
    /// A node of MaterialX that is not known here.
    Node(String),
    /// An image that could not be found or read.
    Image(String),
}

/// Where the bytes of an image come from.
#[derive(Clone, Debug, PartialEq)]
pub enum Bytes {
    File(PathBuf),
    Here(Vec<u8>),
}

/// A material that is not in the library yet. The images in its graph are
/// names from `files`.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub material: Material,
    pub files: Vec<(String, Bytes)>,
    pub lost: Vec<Loss>,
}

impl Draft {
    pub fn new(name: &str) -> Self {
        Self {
            material: Material {
                name: name.to_owned(),
                ..Material::default()
            },
            files: Vec::new(),
            lost: Vec::new(),
        }
    }

    /// A material as it lies on a model, with the files it reads.
    pub fn from_graph(name: &str, graph: &Graph) -> Self {
        let mut draft = Self::new(name);
        let mut graph = graph.clone();
        for node in &mut graph.nodes {
            if let Op::Image { path, .. } = &mut node.op {
                let text = |s: Option<&std::ffi::OsStr>| {
                    s.unwrap_or_default().to_string_lossy().into_owned()
                };
                let (stem, end) = (text(path.file_stem()), text(path.extension()));
                *path = draft.file(&stem, &end, Bytes::File(path.clone()));
            }
        }
        draft.material.graph = graph;
        draft
    }

    /// Adds an image; the same file is taken once.
    pub fn file(&mut self, stem: &str, extension: &str, bytes: Bytes) -> PathBuf {
        if let Some((name, _)) = self.files.iter().find(|(_, b)| *b == bytes) {
            return PathBuf::from(name);
        }
        let stem: String = stem
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || "-_".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .take(80)
            .collect();
        // Numbered, so that no two are alike on any system.
        let name = format!("{}_{stem}.{extension}", self.files.len() + 1);
        self.files.push((name.clone(), bytes));
        PathBuf::from(name)
    }

    /// Fills a channel by the image `path`.
    pub fn channel(&mut self, channel: Channel, path: PathBuf, kind: ImageKind, invert: bool) {
        let graph = &mut self.material.graph;
        if graph.output(channel).is_some() {
            return;
        }
        let y = Channel::ALL.iter().position(|c| *c == channel);
        let y = y.unwrap_or(0) as f32 * 130.0;
        let mut last = graph.add(Op::Image { path, kind }, &[], [0.0, y]);
        if invert {
            let levels = Op::Levels {
                from: 0.0,
                to: 1.0,
                middle: 1.0,
                invert: true,
            };
            last = graph.add(levels, &[Some(last)], [240.0, y]);
        }
        graph.add(Op::Output { channel }, &[Some(last)], [480.0, y]);
    }

    /// Fills a channel by one number or colour.
    fn constant(&mut self, channel: Channel, op: Op) {
        let graph = &mut self.material.graph;
        if graph.output(channel).is_some() {
            return;
        }
        let y = Channel::ALL.iter().position(|c| *c == channel);
        let y = y.unwrap_or(0) as f32 * 130.0;
        let from = graph.add(op, &[], [0.0, y]);
        graph.add(Op::Output { channel }, &[Some(from)], [480.0, y]);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
