// SPDX-License-Identifier: Apache-2.0

//! Which files an export makes, before any is made.

use std::path::{Path, PathBuf};

use peltit_graph::Channel;
use peltit_mesh::Frame;
use peltit_mesh::write::{Extra, Look, plain};

use crate::{Engine, MeshFile, Preset, scripts};

/// The textures of one or more levels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Set {
    pub level: usize,
    /// The tiles of UDIM, from 0.
    pub tiles: Vec<u32>,
    /// The channels there is something for.
    pub channels: Vec<Channel>,
}

pub struct Request<'a> {
    pub preset: &'a Preset,
    /// The name of the asset, as it goes into files.
    pub name: &'a str,
    pub sets: &'a [Set],
    /// How many levels of detail there are; 0 leaves the mesh out.
    pub levels: usize,
    /// The names of the materials in the mesh.
    pub slots: &'a [String],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Texture {
        set: usize,
        tile: u32,
        /// Which of the preset's textures.
        output: usize,
    },
    Mesh {
        level: usize,
        extra: Extra,
    },
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    pub path: PathBuf,
    pub content: Content,
}

/// Latin letters for Russian ones: Unreal takes no others in a name.
fn latin(c: char) -> Option<&'static str> {
    let small = c.to_lowercase().next()?;
    let at = "абвгдеёжзийклмнопрстуфхцчшщъыьэюя"
        .chars()
        .position(|r| r == small)?;
    let all = [
        "a", "b", "v", "g", "d", "e", "e", "zh", "z", "i", "y", "k", "l", "m", "n", "o", "p", "r",
        "s", "t", "u", "f", "h", "ts", "ch", "sh", "sch", "", "y", "", "e", "yu", "ya",
    ];
    all.get(at).copied()
}

/// A name that any file system takes, and the engine too.
pub fn safe_name(name: &str, engine: Engine) -> String {
    let mut out = String::new();
    for c in name.trim().chars().take(80) {
        let other = engine != Engine::Unreal && (c.is_alphanumeric() || c == '-');
        if c.is_ascii_alphanumeric() || c == '_' || other {
            out.push(c);
        } else if let Some(text) = latin(c) {
            let mut letters = text.chars();
            if c.is_uppercase()
                && let Some(first) = letters.next()
            {
                out.push(first.to_ascii_uppercase());
            }
            out.extend(letters);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_matches('_');
    if out.is_empty() {
        "Asset".to_owned()
    } else {
        out.to_owned()
    }
}

fn filled(template: &str, name: &str, map: &str, lod: &str, tile: &str) -> String {
    // The name goes in last: it may look like a place to fill.
    let mut out = template.replace("{map}", map);
    for (place, text) in [("{lod}", lod), ("{tile}", tile)] {
        if out.contains(place) {
            out = out.replace(place, text);
        } else {
            // Else two files would have the same name.
            out.push_str(text);
        }
    }
    out.replace("{name}", name)
}

fn within(folder: &str, name: String) -> PathBuf {
    let parts = folder.split('/').filter(|p| !p.is_empty());
    parts.collect::<PathBuf>().join(name)
}

/// The textures a glTF material can take: it has fixed places for them.
fn look(mesh: &Path, textures: &[&scripts::Texture], flip_y: bool) -> Look {
    let find = |all: &[(Channel, &str)]| {
        let fits = |t: &&&scripts::Texture| all.iter().all(|(c, at)| t.holds_plain(*c, at));
        let found = textures.iter().find(fits);
        found.map(|t| scripts::seen_from(mesh, &t.file))
    };
    Look {
        base_color: find(&[(Channel::BaseColor, "rgb")]),
        metal_rough: find(&[(Channel::Roughness, "g"), (Channel::Metallic, "b")]),
        ao: find(&[(Channel::Ao, "r")]),
        normal: find(&[(Channel::Normal, "rgb")]).filter(|_| !flip_y),
        emissive: find(&[(Channel::Emissive, "rgb")]),
    }
}

/// The files, by their places inside of the folder.
pub fn plan(request: &Request<'_>) -> Vec<Planned> {
    let Request {
        preset,
        name,
        sets,
        levels,
        ..
    } = *request;
    let mut out = Vec::new();
    let mut textures = Vec::new();
    for (i, set) in sets.iter().enumerate() {
        let many = set.tiles.iter().any(|t| *t > 0);
        // The first level needs no word when it is the only one with maps.
        let own = if set.level == 0 {
            name.to_owned()
        } else {
            format!("{name}_LOD{}", set.level)
        };
        for (o, output) in preset.textures.iter().enumerate() {
            if !output.channels().any(|c| set.channels.contains(&c)) {
                continue;
            }
            for &tile in &set.tiles {
                let number = if many {
                    format!(".{}", 1001 + tile)
                } else {
                    String::new()
                };
                let file = filled(&preset.names.texture, &own, &output.end, "", &number);
                let file = format!("{file}.{}", preset.file.extension());
                let path = within(&preset.folders.textures, file);
                if tile == set.tiles.first().copied().unwrap_or(0) {
                    textures.push(scripts::Texture::new(i, &path, output, preset));
                }
                out.push(Planned {
                    path,
                    content: Content::Texture {
                        set: i,
                        tile,
                        output: o,
                    },
                });
            }
        }
    }
    let udim = sets.iter().any(|s| s.tiles.iter().any(|t| *t > 0));
    let mut meshes = Vec::new();
    for level in 0..levels {
        let lod = if levels > 1 {
            format!("_LOD{level}")
        } else {
            String::new()
        };
        let file = filled(&preset.names.mesh, name, "", &lod, "");
        let file = format!("{file}.{}", preset.mesh.extension());
        let path = within(&preset.folders.meshes, file);
        meshes.push(path.clone());
        // A level without maps of its own wears those of the one above.
        let set = sets.iter().rposition(|s| s.level <= level);
        let own: Vec<&scripts::Texture> = textures.iter().filter(|t| Some(t.set) == set).collect();
        let extra = match preset.mesh {
            MeshFile::Glb => Extra {
                look: (preset.linked && !udim && !own.is_empty())
                    .then(|| look(&path, &own, preset.flip_y)),
                ..Extra::default()
            },
            MeshFile::Obj => {
                let library = path.with_extension("mtl");
                let mut text = String::from("# PeltIt\n");
                let colour = own
                    .iter()
                    .find(|t| t.holds_plain(Channel::BaseColor, "rgb"));
                let colour = colour.filter(|_| !udim);
                for slot in request.slots {
                    text.push_str(&format!("newmtl {}\nKd 1 1 1\n", plain(slot)));
                    if let Some(t) = colour {
                        text.push_str(&format!("map_Kd {}\n", scripts::seen_from(&path, &t.file)));
                    }
                }
                let name = library.file_name().unwrap_or_default();
                let name = name.to_string_lossy().into_owned();
                let named = !request.slots.is_empty();
                if named {
                    out.push(Planned {
                        path: library,
                        content: Content::Text(text),
                    });
                }
                Extra {
                    frame: Some(Frame {
                        unit: 1.0 / preset.scale,
                        z_up: preset.z_up,
                    }),
                    library: named.then_some(name),
                    ..Extra::default()
                }
            }
        };
        out.push(Planned {
            path,
            content: Content::Mesh { level, extra },
        });
    }
    let materials: Vec<PathBuf> = sets
        .iter()
        .map(|set| {
            let own = match set.level {
                0 => name.to_owned(),
                l => format!("{name}_LOD{l}"),
            };
            let file = filled(&preset.names.material, &own, "", "", "");
            within(&preset.folders.materials, file)
        })
        .collect();
    // An OBJ cannot hold all names as they are.
    let slots: Vec<String> = match preset.mesh {
        MeshFile::Glb => request.slots.to_vec(),
        MeshFile::Obj => request.slots.iter().map(|s| plain(s)).collect(),
    };
    let asset = scripts::Asset {
        name,
        textures: &textures,
        meshes: &meshes,
        materials: &materials,
        slots: &slots,
        udim,
        flip_y: preset.flip_y,
    };
    let texts = scripts::texts(&asset, preset.engine);
    out.extend(texts.into_iter().map(|(path, text)| Planned {
        path,
        content: Content::Text(text),
    }));
    out
}
