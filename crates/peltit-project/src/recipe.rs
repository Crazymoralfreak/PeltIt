// SPDX-License-Identifier: Apache-2.0

//! A recipe: the graph of a project without the asset it was made for, to
//! do the same with others.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::file::{Error, repath, replace};
use crate::{Area, FORMAT, Op, Project, Slot};

/// The end of the names of recipes.
pub const RECIPE: &str = "peltrecipe";
const LIMIT: u64 = 64 << 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    pub format: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
    #[serde(flatten)]
    pub project: Project,
}

impl Recipe {
    /// `keep`: the models that stay the same for every asset; the others are
    /// named when the recipe runs.
    pub fn new(name: &str, project: &Project, keep: &[Slot]) -> Self {
        let mut project = project.clone();
        for node in &mut project.nodes {
            match &mut node.op {
                Op::Model {
                    slot, path, more, ..
                } if !keep.contains(slot) => {
                    path.clear();
                    more.clear();
                }
                // Seams, moves and strokes belong to one shape.
                Op::Unwrap { how } => *how = how.untouched(),
                Op::Bake { how } => {
                    how.paint = peltit_bake::Paint::default();
                    how.transfers.retain(|t| t.from == peltit_bake::From::High);
                }
                Op::Material { layers, .. } => {
                    layers.retain(|l| {
                        // Without its strokes such a layer shows nothing.
                        let mask = l.look.mask;
                        let bare = mask.is_some_and(|m| !m.full && m.smart.is_none() && !m.invert);
                        !matches!(l.on, Area::Island { .. }) && !l.look.ink && !bare
                    });
                    for layer in layers {
                        layer.look.marks = Default::default();
                    }
                }
                Op::Export { how } => how.name = None,
                _ => {}
            }
        }
        Self {
            format: FORMAT,
            name: name.trim().to_owned(),
            about: String::new(),
            project,
        }
    }

    /// Whether it asks for a model of each asset.
    pub fn asks(&self, wanted: Slot) -> bool {
        self.project.nodes.iter().any(|n| {
            matches!(&n.op, Op::Model { slot, path, .. }
                if *slot == wanted && path.as_os_str().is_empty())
        })
    }

    pub fn read(bytes: &[u8], folder: Option<&Path>) -> Result<Self, Error> {
        #[derive(Deserialize)]
        struct Version {
            format: u32,
        }
        let damaged = |e: String| Error::Damaged(e);
        let version: Version = serde_json::from_slice(bytes).map_err(|e| damaged(e.to_string()))?;
        if version.format > FORMAT {
            return Err(Error::Newer);
        }
        let mut recipe: Self = serde_json::from_slice(bytes).map_err(|e| damaged(e.to_string()))?;
        recipe.project.check().map_err(damaged)?;
        if recipe.name.chars().count() > 200 || recipe.about.chars().count() > 4000 {
            return Err(damaged("the name is too long".to_owned()));
        }
        if let Some(folder) = folder {
            repath(&mut recipe.project, |p| {
                if p.is_relative() {
                    folder.join(p)
                } else {
                    p.to_owned()
                }
            });
        }
        Ok(recipe)
    }

    pub fn load(path: &Path) -> Result<Self, Error> {
        if std::fs::metadata(path)?.len() > LIMIT {
            return Err(Error::Damaged("the file is too large".to_owned()));
        }
        Self::read(&std::fs::read(path)?, path.parent())
    }

    /// For the clipboard.
    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), Error> {
        let text = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        Ok(replace(path, &text)?)
    }

    /// The recipes in a folder by their files, and why some cannot be read.
    pub fn list(folder: &Path) -> Vec<(PathBuf, Result<Self, Error>)> {
        let Ok(list) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = list
            .flatten()
            .map(|e| e.path())
            .filter(|f| {
                f.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(RECIPE))
            })
            .collect();
        files.sort();
        files.truncate(1000);
        let read = |f: PathBuf| {
            let recipe = Self::load(&f);
            (f, recipe)
        };
        files.into_iter().map(read).collect()
    }
}
