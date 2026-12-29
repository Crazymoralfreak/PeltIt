// SPDX-License-Identifier: Apache-2.0

//! What an engine wants of an asset: which textures, how they and the mesh
//! are called, where they lie, and a script that puts them together there.
//!
//! An engine is a file of TOML. The known ones are in `presets/`, those of
//! the user in the folder `engines` beside the settings, so a new engine
//! needs no new PeltIt.

mod plan;
pub mod scripts;

use std::path::{Path, PathBuf};

use peltit_graph::Channel;
use peltit_material::{Fill, Scheme};
use peltit_texture::File;
use serde::{Deserialize, Serialize};

pub use plan::{Content, Planned, Request, Set, plan, safe_name};

/// Which script goes with the files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    #[default]
    None,
    Unreal,
    UnityUrp,
    UnityHdrp,
    Godot,
}

impl Engine {
    pub const ALL: [Engine; 5] = [
        Engine::None,
        Engine::Unreal,
        Engine::UnityUrp,
        Engine::UnityHdrp,
        Engine::Godot,
    ];

    pub fn is_unity(self) -> bool {
        matches!(self, Engine::UnityUrp | Engine::UnityHdrp)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshFile {
    #[default]
    Glb,
    Obj,
}

impl MeshFile {
    pub fn extension(self) -> &'static str {
        match self {
            MeshFile::Glb => "glb",
            MeshFile::Obj => "obj",
        }
    }

    pub fn format(self) -> peltit_mesh::Format {
        match self {
            MeshFile::Glb => peltit_mesh::Format::Gltf,
            MeshFile::Obj => peltit_mesh::Format::Obj,
        }
    }
}

/// Folders inside of the chosen one; empty for that one itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folders {
    pub textures: String,
    pub meshes: String,
    pub materials: String,
}

/// Names of files with places to fill: `{name}`, `{map}`, `{lod}`, `{tile}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Names {
    pub texture: String,
    pub mesh: String,
    pub material: String,
}

impl Default for Names {
    fn default() -> Self {
        Self {
            texture: "{name}_{map}{tile}".to_owned(),
            mesh: "{name}{lod}".to_owned(),
            material: "{name}".to_owned(),
        }
    }
}

/// One texture: a map of its own, or several packed into channels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Output {
    /// What stands for `{map}` in its name.
    pub end: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map: Option<Channel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pack: Vec<Fill>,
    /// Colour is written as light, not as screens take it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub linear: bool,
}

impl Output {
    /// The channels of a material in it.
    pub fn channels(&self) -> impl Iterator<Item = Channel> {
        let packed = self.pack.iter().filter_map(|f| match f {
            Fill::Map { channel, .. } => Some(*channel),
            Fill::Value { .. } => None,
        });
        self.map.into_iter().chain(packed)
    }

    pub fn scheme(&self) -> Scheme {
        Scheme {
            name: self.end.clone(),
            channels: self.pack.clone(),
        }
    }

    pub fn is_colour(&self) -> bool {
        matches!(self.map, Some(Channel::BaseColor | Channel::Emissive))
    }

    fn is_sound(&self) -> bool {
        if self.map.is_some() {
            let name = Scheme {
                name: self.end.clone(),
                channels: vec![Fill::Value { value: 0.0 }; 3],
            };
            self.pack.is_empty() && name.is_sound()
        } else {
            self.scheme().is_sound()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    #[serde(default)]
    pub engine: Engine,
    /// Green of the normals down, as DirectX has it.
    #[serde(default)]
    pub flip_y: bool,
    #[serde(default)]
    pub mesh: MeshFile,
    /// The mesh names the textures, so it comes with its material.
    #[serde(default)]
    pub linked: bool,
    /// For OBJ, which does not say it: Z is up.
    #[serde(default)]
    pub z_up: bool,
    /// For OBJ: how many units a metre has.
    #[serde(default = "one")]
    pub scale: f32,
    #[serde(default)]
    pub file: File,
    /// 16 bits for normals and heights, where the kind of file has them.
    #[serde(default = "yes")]
    pub deep: bool,
    #[serde(default)]
    pub folders: Folders,
    #[serde(default)]
    pub names: Names,
    #[serde(default)]
    pub textures: Vec<Output>,
}

fn one() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

const KNOWN: [&str; 5] = [
    include_str!("../presets/unreal.toml"),
    include_str!("../presets/unity_urp.toml"),
    include_str!("../presets/unity_hdrp.toml"),
    include_str!("../presets/godot.toml"),
    include_str!("../presets/gltf.toml"),
];

/// The longest name or folder.
const LONGEST: usize = 120;

impl Default for Preset {
    fn default() -> Self {
        let first = Self::known().into_iter().next();
        first.unwrap_or(Self {
            name: String::new(),
            engine: Engine::None,
            flip_y: false,
            mesh: MeshFile::Glb,
            linked: false,
            z_up: false,
            scale: one(),
            file: File::Png,
            deep: true,
            folders: Folders::default(),
            names: Names::default(),
            textures: Vec::new(),
        })
    }
}

impl Preset {
    pub fn known() -> Vec<Self> {
        KNOWN
            .iter()
            .filter_map(|t| toml::from_str(t).ok())
            .collect()
    }

    pub fn from_toml(text: &str) -> Result<Self, String> {
        let preset: Self = toml::from_str(text).map_err(|e| e.message().to_owned())?;
        preset.check().map(|()| preset)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    /// Whether it makes sense: a file may say anything.
    pub fn check(&self) -> Result<(), String> {
        let named = !self.name.trim().is_empty() && self.name.chars().count() <= LONGEST;
        if !named {
            return Err("the preset has no name".to_owned());
        }
        for folder in [
            &self.folders.textures,
            &self.folders.meshes,
            &self.folders.materials,
        ] {
            // Only down from the chosen folder.
            let down = folder.split('/').all(|p| {
                let odd = |c: char| c.is_control() || r#"\:*?"<>|"#.contains(c);
                !p.starts_with('.') && !p.ends_with([' ', '.']) && !p.contains(odd)
            });
            if !down || folder.starts_with('/') || folder.len() > LONGEST {
                return Err(format!("the folder {folder} is not allowed"));
            }
        }
        let names = &self.names;
        for name in [&names.texture, &names.mesh, &names.material] {
            let odd = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
            if !name.contains("{name}") || name.contains(odd) || name.len() > LONGEST {
                return Err(format!("the name {name} is not allowed"));
            }
        }
        if !names.texture.contains("{map}") {
            return Err("all textures would have one name".to_owned());
        }
        if !(self.scale.is_finite() && (1e-6..=1e6).contains(&self.scale)) {
            return Err("the scale makes no sense".to_owned());
        }
        if self.textures.len() > 32 || !self.textures.iter().all(Output::is_sound) {
            return Err("a texture makes no sense".to_owned());
        }
        let mut ends: Vec<String> = self.textures.iter().map(|t| t.end.to_lowercase()).collect();
        ends.sort_unstable();
        ends.dedup();
        if ends.len() < self.textures.len() {
            return Err("two textures have the same name".to_owned());
        }
        Ok(())
    }

    /// The texture that holds `channel` alone or packed, and in which of its
    /// channels, unless it is upside down there.
    pub fn place(&self, channel: Channel) -> Option<(usize, usize, bool)> {
        let all = self.textures.iter().enumerate();
        all.filter_map(|(i, t)| {
            if t.map == Some(channel) {
                return Some((i, 0, false));
            }
            t.pack.iter().enumerate().find_map(|(c, f)| match f {
                Fill::Map { channel: h, invert } if *h == channel => Some((i, c, *invert)),
                _ => None,
            })
        })
        .next()
    }
}

/// The presets of the user, by their files. What cannot be read is told with
/// the reason.
pub fn own(folder: &Path) -> Vec<(PathBuf, Result<Preset, String>)> {
    let Ok(list) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let files = list.flatten().map(|e| e.path());
    let mut files: Vec<PathBuf> = files
        .filter(|f| {
            f.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("toml"))
        })
        .collect();
    files.sort();
    files.truncate(200);
    let read = |f: &PathBuf| {
        let size = std::fs::metadata(f).map_err(|e| e.to_string())?.len();
        if size > 1 << 20 {
            return Err("the file is too large".to_owned());
        }
        let text = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
        Preset::from_toml(&text)
    };
    files.into_iter().map(|f| (f.clone(), read(&f))).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
