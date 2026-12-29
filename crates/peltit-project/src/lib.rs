// SPDX-License-Identifier: Apache-2.0

//! A project is a graph: nodes that read, change and make things, joined by
//! what flows between them. The pages of the window change the nodes of the
//! standard chain, the canvas shows the same graph.
//!
//! The file `.peltit` is a ZIP archive with `project.json`; painted layers
//! will lie beside it. Models stay where they are, the project has only
//! their paths: relative for what lies next to the project, so a folder can
//! be moved or handed over as a whole.

mod file;
mod graph;
mod history;
mod json;
mod recipe;

use std::collections::BTreeMap;
use std::path::PathBuf;

use peltit_bake::Settings as Bake;
use peltit_engines::Preset;
use peltit_graph::{Channel, Graph};
use peltit_material::{Adjust, Look, Scheme};
use peltit_mesh::{Frame, Repair};
use peltit_uv::Settings;
use serde::{Deserialize, Serialize};

pub use file::{Error, Loaded, load, paths, read, save, write};
pub use graph::{BRANCHES, Kind, MOST, Node, Note, Project, Source, Wire};
pub use history::History;
pub use json::{from_value, value_of};
pub use recipe::{RECIPE, Recipe};

/// The version of the file. It grows when an older PeltIt could not read
/// the file rightly.
pub const FORMAT: u32 = 6;
pub const EXTENSION: &str = "peltit";

/// What a model is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    High,
    Low,
    Cage,
    /// Lies over the High-Poly.
    Decals,
}

impl Slot {
    pub const ALL: [Slot; 4] = [Slot::High, Slot::Low, Slot::Cage, Slot::Decals];
}

/// What a node does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    /// Reads a model.
    Model {
        slot: Slot,
        path: PathBuf,
        /// More files whose models share the map of this one.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        more: Vec<PathBuf>,
        /// For files that do not say it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame: Option<Frame>,
    },
    /// Repairs the model of its input.
    Repair {
        #[serde(flatten)]
        what: Repair,
    },
    /// Gives the model of its input a new UV.
    Unwrap {
        #[serde(flatten)]
        how: Settings,
    },
    /// Takes triangles away, so the model of its input becomes a Low-Poly.
    Reduce { triangles: u32 },
    /// Makes levels of detail from the model of its input.
    Levels {
        #[serde(flatten)]
        what: Levels,
    },
    /// Makes maps. It takes from the Low-Poly first, then from what there is
    /// of the High-Poly, the cage and the decals, in this order.
    Bake {
        #[serde(flatten)]
        how: Box<Bake>,
    },
    /// Makes the maps of its input larger with a neural network.
    Enlarge {
        /// 2 or 4.
        times: u32,
        /// With the slower model, which draws finer.
        #[serde(default)]
        fine: bool,
    },
    /// Puts materials on the Low-Poly; the baked maps come from its input.
    Material {
        layers: Vec<Worn>,
        #[serde(default)]
        textures: Textures,
    },
    /// Writes the asset for an engine.
    Export {
        #[serde(flatten)]
        how: Box<Export>,
    },
    /// Writes the baked maps as they are.
    Maps {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<PathBuf>,
    },
    /// Gives the Low-Polys of a folder one after another; models beside them
    /// that are called alike are their High-Poly and cage.
    Files {
        folder: PathBuf,
        /// The folders in it too.
        #[serde(default)]
        deep: bool,
    },
    /// Sends the asset one way or the other.
    Check {
        #[serde(flatten)]
        when: When,
    },
    /// Makes the maps of its input again with a wider reach of the rays, as
    /// long as the question holds and no more than so many times.
    Retry {
        #[serde(flatten)]
        when: When,
        times: u32,
        /// How much wider each time.
        wider: f32,
    },
    /// Goes on with the first of its inputs that has something.
    Join,
}

/// Where the asset goes, and how. The preset is here as a whole: the one it
/// was taken from may change or be missing on another computer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Export {
    pub preset: Preset,
    /// None: the name of the Low-Poly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
}

impl Export {
    fn is_sound(&self) -> bool {
        let short = |n: &String| n.chars().count() <= 200;
        self.preset.check().is_ok() && self.name.as_ref().is_none_or(short)
    }
}

/// Which part of the model a material covers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Area {
    #[default]
    All,
    /// What has this material in the file of the model.
    Material { name: String },
    /// The island of this triangle of a part. It holds as long as the
    /// triangles are those of `shape`.
    Island {
        part: u32,
        triangle: u32,
        shape: u64,
    },
}

/// A material on the model. Later ones cover those before them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Worn {
    pub name: String,
    pub graph: Graph,
    #[serde(default)]
    pub on: Area,
    /// How often its images and noises repeat across the map.
    #[serde(default = "once")]
    pub times: [u32; 2],
    #[serde(default)]
    pub offset: [f32; 2],
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub adjust: BTreeMap<Channel, Adjust>,
    #[serde(default)]
    pub hidden: bool,
    /// How it lies over those below it, and what is painted.
    #[serde(default, skip_serializing_if = "is_usual")]
    pub look: Look,
    /// Layers in a row with the same name here are shown as one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
}

fn is_usual(look: &Look) -> bool {
    *look == Look::default()
}

/// How the textures of the materials are written.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Textures {
    /// None: as large as the baked maps.
    pub size: Option<u32>,
    /// Green of the normals down, as DirectX and Unreal want it.
    pub flip_y: bool,
    /// Images that hold several channels.
    pub packed: Vec<Scheme>,
}

impl Textures {
    fn is_sound(&self) -> bool {
        self.size.is_none_or(|s| (16..=16384).contains(&s))
            && self.packed.len() <= 32
            && self.packed.iter().all(Scheme::is_sound)
    }
}

fn once() -> [u32; 2] {
    [1, 1]
}

impl Worn {
    /// As many as fit into the bits of a pixel's mask.
    pub const MOST: usize = 32;

    pub fn new(name: String, graph: Graph, on: Area) -> Self {
        Self {
            name,
            graph,
            on,
            times: once(),
            offset: [0.0; 2],
            adjust: BTreeMap::new(),
            hidden: false,
            look: Look::default(),
            group: String::new(),
        }
    }

    /// An empty layer for the brush: of colours, or of a material.
    pub fn painted(name: String, graph: Option<Graph>) -> Self {
        let look = Look::painted(graph.is_none());
        Self {
            look,
            ..Self::new(name, graph.unwrap_or_default(), Area::All)
        }
    }

    fn check(&self) -> Result<(), String> {
        let adjust = self.adjust.values().all(Adjust::is_sound);
        let times =
            adjust && self.look.is_sound() && self.times.iter().all(|t| (1..=512).contains(t));
        if !times || !self.offset.iter().all(|o| (0.0..=1.0).contains(o)) {
            return Err(format!("the material {} has senseless numbers", self.name));
        }
        self.graph.check()
    }
}

/// Levels of detail after the first one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Levels {
    /// The share of the triangles each keeps, from 0 to 1.
    pub shares: Vec<f32>,
    /// Each gets maps of its own; else all use those of the first.
    pub bake: bool,
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            shares: vec![0.5, 0.25, 0.12],
            bake: false,
        }
    }
}

impl Levels {
    pub const MOST: usize = 7;

    fn is_sound(&self) -> bool {
        (1..=Self::MOST).contains(&self.shares.len())
            && self.shares.iter().all(|s| (0.001..=1.0).contains(s))
    }
}

impl Op {
    fn check(&self, id: u32) -> Result<(), String> {
        if let Op::Material { layers, .. } = self {
            layers.iter().try_for_each(Worn::check)?;
        }
        let sound = match self {
            Op::Material { layers, textures } => layers.len() <= Worn::MOST && textures.is_sound(),
            Op::Unwrap { how } => how.is_sound(),
            Op::Bake { how } => how.is_sound(),
            Op::Levels { what } => what.is_sound(),
            Op::Reduce { triangles } => *triangles > 0,
            Op::Export { how } => how.is_sound(),
            Op::Model { frame, .. } => frame.is_none_or(|f| f.unit.is_finite() && f.unit > 0.0),
            Op::Enlarge { times, .. } => matches!(times, 2 | 4),
            Op::Check { when } => when.is_sound(),
            Op::Retry { when, times, wider } => {
                when.is_sound()
                    && when.what == Measure::Missed
                    && (1..=10).contains(times)
                    && (1.1..=10.0).contains(wider)
            }
            Op::Maps { .. } | Op::Files { .. } | Op::Repair { .. } | Op::Join => true,
        };
        if sound {
            Ok(())
        } else {
            Err(format!("node {id} has senseless numbers"))
        }
    }
}

/// Something of an asset that a number tells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// The percent of the pixels whose rays hit nothing.
    #[default]
    Missed,
    Triangles,
    /// Triangles with faults that a bake would show.
    Faults,
    /// Parts without a UV.
    NoUv,
}

impl Measure {
    pub const ALL: [Measure; 4] = [
        Measure::Missed,
        Measure::Triangles,
        Measure::Faults,
        Measure::NoUv,
    ];

    /// What must have flown in to know it.
    pub fn needs(self) -> Kind {
        match self {
            Measure::Missed => Kind::Maps,
            _ => Kind::Mesh,
        }
    }
}

/// A question to an asset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct When {
    pub what: Measure,
    /// Asks for less than the limit, not for more.
    pub below: bool,
    pub limit: f64,
}

impl When {
    pub fn holds(&self, value: f64) -> bool {
        if self.below {
            value < self.limit
        } else {
            value > self.limit
        }
    }

    fn is_sound(&self) -> bool {
        (0.0..=1e9).contains(&self.limit)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
