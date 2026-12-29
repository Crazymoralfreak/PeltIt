// SPDX-License-Identifier: Apache-2.0

//! What neural networks do with maps, joined to the bake and the pipeline.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use peltit_ai::{Ai, Enlarge, Fault, Holds, Quality, catalog};
use peltit_bake::{Cleaner, Key, Kind, Map};
use peltit_texture::{Image, MAX_SIDE};

use crate::bake::{Level, Set};
use crate::files::{file_name, own_file};
use crate::run::Fault as Stop;

/// Gives the bake what takes the noise out.
pub struct Clean(pub Arc<Ai>);

impl Cleaner for Clean {
    fn is_ready(&self) -> bool {
        self.0.store.has(catalog::OIDN)
    }

    fn clean(
        &self,
        image: &Image,
        cpu: bool,
        go_on: &(dyn Fn() -> bool + Sync),
    ) -> Result<Image, String> {
        let done = self.0.denoise(image, cpu, go_on);
        done.map_err(|e| e.to_string())
    }
}

/// How a map is made larger; None for one whose colours are marks, which
/// must not flow into each other.
fn way(key: &Key) -> Option<Holds> {
    match key {
        Key::Map(Map::Id) => None,
        Key::Map(Map::Normal | Map::WorldNormal) => Some(Holds::Normals),
        Key::Transfer(t) if t.kind == Kind::Normal => Some(Holds::Normals),
        _ => Some(Holds::Values),
    }
}

/// Each pixel as a square of its own kind.
fn blocks<T: Copy>(from: &[T], width: usize, step: usize, times: usize) -> Vec<T> {
    let mut out = Vec::with_capacity(from.len() * times * times);
    for row in from.chunks_exact((width * step).max(1)) {
        let start = out.len();
        for pixel in row.chunks_exact(step) {
            (0..times).for_each(|_| out.extend_from_slice(pixel));
        }
        let end = out.len();
        (1..times).for_each(|_| out.extend_from_within(start..end));
    }
    out
}

/// All maps of a bake, `times` as large.
pub fn enlarge(
    ai: &Ai,
    set: &Set,
    times: u32,
    fine: bool,
    cpu: bool,
    progress: &(dyn Fn(f32) -> bool + Sync),
) -> Result<Set, Fault> {
    static STAMP: AtomicU64 = AtomicU64::new(1 << 40);
    let baked = || set.levels.iter().filter_map(|l| l.baked.as_ref());
    if baked().any(|b| b.settings.size > MAX_SIDE / times) {
        return Err(Fault::TooLarge);
    }
    let tiles = baked().flat_map(|b| &b.tiles);
    let count = tiles.map(|t| t.maps.len()).sum::<usize>().max(1) as f32;
    let mut done = 0.0;
    let how = |holds| Enlarge {
        times,
        quality: if fine { Quality::Fine } else { Quality::Fast },
        holds,
        wraps: false,
        cpu,
    };
    let mut levels = Vec::new();
    for level in &set.levels {
        let mut baked = level.baked.clone();
        if let Some(b) = &mut baked {
            for tile in &mut b.tiles {
                for (key, image) in &mut tile.maps {
                    let step = |x: f32| progress((done + x.max(0.0)) / count);
                    let large = match way(key) {
                        Some(holds) => ai.enlarge(image, how(holds), &step)?,
                        None => {
                            let (width, step) = (image.width as usize, image.channels.into());
                            Image {
                                width: image.width * times,
                                height: image.height * times,
                                channels: image.channels,
                                data: blocks(&image.data, width, step, times as usize),
                            }
                        }
                    };
                    *image = Arc::new(large);
                    done += 1.0;
                }
                let size = b.settings.size as usize;
                tile.heat = Arc::new(blocks(&tile.heat, size, 1, times as usize));
            }
            b.settings.size *= times;
            b.settings.padding *= times;
        }
        levels.push(Level {
            share: level.share,
            scene: Arc::clone(&level.scene),
            baked,
        });
    }
    Ok(Set {
        stamp: STAMP.fetch_add(1, Ordering::Relaxed),
        levels,
    })
}

/// Writes a larger copy of an image into `folder`, or beside it.
pub fn file(
    ai: &Ai,
    source: &Path,
    folder: Option<&Path>,
    how: Enlarge,
    [deep, replace]: [bool; 2],
    progress: &(dyn Fn(f32) -> bool + Sync),
) -> Result<PathBuf, Stop> {
    use peltit_texture::{File, Holds as Written};
    let parent = source.parent().map(Path::to_owned).unwrap_or_default();
    let folder = folder.map_or(parent, Path::to_owned);
    let stem = source.file_stem().unwrap_or_default().to_string_lossy();
    let end = source.extension().unwrap_or_default().to_string_lossy();
    let end = end.to_lowercase();
    // What cannot be written keeps its picture as PNG.
    let kind = File::ALL.into_iter().find(|f| f.extension() == end);
    let kind = kind.unwrap_or(File::Png);
    let file = folder.join(format!("{stem}_{}x.{}", how.times, kind.extension()));
    if own_file(std::iter::once(&file), &[source.to_owned()]).is_some() {
        return Err(Stop::Own(file_name(&file)));
    }
    if !replace && file.exists() {
        return Err(Stop::Exists(file.display().to_string()));
    }
    let text = |e: peltit_texture::Error| Stop::Other(e.to_string());
    let image = Image::read(source).map_err(text)?;
    let large = ai.enlarge(&image, how, progress).map_err(|e| match e {
        peltit_ai::Fault::Missing(id) => Stop::Missing(id),
        e => Stop::Other(e.to_string()),
    })?;
    if !folder.as_os_str().is_empty() {
        std::fs::create_dir_all(&folder).map_err(|e| Stop::Other(e.to_string()))?;
    }
    let holds = if how.holds == Holds::Normals {
        Written::Normal
    } else {
        Written::Color
    };
    let deep = deep && kind.may_be_deep();
    large.write(&file, kind, holds, deep).map_err(text)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_become_squares() {
        let large = blocks(&[1, 2, 3, 4], 2, 1, 2);
        assert_eq!(large, [1, 1, 2, 2, 1, 1, 2, 2, 3, 3, 4, 4, 3, 3, 4, 4]);
        assert_eq!(blocks(&[1, 2], 1, 2, 2), [1, 2, 1, 2, 1, 2, 1, 2]);
        assert!(way(&Key::Map(Map::Id)).is_none());
    }
}
