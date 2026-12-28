// SPDX-License-Identifier: Apache-2.0

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// A map that rays can make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Map {
    /// In tangent space, as MikkTSpace has it.
    Normal,
    /// In the space of the model.
    WorldNormal,
    Ao,
    Curvature,
    Cavity,
    Thickness,
    Id,
    Position,
    /// The vertex colours of the High-Poly, and the decals.
    Color,
}

impl Map {
    pub const ALL: [Map; 9] = [
        Map::Normal,
        Map::Ao,
        Map::Curvature,
        Map::Cavity,
        Map::Thickness,
        Map::Id,
        Map::Position,
        Map::WorldNormal,
        Map::Color,
    ];

    /// How its file is called.
    pub fn name(self) -> &'static str {
        match self {
            Map::Normal => "Normal",
            Map::WorldNormal => "WorldNormal",
            Map::Ao => "AO",
            Map::Curvature => "Curvature",
            Map::Cavity => "Cavity",
            Map::Thickness => "Thickness",
            Map::Id => "ID",
            Map::Position => "Position",
            Map::Color => "Color",
        }
    }

    pub fn channels(self) -> u8 {
        match self {
            Map::Ao | Map::Curvature | Map::Cavity | Map::Thickness => 1,
            _ => 3,
        }
    }

    /// Whether 8 bits would show steps.
    pub fn is_deep(self) -> bool {
        !matches!(self, Map::Id | Map::Color)
    }
}

/// Which surfaces a ray may hit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    #[default]
    All,
    /// Only objects of the same name: `blade_low` and `blade_high`.
    Name,
    /// Only the same material.
    Material,
}

/// How far rays go, in metres.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reach {
    /// Out from the Low-Poly: where the rays begin.
    pub front: f32,
    /// And in.
    pub back: f32,
}

/// What a transferred image holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Color,
    /// Roughness, masks and the like.
    Data,
    /// A normal map in the tangent space of its model.
    Normal,
}

/// Where the UV of a transferred image comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum From {
    /// The UV the Low-Poly has in its file.
    #[default]
    Old,
    High,
}

/// A finished image that is brought to the new UV.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transfer {
    pub path: PathBuf,
    pub kind: Kind,
    pub from: From,
    /// Its green looks down, as DirectX has it.
    #[serde(default)]
    pub flip_y: bool,
}

impl Transfer {
    /// How its map is called.
    pub fn name(&self) -> String {
        let stem = self.path.file_stem().unwrap_or_default();
        stem.to_string_lossy().into_owned()
    }
}

/// The images on the decals.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Decal {
    /// Its alpha tells where the decal is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal: Option<PathBuf>,
}

/// What the brush did to the cage, by part and point.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Paint {
    /// The shape of the model it was painted on.
    pub shape: u64,
    /// How far the rays begin, against the rest; 128 changes nothing.
    #[serde(with = "packed", skip_serializing_if = "is_empty")]
    pub spread: Arc<Vec<Vec<u8>>>,
    /// How much the rays follow the faces, not the smooth surface.
    #[serde(with = "packed", skip_serializing_if = "is_empty")]
    pub lean: Arc<Vec<Vec<u8>>>,
}

fn is_empty(list: &Arc<Vec<Vec<u8>>>) -> bool {
    list.is_empty()
}

/// What [`Paint::spread`] stands for: from an eighth to eight times.
pub fn spread_factor(v: u8) -> f32 {
    8f32.powf((f32::from(v) - 128.0) / 127.0)
}

mod packed {
    use std::sync::Arc;

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(list: &Arc<Vec<Vec<u8>>>, s: S) -> Result<S::Ok, S::Error> {
        let text: Vec<String> = list.iter().map(|p| STANDARD.encode(p)).collect();
        text.serialize(s)
    }

    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Arc<Vec<Vec<u8>>>, D::Error> {
        let text = Vec::<String>::deserialize(d)?;
        let list: Result<_, _> = text.iter().map(|t| STANDARD.decode(t)).collect();
        list.map(Arc::new).map_err(serde::de::Error::custom)
    }
}

/// All that makes maps from models. None in a distance: found from the
/// models.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub maps: Vec<Map>,
    pub size: u32,
    /// Samples along each side of a pixel.
    pub samples: u32,
    /// Pixels grown over the edges of the islands.
    pub padding: u32,
    pub reach: Option<Reach>,
    pub matching: Match,
    /// Rays go through the inner sides of faces.
    pub cull: bool,
    /// Green looks down, as DirectX and Unreal have it.
    pub flip_y: bool,
    /// The most rays of a pixel for soft maps.
    pub rays: u32,
    /// Fewer rays where they agree.
    pub adaptive: bool,
    pub ao_reach: Option<f32>,
    /// Objects do not darken each other.
    pub ao_alone: bool,
    pub curvature_reach: Option<f32>,
    pub curvature_strength: f32,
    pub cavity_reach: Option<f32>,
    pub cavity_strength: f32,
    pub thickness_reach: Option<f32>,
    /// Colours of the ID by object, not by material.
    pub id_by_object: bool,
    /// Materials and objects that are left out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skip_materials: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skip_objects: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub transfers: Vec<Transfer>,
    pub decal: Decal,
    /// A map that goes into the vertex colours.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertex: Option<Map>,
    pub paint: Paint,
    /// Only the processor.
    pub cpu: bool,
    /// The noise of soft maps is taken out by a neural network.
    pub denoise: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            maps: vec![Map::Normal, Map::Ao, Map::Curvature],
            size: 4096,
            samples: 2,
            padding: 16,
            reach: None,
            matching: Match::All,
            cull: true,
            flip_y: false,
            rays: 64,
            adaptive: true,
            ao_reach: None,
            ao_alone: false,
            curvature_reach: None,
            curvature_strength: 1.0,
            cavity_reach: None,
            cavity_strength: 1.0,
            thickness_reach: None,
            id_by_object: false,
            skip_materials: Vec::new(),
            skip_objects: Vec::new(),
            transfers: Vec::new(),
            decal: Decal::default(),
            vertex: None,
            paint: Paint::default(),
            cpu: false,
            denoise: false,
        }
    }
}

impl Settings {
    /// Whether the numbers make sense: they may come from any file.
    pub fn is_sound(&self) -> bool {
        let long = |x: f32| (0.0..1e6).contains(&x);
        let reaches = [
            self.ao_reach,
            self.curvature_reach,
            self.cavity_reach,
            self.thickness_reach,
        ];
        (16..=peltit_texture::MAX_SIDE).contains(&self.size)
            && matches!(self.samples, 1 | 2 | 4)
            && self.padding <= 256
            && (4..=4096).contains(&self.rays)
            && self
                .reach
                .is_none_or(|r| long(r.front) && long(r.back) && r.front + r.back > 0.0)
            && reaches.iter().flatten().all(|r| long(*r) && *r > 0.0)
            && long(self.curvature_strength)
            && long(self.cavity_strength)
            && self.transfers.len() <= 32
    }

    /// The same, quick and rough: to look at the cage and the seams.
    pub fn draft(&self) -> Self {
        let size = (self.size / 4).clamp(256.min(self.size), 1024);
        Self {
            size,
            samples: 1,
            rays: self.rays.min(16),
            padding: (self.padding * size / self.size).max(1),
            ..self.clone()
        }
    }

    /// Whether `other` sends the same rays at the same pixels.
    pub(crate) fn same_rays(&self, other: &Self) -> bool {
        (
            self.size,
            self.samples,
            self.padding,
            self.matching,
            self.cull,
        ) == (
            other.size,
            other.samples,
            other.padding,
            other.matching,
            other.cull,
        ) && self.reach == other.reach
            && self.skip_materials == other.skip_materials
            && self.skip_objects == other.skip_objects
            && self.decal == other.decal
            && self.paint == other.paint
    }

    /// Whether `map` is made alike by both, given the same rays.
    pub(crate) fn same_map(&self, other: &Self, map: Map) -> bool {
        let soft =
            (self.rays, self.adaptive, self.denoise) == (other.rays, other.adaptive, other.denoise);
        match map {
            Map::Normal => self.flip_y == other.flip_y,
            Map::Ao => soft && self.ao_reach == other.ao_reach && self.ao_alone == other.ao_alone,
            Map::Curvature => {
                soft && self.curvature_reach == other.curvature_reach
                    && self.curvature_strength == other.curvature_strength
            }
            Map::Cavity => {
                soft && self.cavity_reach == other.cavity_reach
                    && self.cavity_strength == other.cavity_strength
            }
            Map::Thickness => soft && self.thickness_reach == other.thickness_reach,
            Map::Id => self.id_by_object == other.id_by_object,
            Map::WorldNormal | Map::Position | Map::Color => true,
        }
    }
}
