// SPDX-License-Identifier: Apache-2.0

//! The texts that put the files together inside of an engine.

use std::path::{Path, PathBuf};

use peltit_graph::Channel;
use peltit_material::Fill;
use serde::Serialize;

use crate::{Engine, Output, Preset};

/// A texture as a script sees it.
#[derive(Clone, Debug, Serialize)]
pub struct Texture {
    /// Which set, and so which material, it belongs to.
    pub set: usize,
    /// The first tile, with `/` between folders.
    pub file: String,
    pub srgb: bool,
    pub normal: bool,
    /// What it holds.
    pub holds: Vec<Held>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Held {
    pub channel: Channel,
    /// `rgb`, or one of `r`, `g`, `b`, `a`.
    pub at: &'static str,
    pub invert: bool,
}

/// A path as scripts write it, whatever the system.
fn slashed(path: &Path) -> String {
    let parts = path.iter().map(|p| p.to_string_lossy());
    parts.collect::<Vec<_>>().join("/")
}

impl Texture {
    pub(crate) fn new(set: usize, path: &Path, output: &Output, preset: &Preset) -> Self {
        let holds = match output.map {
            Some(channel) => {
                let grey = !matches!(
                    channel,
                    Channel::BaseColor | Channel::Emissive | Channel::Normal
                );
                vec![Held {
                    channel,
                    at: if grey { "r" } else { "rgb" },
                    invert: false,
                }]
            }
            None => {
                let mut holds: Vec<Held> = Vec::new();
                for (fill, at) in output.pack.iter().zip(["r", "g", "b", "a"]) {
                    if let Fill::Map { channel, invert } = fill
                        && !holds.iter().any(|h| h.channel == *channel)
                    {
                        holds.push(Held {
                            channel: *channel,
                            at,
                            invert: *invert,
                        });
                    }
                }
                holds
            }
        };
        let light = output.linear || preset.file == peltit_texture::File::Exr;
        Self {
            set,
            file: slashed(path),
            srgb: output.is_colour() && !light,
            normal: output.map == Some(Channel::Normal),
            holds,
        }
    }

    /// Whether `channel` is there as it is.
    pub(crate) fn holds_plain(&self, channel: Channel, at: &str) -> bool {
        self.at(channel).is_some_and(|h| h.at == at && !h.invert)
    }

    fn at(&self, channel: Channel) -> Option<&Held> {
        self.holds.iter().find(|h| h.channel == channel)
    }
}

pub(crate) struct Asset<'a> {
    pub name: &'a str,
    pub textures: &'a [Texture],
    pub meshes: &'a [PathBuf],
    /// One for each set, without an extension.
    pub materials: &'a [PathBuf],
    pub slots: &'a [String],
    pub udim: bool,
    pub flip_y: bool,
}

/// What the scripts read.
#[derive(Serialize)]
struct Told<'a> {
    name: &'a str,
    textures: &'a [Texture],
    meshes: Vec<String>,
    materials: Vec<String>,
    slots: &'a [String],
    udim: bool,
    flip_y: bool,
    hdrp: bool,
}

const UNREAL: &str = include_str!("scripts/import_to_unreal.py");
const UNITY: &str = include_str!("scripts/PeltItImporter.cs");

pub(crate) fn texts(asset: &Asset<'_>, engine: Engine) -> Vec<(PathBuf, String)> {
    let told = Told {
        name: asset.name,
        textures: asset.textures,
        meshes: asset.meshes.iter().map(|m| slashed(m)).collect(),
        materials: asset.materials.iter().map(|m| slashed(m)).collect(),
        slots: asset.slots,
        udim: asset.udim,
        flip_y: asset.flip_y,
        hdrp: engine == Engine::UnityHdrp,
    };
    let json = serde_json::to_string_pretty(&told).unwrap_or_default();
    match engine {
        Engine::None => Vec::new(),
        Engine::Unreal => vec![
            (PathBuf::from("import_to_unreal.py"), UNREAL.to_owned()),
            (PathBuf::from(format!("{}.peltit.json", asset.name)), json),
        ],
        Engine::UnityUrp | Engine::UnityHdrp => vec![
            // Unity takes what lies in a folder of this name for its editor.
            (PathBuf::from("Editor/PeltItImporter.cs"), UNITY.to_owned()),
            (PathBuf::from(format!("{}.peltit.json", asset.name)), json),
        ],
        Engine::Godot => asset
            .materials
            .iter()
            .enumerate()
            .map(|(set, path)| {
                let mut file = path.clone().into_os_string();
                file.push(".tres");
                (PathBuf::from(file), godot(asset, set, path))
            })
            .collect(),
    }
}

/// `file` seen from the folder of `from`; both lie in one folder.
pub(crate) fn seen_from(from: &Path, file: &str) -> String {
    let own: Vec<String> = from
        .parent()
        .map(|p| p.iter().map(|x| x.to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    let other: Vec<&str> = file.split('/').collect();
    let folders = other.len().saturating_sub(1);
    let same = own
        .iter()
        .zip(&other[..folders])
        .take_while(|(a, b)| a == *b)
        .count();
    let up = "../".repeat(own.len() - same);
    format!("{up}{}", other[same..].join("/"))
}

/// A material of Godot 4 as text.
fn godot(asset: &Asset<'_>, set: usize, path: &Path) -> String {
    let own: Vec<&Texture> = asset.textures.iter().filter(|t| t.set == set).collect();
    let mut files = String::new();
    let mut lines = String::new();
    let name = |texture: &Texture| {
        let id = own.iter().position(|t| t.file == texture.file).unwrap_or(0) + 1;
        format!("ExtResource(\"{id}\")")
    };
    for (i, texture) in own.iter().enumerate() {
        let file = seen_from(path, &texture.file).replace('"', "\\\"");
        files.push_str(&format!(
            "[ext_resource type=\"Texture2D\" path=\"{file}\" id=\"{}\"]\n",
            i + 1
        ));
    }
    let find = |channel| {
        own.iter()
            .find_map(|t| t.at(channel).filter(|h| !h.invert).map(|h| (*t, h.at)))
    };
    // Godot numbers the channels: red, green, blue, alpha.
    let number = |at: &str| match at {
        "g" => 1,
        "b" => 2,
        "a" => 3,
        _ => 0,
    };
    if let Some((t, _)) = find(Channel::BaseColor) {
        lines.push_str(&format!("albedo_texture = {}\n", name(t)));
    }
    if let Some((t, at)) = find(Channel::Metallic) {
        lines.push_str(&format!(
            "metallic = 1.0\nmetallic_texture = {}\nmetallic_texture_channel = {}\n",
            name(t),
            number(at)
        ));
    }
    if let Some((t, at)) = find(Channel::Roughness) {
        lines.push_str(&format!(
            "roughness_texture = {}\nroughness_texture_channel = {}\n",
            name(t),
            number(at)
        ));
    }
    if let Some((t, _)) = find(Channel::Emissive) {
        // Added to the colour, which is black unless said.
        lines.push_str(&format!(
            "emission_enabled = true\nemission_texture = {}\n",
            name(t)
        ));
    }
    if let Some((t, _)) = find(Channel::Normal) {
        lines.push_str(&format!(
            "normal_enabled = true\nnormal_texture = {}\n",
            name(t)
        ));
    }
    if let Some((t, at)) = find(Channel::Ao) {
        lines.push_str(&format!(
            "ao_enabled = true\nao_texture = {}\nao_texture_channel = {}\n",
            name(t),
            number(at)
        ));
    }
    format!(
        "[gd_resource type=\"StandardMaterial3D\" load_steps={} format=3]\n\n{files}\n[resource]\nresource_name = \"{}\"\n{lines}",
        own.len() + 1,
        asset.name
    )
}
