// SPDX-License-Identifier: Apache-2.0

//! The names of files, and the maps of a bake as files.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use peltit_project::Slot;
use peltit_texture::Image;

use crate::bake::Set;

/// Artists end the names of files with what they are.
pub fn slot_from_name(path: &Path) -> Option<Slot> {
    let name = path.file_stem()?.to_str()?.to_lowercase();
    name.rsplit(|c: char| !c.is_alphanumeric())
        .find_map(|word| match word {
            "high" | "hp" | "hi" | "highpoly" => Some(Slot::High),
            "low" | "lp" | "lo" | "lowpoly" => Some(Slot::Low),
            "cage" => Some(Slot::Cage),
            "decal" | "decals" => Some(Slot::Decals),
            _ => None,
        })
}

/// Whether opening `path` would call another computer.
pub fn is_network(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let unc = path.components().next().is_some_and(|c| {
        matches!(c, Component::Prefix(p) if matches!(
            p.kind(),
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) | Prefix::DeviceNS(..)
        ))
    });
    let text = path.to_string_lossy();
    unc || text.starts_with("//") || text.starts_with("\\\\")
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `sword` of `sword_low.fbx`.
pub fn asset_name(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = stem.rfind(|c: char| !c.is_alphanumeric());
    match end {
        Some(at) if at > 0 && slot_from_name(Path::new(&stem[at + 1..])).is_some() => {
            stem[..at].to_owned()
        }
        _ => stem.into_owned(),
    }
}

/// What goes into a file.
pub enum Content {
    /// The image, and whether it is written with 16 bits.
    Image(Arc<Image>, bool),
    /// The mesh of a level.
    Mesh(usize),
}

/// The files of a bake in `folder`.
pub fn files(done: &Set, folder: &Path, name: &str) -> Vec<(PathBuf, Content)> {
    let mut out = Vec::new();
    let many = done.levels.len() > 1;
    for (i, level) in done.levels.iter().enumerate() {
        let level_name = if i == 0 {
            name.to_owned()
        } else {
            format!("{name}_LOD{i}")
        };
        if let Some(baked) = &level.baked {
            let mut used: Vec<String> = Vec::new();
            let keys = baked.tiles.first().map(|t| t.maps.iter().map(|m| &m.0));
            for key in keys.into_iter().flatten() {
                // Two images may have the same name in other folders.
                let plain = key.name();
                let mut own = plain.clone();
                let mut n = 2;
                while used.iter().any(|u| u.eq_ignore_ascii_case(&own)) {
                    own = format!("{plain}_{n}");
                    n += 1;
                }
                used.push(own.clone());
                for tile in &baked.tiles {
                    let Some(image) = tile.map(key) else { continue };
                    let end = if baked.tiles.len() > 1 || tile.number > 0 {
                        format!(".{}", 1001 + tile.number)
                    } else {
                        String::new()
                    };
                    let file = folder.join(format!("{level_name}_{own}{end}.png"));
                    out.push((file, Content::Image(Arc::clone(image), key.is_deep())));
                }
            }
        }
        let colours = level
            .baked
            .as_ref()
            .is_some_and(|b| b.settings.vertex.is_some());
        if many || colours {
            let end = if many {
                format!("_LOD{i}")
            } else {
                String::new()
            };
            out.push((folder.join(format!("{name}{end}.glb")), Content::Mesh(i)));
        }
    }
    out
}

/// Writes the files of a bake; each is whole or not there.
pub fn write(done: &Set, files: &[(PathBuf, Content)]) -> Result<(), String> {
    let fault = |file: &Path, reason: String| format!("{}: {reason}", file_name(file));
    for (file, content) in files {
        match content {
            Content::Image(image, deep) => image
                .write_png(file, *deep)
                .map_err(|e| fault(file, e.to_string()))?,
            Content::Mesh(level) => {
                if let Some(scene) = done.scene(*level) {
                    peltit_mesh::write::save(file, &scene)
                        .map_err(|e| fault(file, e.to_string()))?;
                }
            }
        }
    }
    Ok(())
}

pub fn real(file: &Path) -> PathBuf {
    file.canonicalize().unwrap_or_else(|_| file.to_owned())
}

/// The first of `files` that is one of `read`.
pub fn own_file<'a>(
    mut files: impl Iterator<Item = &'a PathBuf>,
    read: &[PathBuf],
) -> Option<&'a PathBuf> {
    let read: Vec<PathBuf> = read.iter().map(|f| real(f)).collect();
    files.find(|f| read.contains(&real(f)))
}
