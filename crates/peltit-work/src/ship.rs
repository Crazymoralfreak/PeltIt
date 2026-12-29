// SPDX-License-Identifier: Apache-2.0

//! The way into an engine: which files go out, and the writing itself.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use peltit_bake::Key;
use peltit_engines::{Content, Output, Planned, Preset, Request, Set};
use peltit_graph::{Baked, Channel, Maps};
use peltit_material::{Role, guess};
use peltit_mesh::Scene;
use peltit_project::{Export as How, Worn};
use peltit_texture::{Holds, Image, normals};

use crate::bake::Set as BakeSet;
use crate::dress::{Fault, Order, Workshop, count, prepared, tiles};
use crate::files::file_name;

/// An asset that is ready to go out.
pub struct Goods {
    pub low: Arc<Scene>,
    /// Tells one Low-Poly from another.
    pub number: u64,
    pub bake: Option<Arc<BakeSet>>,
    /// Simpler copies of the Low-Poly, if there is no bake that has them.
    pub simpler: Vec<Arc<Scene>>,
    /// The materials, without what changes no map.
    pub layers: Vec<Worn>,
    /// The side of the textures.
    pub size: u32,
    pub how: How,
    /// The name of the files, as the engine takes it.
    pub name: String,
}

/// One set of textures: a level, its mesh, and what there is for it.
struct Ready {
    set: Set,
    scene: Arc<Scene>,
    order: Option<Order>,
}

/// The files of an export, before they are written.
pub struct Shipment {
    pub planned: Vec<Planned>,
    ready: Vec<Ready>,
    meshes: Vec<Arc<Scene>>,
    /// The name of a material for a mesh that has none.
    name: String,
    bake: Option<Arc<BakeSet>>,
    pub how: How,
    pub folder: PathBuf,
    /// Tells the meshes of one export from those of the next.
    shape: u64,
}

fn set_of(goods: &Goods, level: usize, scene: &Arc<Scene>) -> Option<Ready> {
    let bake = goods.bake.as_deref();
    let mut tiles = tiles(scene);
    let worn: Vec<&Worn> = goods.layers.iter().filter(|l| !l.hidden).collect();
    let order = (!worn.is_empty()).then(|| Order {
        layers: goods.layers.clone(),
        low: goods.number,
        bake: bake.map(|b| (b.stamp, level)),
        size: goods.size,
        files: 0,
    });
    let channels = if order.is_some() {
        let used = |c: &Channel| match c {
            Channel::Height | Channel::Emissive => {
                worn.iter().any(|l| l.graph.output(*c).is_some())
            }
            _ => true,
        };
        Channel::ALL.into_iter().filter(used).collect()
    } else {
        let baked = bake?.baked(level)?;
        tiles.retain(|t| baked.tiles.iter().any(|b| b.number == *t));
        let maps = bare_maps(bake?, level, *tiles.first()?);
        maps.keys().copied().collect()
    };
    Some(Ready {
        set: Set {
            level,
            tiles,
            channels,
        },
        scene: Arc::clone(scene),
        order,
    })
}

impl Shipment {
    pub fn new(goods: Goods) -> Self {
        let low = &goods.low;
        let has_uv = low.parts.iter().any(|p| !p.uvs.is_empty());
        let meshes: Vec<Arc<Scene>> = match &goods.bake {
            Some(b) => b.levels.iter().map(|l| Arc::clone(&l.scene)).collect(),
            None => std::iter::once(low)
                .chain(&goods.simpler)
                .map(Arc::clone)
                .collect(),
        };
        let own = |level: usize| match &goods.bake {
            Some(b) => b.owner(level) == level,
            None => level == 0,
        };
        let ready: Vec<Ready> = meshes
            .iter()
            .enumerate()
            .filter(|(level, _)| has_uv && own(*level))
            .filter_map(|(level, scene)| set_of(&goods, level, scene))
            .collect();
        let sets: Vec<Set> = ready.iter().map(|r| r.set.clone()).collect();
        let mut slots = low.materials.clone();
        let whole = |p: &peltit_mesh::Part| p.materials.len() == p.triangles.len();
        if slots.is_empty() || !low.parts.iter().all(whole) {
            slots.push(goods.name.clone());
        }
        let planned = peltit_engines::plan(&Request {
            preset: &goods.how.preset,
            name: &goods.name,
            sets: &sets,
            levels: meshes.len(),
            slots: &slots,
        });
        Self {
            planned,
            ready,
            meshes,
            shape: hash((goods.number, goods.bake.as_ref().map(|b| b.stamp))),
            name: goods.name,
            folder: goods.how.folder.clone().unwrap_or_default(),
            bake: goods.bake,
            how: goods.how,
        }
    }

    /// Where the files go.
    pub fn files(&self) -> Vec<PathBuf> {
        let all = self.planned.iter();
        all.map(|p| self.folder.join(&p.path)).collect()
    }

    /// The files in the way that this run has not written, or that someone
    /// changed since. One that would stay as it is stands in no way.
    pub fn foreign(&self, marks: &Marks) -> Vec<PathBuf> {
        let foreign = |p: &&Planned| {
            let file = self.folder.join(&p.path);
            let same = || match &p.content {
                Content::Text(text) => std::fs::read(&file).is_ok_and(|b| b == text.as_bytes()),
                _ => false,
            };
            file.exists() && !marks.get(&file).is_some_and(|m| m.holds(&file)) && !same()
        };
        let all = self.planned.iter().filter(foreign);
        all.map(|p| self.folder.join(&p.path)).collect()
    }

    /// The files with what tells two of the same content; several assets
    /// may share a script.
    pub fn texts(&self) -> Vec<(PathBuf, Option<u64>)> {
        let text = |p: &Planned| match &p.content {
            Content::Text(text) => Some(hash(text)),
            _ => None,
        };
        let all = self.planned.iter();
        all.map(|p| (self.folder.join(&p.path), text(p))).collect()
    }

    /// Writes what has changed, and tells how many files that were. What was
    /// written before a fault is in `marks` all the same; an empty fault
    /// means that it was stopped.
    pub fn write(
        &self,
        marks: &mut Marks,
        go_on: &dyn Fn() -> bool,
    ) -> (usize, Result<(), String>) {
        let mut writer = Writer {
            order: self,
            marks,
            written: 0,
        };
        let result = writer.all(go_on);
        (writer.written, result)
    }
}

struct Writer<'a> {
    order: &'a Shipment,
    marks: &'a mut Marks,
    written: usize,
}

/// A file this run wrote: what was in it, and when.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub hash: u64,
    pub at: Option<SystemTime>,
}

pub type Marks = HashMap<PathBuf, Mark>;

/// What a file holds, so it is written only when that changed.
fn hash(of: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish()
}

fn time_of(file: &Path) -> Option<SystemTime> {
    std::fs::metadata(file).ok()?.modified().ok()
}

impl Mark {
    /// Of a file that was just written, whatever is in it.
    pub fn now(file: &Path) -> Self {
        Self {
            hash: 0,
            at: time_of(file),
        }
    }

    /// Whether the file is still as it was written.
    pub fn holds(&self, file: &Path) -> bool {
        self.at.is_some() && self.at == time_of(file)
    }
}

/// The channel that a brought texture is for.
fn channel_of(path: &Path) -> Option<Channel> {
    let stem = path.file_stem()?.to_string_lossy();
    match guess(&stem).1 {
        Role::BaseColor => Some(Channel::BaseColor),
        Role::Metallic => Some(Channel::Metallic),
        Role::Roughness => Some(Channel::Roughness),
        Role::Height => Some(Channel::Height),
        Role::Emissive => Some(Channel::Emissive),
        _ => None,
    }
}

/// The maps of a tile without materials: what was baked and brought along.
pub fn bare_maps(done: &BakeSet, level: usize, tile: u32) -> Maps {
    let mut maps = Maps::new();
    for (kind, (_, image)) in prepared(done, level, tile) {
        match kind {
            Baked::Ao => maps.insert(Channel::Ao, image),
            Baked::Normal => maps.insert(Channel::Normal, image),
            _ => None,
        };
    }
    let baked = done.baked(level);
    let tile = baked.and_then(|b| b.tiles.iter().find(|t| t.number == tile));
    for (key, image) in tile.iter().flat_map(|t| &t.maps) {
        if let Key::Transfer(t) = key
            && let Some(channel) = channel_of(&t.path)
        {
            maps.entry(channel).or_insert_with(|| Arc::clone(image));
        }
    }
    maps
}

/// The mesh with a name for the material of every triangle: a material that
/// is given to it inside of an engine needs a place.
pub fn with_slots(scene: &Arc<Scene>, name: &str) -> Arc<Scene> {
    let whole = |p: &peltit_mesh::Part| p.materials.len() == p.triangles.len();
    if !scene.materials.is_empty() && scene.parts.iter().all(whole) {
        return Arc::clone(scene);
    }
    let mut out = Scene::clone(scene);
    let place = out.materials.len() as u32;
    out.materials.push(name.to_owned());
    for part in out.parts.iter_mut().filter(|p| !whole(p)) {
        part.materials.resize(part.triangles.len(), place);
    }
    Arc::new(out)
}

/// The image of one of the files.
fn picture(output: &Output, maps: &Maps, preset: &Preset) -> Result<(Image, Holds, bool), String> {
    let Some(channel) = output.map else {
        let image = output.scheme().pack(maps).map_err(|e| e.to_string())?;
        return Ok((image, Holds::Data, false));
    };
    let image = maps.get(&channel).ok_or("a map is missing")?;
    Ok(match channel {
        Channel::Normal => {
            let image = if preset.flip_y {
                normals::flipped(image)
            } else {
                Image::clone(image)
            };
            (image, Holds::Normal, preset.deep)
        }
        Channel::BaseColor | Channel::Emissive if output.linear => {
            let image = if preset.file == peltit_texture::File::Exr {
                // It makes light of colours by itself.
                return Ok((Image::clone(image), Holds::Color, false));
            } else {
                image.linear()
            };
            (image, Holds::Light, true)
        }
        Channel::BaseColor | Channel::Emissive => (Image::clone(image), Holds::Color, false),
        Channel::Height => (Image::clone(image), Holds::Data, preset.deep),
        _ => (Image::clone(image), Holds::Data, false),
    })
}

impl Writer<'_> {
    /// Writes a file unless the same is there already.
    fn put(
        &mut self,
        planned: &Planned,
        hash: u64,
        write: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        let file = self.order.folder.join(&planned.path);
        let same = |m: &Mark| m.hash == hash && m.holds(&file);
        if self.marks.get(&file).is_some_and(same) {
            return Ok(());
        }
        let fault = |reason: String| format!("{}: {reason}", file_name(&file));
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| fault(e.to_string()))?;
        }
        write(&file).map_err(fault)?;
        let at = time_of(&file);
        self.marks.insert(file, Mark { hash, at });
        self.written += 1;
        Ok(())
    }

    fn textures(&mut self, number: usize, tile: u32, maps: &Maps) -> Result<(), String> {
        let preset = &self.order.how.preset;
        for planned in &self.order.planned {
            let Content::Texture {
                set,
                tile: own,
                output,
            } = &planned.content
            else {
                continue;
            };
            if (*set, *own) != (number, tile) {
                continue;
            }
            let Some(output) = preset.textures.get(*output) else {
                continue;
            };
            let (image, holds, deep) = picture(output, maps, preset)?;
            let hash = hash((
                &image.data,
                (image.width, image.channels),
                (preset.file.extension(), holds as u8, deep),
            ));
            self.put(planned, hash, |file| {
                let done = image.write(file, preset.file, holds, deep);
                done.map_err(|e| e.to_string())
            })?;
        }
        Ok(())
    }

    fn all(&mut self, go_on: &dyn Fn() -> bool) -> Result<(), String> {
        let stopped = || Err(String::new());
        for (i, ready) in self.order.ready.iter().enumerate() {
            let bake = self.order.bake.as_deref();
            if let Some(order) = &ready.order {
                let mut reason = None;
                let mut shop = Workshop::default();
                let mut take = |tile, maps: Maps| {
                    self.textures(i, tile, &maps).map_err(|e| {
                        reason = Some(e);
                        Fault::Internal
                    })
                };
                let done = count(order, &ready.scene, bake, &mut shop, go_on, None, &mut take);
                match (done, reason) {
                    _ if !go_on() => return stopped(),
                    (_, Some(reason)) => return Err(reason),
                    (Err(Fault::Layer(t)), _) => return Err(t.failure.to_string()),
                    (Err(Fault::Internal), _) => return Err("internal error".to_owned()),
                    (Ok(()), None) => {}
                }
            } else if let Some(bake) = bake {
                for tile in &ready.set.tiles {
                    if !go_on() {
                        return stopped();
                    }
                    self.textures(i, *tile, &bare_maps(bake, ready.set.level, *tile))?;
                }
            }
        }
        for planned in &self.order.planned {
            if !go_on() {
                return stopped();
            }
            match &planned.content {
                Content::Texture { .. } => {}
                Content::Mesh { level, extra } => {
                    let Some(scene) = self.order.meshes.get(*level) else {
                        continue;
                    };
                    let bake = self.order.bake.as_ref();
                    // With a map in the colours of its points, if wished.
                    let dressed = |b: &Arc<BakeSet>| {
                        let painted = b.baked(*level)?.settings.vertex.is_some();
                        painted.then(|| b.scene(*level)).flatten().map(Arc::new)
                    };
                    let name = self.order.name.clone();
                    let scene =
                        || with_slots(&bake.and_then(dressed).unwrap_or(Arc::clone(scene)), &name);
                    let hash = hash((self.order.shape, format!("{extra:?}")));
                    self.put(planned, hash, |file| {
                        peltit_mesh::write::save_with(file, &scene(), extra)
                            .map_err(|e| e.to_string())
                    })?;
                }
                Content::Text(text) => self.put(planned, hash(text), |file| {
                    peltit_texture::write_bytes(file, text.as_bytes()).map_err(|e| e.to_string())
                })?,
            }
        }
        Ok(())
    }
}

/// The pixels between two islands that keep seams away in the small copies.
pub fn gap(size: u32) -> u32 {
    (size / 256).max(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mesh_without_materials_gets_one() {
        let mut scene = Scene::default();
        scene.parts.push(peltit_mesh::Part {
            triangles: vec![[0, 1, 2]; 3],
            ..Default::default()
        });
        let done = with_slots(&Arc::new(scene), "M");
        assert_eq!(done.materials, ["M"]);
        assert_eq!(done.parts[0].materials, [0, 0, 0]);
        assert!(Arc::ptr_eq(&with_slots(&done, "N"), &done));
    }
}
