// SPDX-License-Identifier: Apache-2.0

//! The maps of the materials on a model, tile by tile.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use peltit_bake::{Key, Map};
use peltit_graph::{Baked, Channel, Engine, Graph, Maps};
use peltit_material::{Layer, Stage, Studio, Tools, Trouble, island, wear};
use peltit_mesh::Scene;
use peltit_project::{Area, Textures, Worn};
use peltit_texture::{Image, normals};

use crate::bake::Set;

/// How far a material goes on beyond its islands, for maps of 1024.
const PADDING: u32 = 8;

/// What the maps are made of.
#[derive(Clone, PartialEq)]
pub struct Order {
    pub layers: Vec<Worn>,
    pub low: u64,
    /// The bake and the level whose maps are used.
    pub bake: Option<(u64, usize)>,
    pub size: u32,
    /// Changes when a file that the layers read was written anew.
    pub files: u64,
}

/// Why there are no maps.
#[derive(Debug)]
pub enum Fault {
    Layer(Trouble),
    /// The program itself failed.
    Internal,
}

/// The baked maps of a tile, with a number for each.
pub type Prepared = HashMap<Baked, (u64, Arc<Image>)>;

/// What is kept between two runs.
#[derive(Default)]
pub struct Workshop {
    /// By tile.
    engines: Vec<Engine>,
    /// Of which bake the engines have the maps.
    baked: Option<(u64, usize)>,
    /// The model and the strokes on it, and which model that is.
    pub studio: Studio,
    low: Option<u64>,
}

pub type Covered = Vec<Vec<bool>>;

/// The triangles that a material covers, by part; None if its island is gone.
pub fn covered(on: &Area, scene: &Scene) -> Option<Covered> {
    let none = || scene.parts.iter().map(|p| vec![false; p.triangles.len()]);
    match on {
        Area::All => Some(none().map(|p| vec![true; p.len()]).collect()),
        Area::Material { name } => {
            let number = scene.materials.iter().position(|m| m == name)? as u32;
            let part = |p: &peltit_mesh::Part| p.materials.iter().map(|m| *m == number).collect();
            Some(scene.parts.iter().map(part).collect())
        }
        Area::Island {
            part,
            triangle,
            shape,
        } => {
            if *shape != peltit_uv::shape(scene) {
                return None;
            }
            let mut out: Covered = none().collect();
            *out.get_mut(*part as usize)? = island(scene.parts.get(*part as usize)?, *triangle);
            Some(out)
        }
    }
}

/// The materials without what the maps do not depend on.
pub fn bare(layers: &[Worn]) -> Vec<Worn> {
    let mut layers = layers.to_vec();
    for layer in &mut layers {
        layer.name.clear();
        layer.group.clear();
        layer.graph = flat(&layer.graph);
    }
    layers
}

/// A graph without the places of its nodes.
pub fn flat(graph: &Graph) -> Graph {
    let mut graph = graph.clone();
    graph.nodes.iter_mut().for_each(|n| n.at = [0.0; 2]);
    graph
}

/// Whether a material has a place on `scene`.
pub fn has_place(on: &Area, scene: &Scene) -> bool {
    match on {
        Area::All => true,
        Area::Material { name } => scene.materials.contains(name),
        Area::Island { shape, .. } => *shape == peltit_uv::shape(scene),
    }
}

pub fn prepared(done: &Set, level: usize, tile: u32) -> Prepared {
    let Some(baked) = done.baked(level) else {
        return Prepared::new();
    };
    let Some(tile) = baked.tiles.iter().find(|t| t.number == tile) else {
        return Prepared::new();
    };
    let kinds = [
        (Baked::Ao, Map::Ao),
        (Baked::Curvature, Map::Curvature),
        (Baked::Thickness, Map::Thickness),
        (Baked::Cavity, Map::Cavity),
        (Baked::Normal, Map::Normal),
    ];
    let number = done.stamp * 64 + level as u64;
    let one = |(kind, map)| {
        let image = Arc::clone(tile.map(&Key::Map(map))?);
        let image = if kind == Baked::Normal && baked.settings.flip_y {
            Arc::new(normals::flipped(&image))
        } else {
            image
        };
        Some((kind, (number, image)))
    };
    kinds.into_iter().filter_map(one).collect()
}

/// Counts the maps of every tile and gives them to `take`. `stage` is made
/// ready to paint the layer it names, unless that is hidden.
pub fn count(
    order: &Order,
    scene: &Scene,
    bake: Option<&Set>,
    shop: &mut Workshop,
    go_on: &dyn Fn() -> bool,
    mut stage: Option<(usize, &mut Stage)>,
    take: &mut dyn FnMut(u32, Maps) -> Result<(), Fault>,
) -> Result<(), Fault> {
    let worn: Vec<(usize, &Worn, Option<Covered>)> = order
        .layers
        .iter()
        .enumerate()
        .filter(|(_, w)| !w.hidden)
        .filter_map(|(i, w)| match &w.on {
            Area::All => Some((i, w, None)),
            on => Some((i, w, Some(covered(on, scene)?))),
        })
        .collect();
    type On = Box<dyn Fn(u32, u32) -> bool + Sync>;
    let ons: Vec<Option<On>> = worn
        .iter()
        .map(|(_, _, on)| {
            let on = on.clone()?;
            Some(Box::new(move |p: u32, t: u32| {
                let part = on.get(p as usize);
                part.and_then(|p| p.get(t as usize)) == Some(&true)
            }) as On)
        })
        .collect();
    let layers: Vec<Layer<'_>> = worn
        .iter()
        .zip(&ons)
        .map(|((_, w, _), on)| Layer {
            graph: &w.graph,
            times: w.times,
            offset: w.offset,
            adjust: &w.adjust,
            on: on.as_deref(),
            look: &w.look,
        })
        .collect();
    if shop.low != Some(order.low) {
        shop.studio = Studio::default();
        shop.low = Some(order.low);
    }
    let sides = |l: &Layer<'_>| l.look.lay.needs_places();
    if shop.studio.along.is_none() && layers.iter().any(sides) {
        let along = scene.parts.iter().map(peltit_bake::tangents).collect();
        shop.studio.along = Some(Arc::new(along));
    }
    let wanted = stage.as_ref().map(|s| s.0);
    let painted = wanted.and_then(|n| worn.iter().position(|w| w.0 == n));
    let tiles = tiles(scene);
    let last = tiles.last().copied().unwrap_or(0) as usize;
    if shop.baked != order.bake || shop.engines.len() <= last {
        shop.engines.resize_with(last + 1, Engine::default);
        for (tile, engine) in shop.engines.iter_mut().enumerate() {
            let maps = bake.zip(order.bake);
            let maps = maps.map(|(b, (_, level))| prepared(b, level, tile as u32));
            engine.set_baked(maps.unwrap_or_default());
        }
        shop.baked = order.bake;
    }
    let level = order.bake.map_or(0, |b| b.1);
    let has = |map| {
        let of = match map {
            Baked::Ao => Map::Ao,
            Baked::Curvature => Map::Curvature,
            Baked::Thickness => Map::Thickness,
            Baked::Cavity => Map::Cavity,
            Baked::Normal => Map::Normal,
        };
        let tile = bake.and_then(|b| b.baked(level)?.tiles.first());
        tile.is_some_and(|t| t.map(&Key::Map(of)).is_some())
    };
    let padding = (order.size * PADDING / 1024).max(2);
    for tile in tiles {
        let Some(engine) = shop.engines.get_mut(tile as usize) else {
            continue;
        };
        let tools = Tools {
            engine,
            studio: &mut shop.studio,
            has: &has,
            go_on,
            stage: painted.zip(stage.as_mut().map(|s| &mut *s.1)),
        };
        let maps = wear(tools, &layers, scene, (tile, order.size, padding));
        let maps = maps.map_err(|mut t| {
            // Hidden ones were left out.
            t.layer = worn.get(t.layer).map_or(0, |w| w.0);
            Fault::Layer(t)
        })?;
        take(tile, maps)?;
    }
    Ok(())
}

/// The tiles of UDIM that the model uses, from 0.
pub fn tiles(scene: &Scene) -> Vec<u32> {
    let uvs = scene.parts.iter().flat_map(|p| &p.uvs);
    let mut out: Vec<u32> = uvs
        .filter_map(|[a, b, c]| {
            let middle = (*a + *b + *c) / 3.0;
            let (x, y) = (middle.x.floor(), -middle.y.floor());
            let known = (0.0..10.0).contains(&x) && (0.0..10.0).contains(&y);
            known.then_some((x + y * 10.0) as u32)
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The files of the textures: the end of the name, what is in it, and
/// whether it has 16 bits.
pub enum Part {
    Channel(Channel),
    Packed(usize),
}

pub fn channel_end(channel: Channel) -> &'static str {
    match channel {
        Channel::BaseColor => "BaseColor",
        Channel::Metallic => "Metallic",
        Channel::Roughness => "Roughness",
        Channel::Normal => "Normal",
        Channel::Ao => "AO",
        Channel::Height => "Height",
        Channel::Emissive => "Emissive",
    }
}

/// Which files there are for one tile. What a packed image holds does not
/// come a second time.
pub fn parts(layers: &[Worn], how: &Textures) -> Vec<(String, Part)> {
    let relief = |l: &Worn| l.look.ink && l.look.marks.0.iter().any(|m| m.ink.height.is_some());
    let used = |c| {
        let one = |l: &Worn| l.graph.output(c).is_some() || c == Channel::Height && relief(l);
        layers.iter().any(one)
    };
    let packed = |c| {
        let fills = how.packed.iter().flat_map(|s| &s.channels);
        let mut held = fills.filter_map(|f| match f {
            peltit_material::Fill::Map { channel, .. } => Some(*channel),
            peltit_material::Fill::Value { .. } => None,
        });
        held.any(|h| h == c)
    };
    let mut out: Vec<(String, Part)> = Channel::ALL
        .into_iter()
        .filter(|c| match c {
            Channel::BaseColor | Channel::Normal => true,
            Channel::Emissive => used(*c),
            Channel::Height => used(*c) && !packed(*c),
            c => !packed(*c),
        })
        .map(|c| (channel_end(c).to_owned(), Part::Channel(c)))
        .collect();
    let all = how.packed.iter().enumerate();
    out.extend(all.map(|(i, s)| (s.name.clone(), Part::Packed(i))));
    out
}

pub fn texture_files(
    scene: &Scene,
    folder: &Path,
    name: &str,
    parts: &[(String, Part)],
) -> Vec<PathBuf> {
    let tiles = tiles(scene);
    let many = tiles.last().is_some_and(|t| *t > 0);
    let one = |tile: u32, end: &str| {
        let tile = if many {
            format!(".{}", 1001 + tile)
        } else {
            String::new()
        };
        folder.join(format!("{name}_{end}{tile}.png"))
    };
    let all = tiles.iter();
    all.flat_map(|t| parts.iter().map(move |p| one(*t, &p.0)))
        .collect()
}

pub fn write_part(
    file: &Path,
    part: &Part,
    maps: &Maps,
    how: &Textures,
) -> Result<(), peltit_texture::Error> {
    match part {
        Part::Channel(channel) => {
            let Some(image) = maps.get(channel) else {
                return Ok(());
            };
            let deep = matches!(channel, Channel::Normal | Channel::Height);
            if *channel == Channel::Normal && how.flip_y {
                return normals::flipped(image).write_png(file, deep);
            }
            image.write_png(file, deep)
        }
        Part::Packed(i) => match how.packed.get(*i) {
            Some(scheme) => scheme.pack(maps)?.write_png(file, false),
            None => Ok(()),
        },
    }
}
