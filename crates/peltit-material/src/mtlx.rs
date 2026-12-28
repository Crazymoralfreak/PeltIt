// SPDX-License-Identifier: Apache-2.0

//! MaterialX. Of its many nodes a published list is known here: `image`,
//! `tiledimage`, `normalmap`, `constant`, `multiply`, `add`, `subtract`,
//! `mix`, `invert` and `dot`. A channel that needs another one is left out,
//! and the user is told which node it was.

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path};

use peltit_graph::{Channel, ImageKind, Kind, Mode, Op};
use peltit_texture::to_srgb;
use roxmltree::{Document, Node, ParsingOptions};

use crate::{Bytes, Draft, Error, Loss, io};

const FILE_LIMIT: u64 = 32 << 20;
const DEPTH: usize = 64;

/// The kinds of surfaces with the names of their inputs. An empty name:
/// there is none.
const SURFACES: [(&str, [(&str, Channel); 6]); 4] = [
    (
        "open_pbr_surface",
        [
            ("base_color", Channel::BaseColor),
            ("base_metalness", Channel::Metallic),
            ("specular_roughness", Channel::Roughness),
            ("geometry_normal", Channel::Normal),
            ("", Channel::Ao),
            ("emission_color", Channel::Emissive),
        ],
    ),
    (
        "standard_surface",
        [
            ("base_color", Channel::BaseColor),
            ("metalness", Channel::Metallic),
            ("specular_roughness", Channel::Roughness),
            ("normal", Channel::Normal),
            ("", Channel::Ao),
            ("emission_color", Channel::Emissive),
        ],
    ),
    (
        "gltf_pbr",
        [
            ("base_color", Channel::BaseColor),
            ("metallic", Channel::Metallic),
            ("roughness", Channel::Roughness),
            ("normal", Channel::Normal),
            ("occlusion", Channel::Ao),
            ("emissive", Channel::Emissive),
        ],
    ),
    (
        "UsdPreviewSurface",
        [
            ("diffuseColor", Channel::BaseColor),
            ("metallic", Channel::Metallic),
            ("roughness", Channel::Roughness),
            ("normal", Channel::Normal),
            ("occlusion", Channel::Ao),
            ("emissiveColor", Channel::Emissive),
        ],
    ),
];

type Tag<'a> = Node<'a, 'a>;

fn input<'a>(node: Tag<'a>, name: &str) -> Option<Tag<'a>> {
    node.children()
        .find(|c| c.has_tag_name("input") && c.attribute("name") == Some(name))
}

fn numbers(text: &str) -> Vec<f32> {
    text.split(',')
        .filter_map(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .collect()
}

fn number(node: Tag<'_>, name: &str) -> Option<f32> {
    numbers(input(node, name)?.attribute("value")?)
        .first()
        .copied()
}

struct Reader<'a> {
    root: Tag<'a>,
    folder: &'a Path,
    draft: Draft,
    /// What was made of a node for a channel of that kind.
    made: HashMap<(roxmltree::NodeId, bool), u32>,
}

/// Why a channel is left out: a node or an image.
type Lost = Loss;

impl<'a> Reader<'a> {
    fn add(&mut self, op: Op, inputs: &[Option<u32>]) -> u32 {
        // In columns, as they are found; the canvas can lay them out anew.
        let i = self.draft.material.graph.nodes.len() as f32;
        let at = [(i / 6.0).floor() * 240.0, (i % 6.0) * 130.0];
        self.draft.material.graph.add(op, inputs, at)
    }

    /// The node that an input is joined to.
    fn source(&self, input: Tag<'a>) -> Option<Tag<'a>> {
        let named = |scope: Tag<'a>, name: &str| {
            scope.children().find(|c| c.attribute("name") == Some(name))
        };
        if let Some(name) = input.attribute("nodename") {
            // In the same graph, or at the top.
            let scope = input.parent()?.parent()?;
            return named(scope, name).or_else(|| named(self.root, name));
        }
        let graph = named(self.root, input.attribute("nodegraph")?)?;
        let output = match input.attribute("output") {
            Some(name) => named(graph, name)?,
            None => graph.children().find(|c| c.has_tag_name("output"))?,
        };
        named(graph, output.attribute("nodename")?)
    }

    /// The value or the node of an input; `color`: numbers are colours in
    /// linear light.
    fn joint(&mut self, input: Tag<'a>, color: bool, depth: usize) -> Result<u32, Lost> {
        if let Some(node) = self.source(input) {
            return self.node(node, color, depth + 1);
        }
        let name = || Loss::Node(input.attribute("name").unwrap_or("input").to_owned());
        let value = input.attribute("value").map(numbers).unwrap_or_default();
        match value.as_slice() {
            [r, g, b, ..] if color => {
                let color = [*r, *g, *b].map(|v| to_srgb(v.clamp(0.0, 1.0)));
                Ok(self.add(Op::Color { color }, &[]))
            }
            [v, ..] => {
                let v = v.clamp(0.0, 1.0);
                let value = if color { to_srgb(v) } else { v };
                Ok(self.add(Op::Value { value }, &[]))
            }
            [] => Err(name()),
        }
    }

    fn node(&mut self, node: Tag<'a>, color: bool, depth: usize) -> Result<u32, Lost> {
        let kind = node.tag_name().name().to_owned();
        if depth > DEPTH {
            return Err(Loss::Node(kind));
        }
        if let Some(id) = self.made.get(&(node.id(), color)) {
            return Ok(*id);
        }
        let needed = |name: &str| input(node, name).ok_or_else(|| Loss::Node(kind.clone()));
        let id = match kind.as_str() {
            "image" | "tiledimage" => self.image(node, color)?,
            // Only handed on.
            "dot" => self.joint(needed("in")?, color, depth)?,
            "constant" => self.joint(needed("value")?, color, depth)?,
            "normalmap" => {
                let from = needed("in")?;
                let source = self.source(from).ok_or_else(|| Loss::Node(kind.clone()))?;
                // The image has to be read as normals, not as a colour.
                if !matches!(source.tag_name().name(), "image" | "tiledimage") {
                    return Err(Loss::Node(kind));
                }
                self.picture(source, ImageKind::NormalGl)?
            }
            "invert" => {
                let from = self.joint(needed("in")?, color, depth)?;
                let levels = Op::Levels {
                    from: 0.0,
                    to: 1.0,
                    middle: 1.0,
                    invert: true,
                };
                self.add(levels, &[Some(from)])
            }
            "multiply" | "add" | "subtract" => {
                let mode = match kind.as_str() {
                    "multiply" => Mode::Multiply,
                    "add" => Mode::Add,
                    _ => Mode::Subtract,
                };
                let a = self.joint(needed("in1")?, color, depth)?;
                let b = self.joint(needed("in2")?, color, depth)?;
                self.add(Op::Blend { mode, amount: 1.0 }, &[Some(a), Some(b)])
            }
            "mix" => {
                let below = self.joint(needed("bg")?, color, depth)?;
                let above = self.joint(needed("fg")?, color, depth)?;
                let mask = self.joint(needed("mix")?, false, depth)?;
                let mode = Mode::Mix;
                let blend = Op::Blend { mode, amount: 1.0 };
                self.add(blend, &[Some(below), Some(above), Some(mask)])
            }
            _ => return Err(Loss::Node(kind)),
        };
        self.made.insert((node.id(), color), id);
        Ok(id)
    }

    fn image(&mut self, node: Tag<'a>, color: bool) -> Result<u32, Lost> {
        let kind = if color {
            ImageKind::Color
        } else {
            ImageKind::Grey
        };
        self.picture(node, kind)
    }

    fn picture(&mut self, node: Tag<'a>, kind: ImageKind) -> Result<u32, Lost> {
        let file = input(node, "file").and_then(|f| Some((f, f.attribute("value")?)));
        let (file, name) = file.ok_or_else(|| Loss::Node("image".to_owned()))?;
        // A prefix may stand at any element around the image.
        let prefix: Vec<&str> = file
            .ancestors()
            .filter_map(|a| a.attribute("fileprefix"))
            .collect();
        let whole = prefix.into_iter().rev().collect::<String>() + name;
        let whole = whole.replace('\\', "/");
        let path = Path::new(&whole);
        let inside = path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
            && !whole.contains(':');
        let found = self.folder.join(path);
        let extension = found
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_lowercase();
        let known = peltit_texture::EXTENSIONS.contains(&extension.as_str());
        if !inside || !known || !found.is_file() {
            return Err(Loss::Image(whole));
        }
        let stem = found.file_stem().unwrap_or_default().to_string_lossy();
        let path = self
            .draft
            .file(&stem, &extension, Bytes::File(found.clone()));
        let id = self.add(Op::Image { path, kind }, &[]);
        let times = input(node, "uvtiling").and_then(|t| t.attribute("value"));
        let times = times.map(numbers).unwrap_or_default();
        let whole = |v: Option<&f32>| v.map_or(1, |v| v.round().clamp(1.0, 512.0) as u32);
        let times = [whole(times.first()), whole(times.get(1).or(times.first()))];
        if times == [1, 1] {
            return Ok(id);
        }
        let tile = Op::Tile {
            times,
            offset: [0.0; 2],
        };
        Ok(self.add(tile, &[Some(id)]))
    }

    fn surface(&mut self, node: Tag<'a>, inputs: &[(&str, Channel)]) {
        // These shine only as much as another number says.
        let strength = ["emission", "emission_luminance"]
            .into_iter()
            .find_map(|n| number(node, n));
        let dark = match node.tag_name().name() {
            "open_pbr_surface" | "standard_surface" => strength.unwrap_or(0.0) <= 0.0,
            _ => false,
        };
        for (name, channel) in inputs {
            let Some(from) = input(node, name) else {
                continue;
            };
            if *channel == Channel::Emissive && dark {
                continue;
            }
            let made = self.joint(from, channel.kind() == Kind::Color, 0);
            let made = made.and_then(|id| {
                let end = self.add(Op::Output { channel: *channel }, &[]);
                let joined = self.draft.material.graph.join(Some(id), end, 0);
                joined.map_err(|_| {
                    self.draft.material.graph.remove(end);
                    Loss::Node((*name).to_owned())
                })
            });
            if let Err(loss) = made
                && !self.draft.lost.contains(&loss)
            {
                self.draft.lost.push(loss);
            }
        }
    }
}

pub fn read(path: &Path) -> Result<Vec<Draft>, Error> {
    if fs::metadata(path).map_err(io(path))?.len() > FILE_LIMIT {
        return Err(Error::TooLarge);
    }
    let text = fs::read_to_string(path).map_err(io(path))?;
    let options = ParsingOptions {
        nodes_limit: 200_000,
        ..ParsingOptions::default()
    };
    let document = Document::parse_with_options(&text, options);
    let document = document.map_err(|e| Error::Damaged(e.to_string()))?;
    let root = document.root_element();
    let folder = path.parent().unwrap_or(Path::new(""));
    let mut out = Vec::new();
    for node in root.children().filter(Node::is_element) {
        let tag = node.tag_name().name();
        let Some((_, inputs)) = SURFACES.iter().find(|s| s.0 == tag) else {
            continue;
        };
        // The material that wears the surface has the name people know.
        let own = node.attribute("name").unwrap_or("Material");
        let wearer = root.children().find(|m| {
            m.has_tag_name("surfacematerial")
                && m.children().any(|i| i.attribute("nodename") == Some(own))
        });
        let name = wearer.and_then(|m| m.attribute("name")).unwrap_or(own);
        let mut reader = Reader {
            root,
            folder,
            draft: Draft::new(name),
            made: HashMap::new(),
        };
        reader.surface(node, inputs);
        out.push(reader.draft);
    }
    Ok(out)
}
