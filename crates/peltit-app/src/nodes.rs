// SPDX-License-Identifier: Apache-2.0

//! The nodes of a pipeline: their names, what they say about themselves in
//! a line, and what can be set.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Ui, vec2};
use peltit_engines::Preset;
use peltit_i18n::Localizer;
use peltit_mesh::Repair;
use peltit_project::{
    BRANCHES, Export, Kind, Levels, Measure, Node, Op, Project, Slot, When, Wire,
};
use peltit_ui_kit::controls::{self, Button};
use peltit_ui_kit::{Icon, Palette};

use crate::asset::{Ask, Asset, file_name, slot_key};
use crate::bake_card::{clean, map_name, maps, quality, rays};
use crate::canvas::{Mark, pick, whole};
use crate::material_card::slider;
use crate::parameters::{choice, grouped, row};
use crate::uv_card::{self, chooser, number};

pub const WIDTH: f32 = 190.0;
pub const HEAD: f32 = 34.0;
pub const ROW: f32 = 24.0;
const FOOT: f32 = 24.0;

/// Parts that are put on the canvas together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Set {
    /// A bake that is made again until it has no holes.
    Again,
    /// Models without a UV get one.
    Uv,
}

/// What can be taken from the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Node(Box<Op>),
    Set(Set),
    Frame,
}

impl Part {
    pub fn name(&self, tr: &Localizer) -> String {
        match self {
            Part::Node(op) => match **op {
                Op::Model { .. } => tr.tr("step-model"),
                _ => name(op, tr),
            },
            Part::Set(Set::Again) => tr.tr("step-set-again"),
            Part::Set(Set::Uv) => tr.tr("step-set-uv"),
            Part::Frame => tr.tr("step-frame"),
        }
    }

    pub fn icon(&self) -> Icon {
        match self {
            Part::Node(op) => icon(op),
            Part::Set(_) => Icon::LAYERS,
            Part::Frame => Icon::PANEL,
        }
    }

    /// The nodes with their joints; nothing for a frame.
    pub fn nodes(&self) -> Project {
        let mut p = Project::default();
        match self {
            Part::Node(op) => {
                p.add(Op::clone(op), [0.0; 2]);
            }
            Part::Set(set) => {
                let _ = set_of(*set, &mut p);
            }
            Part::Frame => {}
        }
        p
    }
}

fn set_of(set: Set, p: &mut Project) -> Option<()> {
    let mut last = None;
    let step = WIDTH + 70.0;
    match set {
        Set::Again => {
            let bake = Op::Bake {
                how: Box::default(),
            };
            for (i, op) in [bake, retry(), Op::Maps { folder: None }]
                .into_iter()
                .enumerate()
            {
                let id = p.add(op, [i as f32 * step, 0.0])?;
                if let Some(last) = last.replace(id) {
                    p.join(Wire::from(last), id);
                }
            }
        }
        Set::Uv => {
            let ask = p.add(check(Measure::NoUv), [0.0, 0.0])?;
            let how = peltit_uv::Settings::default();
            let unwrap = p.add(Op::Unwrap { how }, [step, -70.0])?;
            let join = p.add(Op::Join, [step * 2.0, 0.0])?;
            p.join(ask.into(), unwrap);
            p.join(unwrap.into(), join);
            let no = Wire {
                node: ask,
                no: true,
            };
            p.join(no, join);
        }
    }
    Some(())
}

fn check(what: Measure) -> Op {
    let limit = usual(what);
    let when = When {
        what,
        below: false,
        limit,
    };
    Op::Check { when }
}

pub fn retry() -> Op {
    Op::Retry {
        when: When {
            what: Measure::Missed,
            below: false,
            limit: usual(Measure::Missed),
        },
        times: 3,
        wider: 2.0,
    }
}

fn usual(what: Measure) -> f64 {
    match what {
        Measure::Missed => 2.0,
        Measure::Triangles => 10_000.0,
        Measure::Faults | Measure::NoUv => 0.0,
    }
}

#[derive(Clone, Copy)]
pub enum Group {
    Geometry,
    Uv,
    Maps,
    Control,
    Out,
    Sets,
}

impl Group {
    pub fn label_key(self) -> &'static str {
        match self {
            Group::Geometry => "steps-geometry",
            Group::Uv => "steps-uv",
            Group::Maps => "steps-maps",
            Group::Control => "steps-control",
            Group::Out => "steps-out",
            Group::Sets => "steps-sets",
        }
    }
}

/// Everything that can be added, by group.
pub fn parts() -> Vec<(Group, Vec<Part>)> {
    let node = |op| Part::Node(Box::new(op));
    let model = Op::Model {
        slot: Slot::Low,
        path: Default::default(),
        more: Vec::new(),
        frame: None,
    };
    let files = Op::Files {
        folder: Default::default(),
        deep: false,
    };
    vec![
        (
            Group::Geometry,
            vec![
                node(model),
                node(Op::Repair {
                    what: Repair::default(),
                }),
                node(Op::Reduce { triangles: 5000 }),
                node(Op::Levels {
                    what: Levels::default(),
                }),
            ],
        ),
        (
            Group::Uv,
            vec![node(Op::Unwrap {
                how: peltit_uv::Settings::default(),
            })],
        ),
        (
            Group::Maps,
            vec![
                node(Op::Bake {
                    how: Box::default(),
                }),
                node(Op::Enlarge {
                    times: 2,
                    fine: false,
                }),
                node(Op::Material {
                    layers: Vec::new(),
                    textures: Default::default(),
                }),
            ],
        ),
        (
            Group::Control,
            vec![
                node(files),
                node(check(Measure::Missed)),
                node(retry()),
                node(Op::Join),
            ],
        ),
        (
            Group::Out,
            vec![
                node(Op::Export {
                    how: Box::default(),
                }),
                node(Op::Maps { folder: None }),
            ],
        ),
        (
            Group::Sets,
            vec![Part::Set(Set::Again), Part::Set(Set::Uv), Part::Frame],
        ),
    ]
}

pub fn name(op: &Op, tr: &Localizer) -> String {
    tr.tr(name_key(op))
}

fn name_key(op: &Op) -> &'static str {
    match op {
        Op::Model { slot, .. } => slot_key(*slot),
        Op::Files { .. } => "step-files",
        Op::Repair { .. } => "step-repair",
        Op::Reduce { .. } => "step-reduce",
        Op::Unwrap { .. } => "step-unwrap",
        Op::Levels { .. } => "step-levels",
        Op::Bake { .. } => "step-bake",
        Op::Enlarge { .. } => "step-enlarge",
        Op::Material { .. } => "step-material",
        Op::Export { .. } => "step-export",
        Op::Maps { .. } => "step-write",
        Op::Check { .. } => "step-check",
        Op::Retry { .. } => "step-retry",
        Op::Join => "step-join",
    }
}

/// What a node is for, in a sentence.
fn about_key(op: &Op) -> &'static str {
    match op {
        Op::Model { .. } => "step-model-hint",
        Op::Files { .. } => "step-files-hint",
        Op::Repair { .. } => "step-repair-hint",
        Op::Reduce { .. } => "step-reduce-hint",
        Op::Unwrap { .. } => "step-unwrap-hint",
        Op::Levels { .. } => "step-levels-hint",
        Op::Bake { .. } => "step-bake-hint",
        Op::Enlarge { .. } => "step-enlarge-hint",
        Op::Material { .. } => "step-material-hint",
        Op::Export { .. } => "step-export-hint",
        Op::Maps { .. } => "step-write-hint",
        Op::Check { .. } => "step-check-hint",
        Op::Retry { .. } => "step-retry-hint",
        Op::Join => "step-join-hint",
    }
}

pub fn icon(op: &Op) -> Icon {
    match op {
        Op::Model { .. } => Icon::IMPORT,
        Op::Files { .. } => Icon::FOLDER,
        Op::Repair { .. } => Icon::WELD,
        Op::Reduce { .. } | Op::Levels { .. } => Icon::LOD,
        Op::Unwrap { .. } => Icon::ISLAND,
        Op::Bake { .. } => Icon::BAKE,
        Op::Enlarge { .. } => Icon::MODEL,
        Op::Material { .. } => Icon::SPHERE,
        Op::Export { .. } => Icon::EXPORT,
        Op::Maps { .. } => Icon::IMAGE,
        Op::Check { .. } => Icon::BRANCH,
        Op::Retry { .. } => Icon::LOOP,
        Op::Join => Icon::LAYERS,
    }
}

fn measure_name(what: Measure, tr: &Localizer) -> String {
    tr.tr(measure_key(what))
}

fn measure_key(what: Measure) -> &'static str {
    match what {
        Measure::Missed => "measure-missed",
        Measure::Triangles => "measure-triangles",
        Measure::Faults => "measure-faults",
        Measure::NoUv => "measure-no-uv",
    }
}

/// The settings that matter most, for the foot of the card.
pub fn summary(op: &Op, tr: &Localizer) -> String {
    let or = |path: &std::path::Path, none: String| {
        if path.as_os_str().is_empty() {
            none
        } else {
            file_name(path)
        }
    };
    match op {
        Op::Model { path, .. } => or(path, tr.tr("step-model-open")),
        Op::Files { folder, .. } => or(folder, tr.tr("step-no-folder")),
        Op::Repair { .. } | Op::Join => String::new(),
        Op::Reduce { triangles } => {
            let count = grouped(*triangles as usize);
            tr.tr_args("model-triangles", &[("count", &count)])
        }
        Op::Unwrap { how } if how.tiles > 1 => format!("{} · UDIM {}", how.size, how.tiles),
        Op::Unwrap { how } => how.size.to_string(),
        Op::Levels { what } => {
            let count = what.shares.len().to_string();
            tr.tr_args("run-levels", &[("count", &count)])
        }
        Op::Bake { how } => {
            let maps = how.maps.iter().map(|m| map_name(*m, tr));
            let short = |n: String| n.split(':').next().unwrap_or_default().to_owned();
            let maps: Vec<String> = maps.map(short).collect();
            format!("{} · {}", how.size, maps.join(", "))
        }
        Op::Enlarge { times, fine } => {
            let key = if *fine {
                "enlarge-fine"
            } else {
                "enlarge-fast"
            };
            format!("{times}× · {}", tr.tr(key))
        }
        Op::Material { layers, .. } => {
            let names: Vec<&str> = layers.iter().map(|l| l.name.as_str()).collect();
            if names.is_empty() {
                tr.tr("step-no-material")
            } else {
                names.join(", ")
            }
        }
        Op::Export { how } => how.preset.name.clone(),
        Op::Maps { folder } => match folder {
            Some(folder) => file_name(folder),
            None => tr.tr("step-no-folder"),
        },
        Op::Check { when } => question(when, tr),
        Op::Retry { when, times, .. } => {
            let times = tr.tr_args("step-retry-times", &[("count", &times.to_string())]);
            format!("{}, {times}", question(when, tr))
        }
    }
}

fn question(when: &When, tr: &Localizer) -> String {
    if when.what == Measure::NoUv && !when.below && when.limit == 0.0 {
        return tr.tr("measure-no-uv");
    }
    let sign = if when.below { "<" } else { ">" };
    let limit = when.limit;
    format!("{} {sign} {limit}", measure_name(when.what, tr))
}

/// An end of a node where joints begin or stop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Socket {
    pub wire: Option<Wire>,
    pub label_key: &'static str,
}

/// The inputs by their rows, each with what is joined there.
pub fn inputs(graph: &Project, node: &Node) -> Vec<Socket> {
    match node.op {
        Op::Bake { .. } => Slot::ALL
            .map(|slot| Socket {
                wire: graph.model_of(node, slot),
                label_key: slot_key(slot),
            })
            .to_vec(),
        Op::Join => {
            let mut all: Vec<Socket> = node
                .inputs
                .iter()
                .map(|w| Socket {
                    wire: Some(*w),
                    label_key: "socket-branch",
                })
                .collect();
            if all.len() < BRANCHES {
                all.push(Socket {
                    wire: None,
                    label_key: "socket-branch",
                });
            }
            all
        }
        _ if node.op.inputs() == 0 => Vec::new(),
        _ => vec![Socket {
            wire: node.inputs.first().copied(),
            label_key: "socket-input",
        }],
    }
}

/// The outputs by their rows.
pub fn outputs(node: &Node) -> Vec<(Wire, &'static str)> {
    match node.op {
        Op::Check { .. } => vec![
            (node.id.into(), "bake-yes"),
            (
                Wire {
                    node: node.id,
                    no: true,
                },
                "bake-no",
            ),
        ],
        _ if !node.op.gives() => Vec::new(),
        Op::Bake { .. } | Op::Retry { .. } | Op::Enlarge { .. } => {
            vec![(node.id.into(), kind_key(Kind::Maps))]
        }
        Op::Material { .. } => vec![(node.id.into(), kind_key(Kind::Asset))],
        Op::Join => {
            let further = Socket {
                wire: None,
                label_key: "socket-further",
            };
            vec![(node.id.into(), further.label_key)]
        }
        _ => vec![(node.id.into(), kind_key(Kind::Mesh))],
    }
}

/// How large the card of a node is.
pub fn size(graph: &Project, node: &Node) -> egui::Vec2 {
    let inputs = match node.op {
        Op::Bake { .. } => Slot::ALL.len(),
        Op::Join => (node.inputs.len() + 1).min(BRANCHES),
        _ => inputs(graph, node).len(),
    };
    let rows = inputs.max(outputs(node).len());
    vec2(WIDTH, HEAD + rows as f32 * ROW + FOOT + 8.0)
}

pub fn kind_look(kind: Kind, p: &Palette) -> (Mark, Color32) {
    match kind {
        Kind::Mesh => (Mark::Round, p.accent),
        Kind::Maps => (Mark::Diamond, p.warning),
        Kind::Asset => (Mark::Square, p.success),
    }
}

pub const KINDS: [Kind; 3] = [Kind::Mesh, Kind::Maps, Kind::Asset];

pub fn kind_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Mesh => "kind-mesh",
        Kind::Maps => "kind-maps",
        Kind::Asset => "kind-asset",
    }
}

fn folder_row(ui: &mut Ui, text: String, tip: String) -> bool {
    let button = Button::new(text).icon(Icon::FOLDER);
    let button = ui.add(button);
    if tip.is_empty() {
        button.clicked()
    } else {
        button.on_hover_text(tip).clicked()
    }
}

/// What a node can be set to.
pub fn settings(ui: &mut Ui, asset: &mut Asset, id: u32, op: &mut Op, tr: &Localizer) {
    controls::hint(ui, &tr.tr(about_key(op)));
    let folder_text = |folder: &std::path::Path| {
        if folder.as_os_str().is_empty() {
            (tr.tr("export-folder"), String::new())
        } else {
            (file_name(folder), folder.display().to_string())
        }
    };
    match op {
        Op::Model {
            slot, path, more, ..
        } => {
            pick(ui, &tr.tr("step-slot"), slot, &Slot::ALL, |s| {
                tr.tr(slot_key(s))
            });
            let (text, tip) = if path.as_os_str().is_empty() {
                (tr.tr("step-choose-file"), String::new())
            } else {
                (file_name(path), path.display().to_string())
            };
            if folder_row(ui, text, tip) {
                asset.ask = Some(Ask::StepModel(id));
            }
            if path.as_os_str().is_empty() {
                controls::hint(ui, &tr.tr("step-model-open-hint"));
            } else {
                let clear = Button::new(tr.tr("step-model-clear")).icon(Icon::CLOSE);
                if ui.add(clear).clicked() {
                    path.as_mut_os_string().clear();
                    more.clear();
                }
            }
        }
        Op::Files { folder, deep } => {
            let (text, tip) = folder_text(folder);
            if folder_row(ui, text, tip) {
                asset.ask = Some(Ask::StepFolder(id));
            }
            controls::toggle(ui, deep, &tr.tr("step-files-deep"));
        }
        Op::Repair { what } => {
            controls::toggle(ui, &mut what.join, &tr.tr("step-repair-join"));
            controls::toggle(ui, &mut what.clean, &tr.tr("step-repair-clean"));
            controls::toggle(ui, &mut what.turn, &tr.tr("step-repair-turn"));
            controls::toggle(ui, &mut what.normals, &tr.tr("step-repair-normals"));
        }
        Op::Reduce { triangles } => {
            row(ui, |ui| {
                let name = tr.tr("step-reduce-count");
                if let Some(n) = number(ui, &name, f64::from(*triangles), 4.0..=1e8, 0) {
                    *triangles = n.round() as u32;
                }
            });
        }
        Op::Unwrap { how } => {
            uv_card::cuts(ui, true, tr, how);
            uv_card::map(ui, None, tr, how);
        }
        Op::Levels { what } => levels(ui, what, tr),
        Op::Bake { how } => {
            maps(ui, asset, tr, how);
            quality(ui, tr, how);
            controls::fold(ui, &tr.tr("bake-rays-title"), |ui| rays(ui, asset, tr, how));
            clean(ui, asset, tr, how);
        }
        Op::Enlarge { times, fine } => {
            row(ui, |ui| {
                controls::hint(ui, &tr.tr("enlarge-times"));
                for n in [2, 4] {
                    if choice(ui, &format!("{n}×"), *times == n) {
                        *times = n;
                    }
                }
            });
            row(ui, |ui| {
                controls::hint(ui, &tr.tr("enlarge-quality"));
                for (name, on) in [
                    (tr.tr("enlarge-fast"), false),
                    (tr.tr("enlarge-fine"), true),
                ] {
                    if choice(ui, &name, *fine == on) {
                        *fine = on;
                    }
                }
            });
            let open = Button::new(tr.tr("ai-open")).icon(Icon::MODEL);
            asset.to_ai |= ui.add(open).clicked();
        }
        Op::Material { layers, textures } => {
            let mut gone = None;
            for (i, layer) in layers.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let text = tr.tr_args("model-remove", &[("slot", &layer.name)]);
                        if controls::icon_button(ui, Icon::TRASH, &text, false).clicked() {
                            gone = Some(i);
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(&layer.name).truncate());
                        });
                    });
                });
            }
            if let Some(i) = gone {
                layers.remove(i);
            }
            let worn = asset.history.now().materials();
            let take = Button::new(tr.tr("step-material-take")).icon(Icon::SPHERE);
            let ready = !worn.is_empty() && worn != layers.as_slice();
            let take = ui.add_enabled(ready, take);
            if take
                .on_disabled_hover_text(tr.tr("step-material-none"))
                .clicked()
            {
                *layers = worn.to_vec();
            }
            row(ui, |ui| {
                let sizes = [512, 1024, 2048, 4096, 8192];
                let now = textures.size.unwrap_or(2048);
                if let Some(size) = chooser(ui, &tr.tr("textures-size"), now, &sizes) {
                    textures.size = Some(size);
                }
            });
            controls::toggle(ui, &mut textures.flip_y, &tr.tr("textures-directx"));
        }
        Op::Export { how } => export(ui, asset, id, how, tr),
        Op::Maps { folder } => {
            let (text, tip) = folder_text(folder.as_deref().unwrap_or("".as_ref()));
            if folder_row(ui, text, tip) {
                asset.ask = Some(Ask::StepFolder(id));
            }
        }
        Op::Check { when } => {
            let old = when.what;
            pick(
                ui,
                &tr.tr("step-check-what"),
                &mut when.what,
                &Measure::ALL,
                |m| measure_name(m, tr),
            );
            if when.what != old {
                when.limit = usual(when.what);
            }
            limit(ui, when, tr);
        }
        Op::Retry { when, times, wider } => {
            limit(ui, when, tr);
            whole(ui, &tr.tr("step-retry-most"), times, 10);
            slider(ui, &tr.tr("step-retry-wider"), wider, 1.1..=10.0);
        }
        Op::Join => {}
    }
}

fn limit(ui: &mut Ui, when: &mut When, tr: &Localizer) {
    row(ui, |ui| {
        for (text, below) in [
            (tr.tr("step-check-more"), false),
            (tr.tr("step-check-less"), true),
        ] {
            if crate::parameters::choice(ui, &text, when.below == below) {
                when.below = below;
            }
        }
        let decimals = if when.what == Measure::Missed { 2 } else { 0 };
        let most = if when.what == Measure::Missed {
            100.0
        } else {
            1e9
        };
        let name = tr.tr("step-check-limit");
        if let Some(n) = number(ui, &name, when.limit, 0.0..=most, decimals) {
            when.limit = n;
        }
    });
}

fn levels(ui: &mut Ui, what: &mut Levels, tr: &Localizer) {
    let count = what.shares.len();
    let mut gone = false;
    for (i, share) in what.shares.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let name = format!("LOD{}, %", i + 1);
            let now = f64::from(*share) * 100.0;
            if let Some(v) = number(ui, &name, now, 0.1..=100.0, 1) {
                *share = (v / 100.0) as f32;
            }
            if i > 0 && i + 1 == count {
                let text = tr.tr_args("model-remove", &[("slot", &format!("LOD{}", i + 1))]);
                gone = controls::icon_button(ui, Icon::TRASH, &text, false).clicked();
            }
        });
    }
    if gone {
        what.shares.pop();
    }
    if count < Levels::MOST {
        let add = Button::new(tr.tr("levels-add")).icon(Icon::PLUS);
        if ui.add(add).clicked() {
            let last = what.shares.last().copied().unwrap_or(1.0);
            what.shares.push((last / 2.0).max(0.001));
        }
    }
    controls::toggle(ui, &mut what.bake, &tr.tr("levels-bake"));
}

fn export(ui: &mut Ui, asset: &mut Asset, id: u32, how: &mut Export, tr: &Localizer) {
    row(ui, |ui| {
        controls::hint(ui, &tr.tr("export-preset"));
        let button = ui.add(Button::new(&how.preset.name).icon(Icon::DOWN));
        egui::Popup::menu(&button).show(|ui| {
            ui.set_width(240.0);
            let known = Preset::known();
            let own = asset.export.own.iter().filter_map(|o| o.1.as_ref().ok());
            for preset in known.iter().chain(own) {
                let on = preset.name == how.preset.name;
                if controls::menu_item(ui, &preset.name, on).clicked() {
                    how.preset = preset.clone();
                }
            }
        });
    });
    let (text, tip) = match &how.folder {
        Some(folder) => (file_name(folder), folder.display().to_string()),
        None => (tr.tr("export-folder"), String::new()),
    };
    if folder_row(ui, text, tip) {
        asset.ask = Some(Ask::StepFolder(id));
    }
    let label = controls::hint(ui, &tr.tr("export-name")).id;
    let mut name = how.name.clone().unwrap_or_default();
    let edit = egui::TextEdit::singleline(&mut name)
        .hint_text(tr.tr("step-export-name"))
        .desired_width(f32::INFINITY);
    if ui.add(edit).labelled_by(label).changed() {
        let short: String = name.chars().take(200).collect();
        how.name = (!short.trim().is_empty()).then_some(short);
    }
}

/// Between two columns of nodes.
const GAP: f32 = 60.0;
/// How far the ways of a check go apart.
const FORK: f32 = 85.0;

/// The column of each node: right behind those it takes from, and the models
/// right before those that take them.
fn columns(graph: &Project) -> BTreeMap<u32, usize> {
    let mut out: BTreeMap<u32, usize> = BTreeMap::new();
    for node in graph.nodes() {
        let before = node.inputs.iter().filter_map(|w| out.get(&w.node));
        let column = before.max().map_or(0, |c| c + 1);
        out.insert(node.id, column);
    }
    for node in graph.nodes().iter().filter(|n| n.inputs.is_empty()) {
        let takes = |n: &&Node| n.inputs.iter().any(|w| w.node == node.id);
        let behind = graph.nodes().iter().filter(takes);
        if let Some(first) = behind.filter_map(|n| out.get(&n.id)).min() {
            let before = first.saturating_sub(1);
            out.insert(node.id, before);
        }
    }
    out
}

/// A place for each node that has none: behind those it takes from, clear of
/// the others.
pub fn place(graph: &mut Project) {
    if graph.nodes().iter().all(|n| n.at.is_some()) {
        return;
    }
    let area = |graph: &Project, node: &Node, at: [f32; 2]| {
        egui::Rect::from_min_size(at.into(), size(graph, node))
    };
    let there = graph.nodes().iter();
    let mut taken: Vec<egui::Rect> = there.filter_map(|n| Some(area(graph, n, n.at?))).collect();
    let columns = columns(graph);
    // The long chain first: what only joins it later goes below.
    let mut open: Vec<Node> = graph.nodes().to_vec();
    open.retain(|n| n.at.is_none());
    open.sort_by_key(|n| (columns.get(&n.id).copied(), n.inputs.is_empty()));
    for node in open {
        let before = node.inputs.iter().filter_map(|w| graph.node(w.node)?.at);
        let before: Vec<[f32; 2]> = before.collect();
        let column = columns.get(&node.id).copied().unwrap_or(0);
        let behind = before.iter().map(|at| at[0] + WIDTH + GAP);
        let x = behind.fold(column as f32 * (WIDTH + GAP), f32::max);
        let mean = before.iter().map(|at| at[1]).sum::<f32>() / before.len().max(1) as f32;
        // The ways of a check part, so that one can pass by the other.
        let check = |w: &&Wire| {
            let from = graph.node(w.node);
            from.is_some_and(|n| matches!(n.op, Op::Check { .. }))
        };
        let fork = node.inputs.iter().find(check);
        let fork = fork.and_then(|w| Some((w.no, graph.node(w.node)?.at?[1])));
        let y = match fork {
            Some((_, y)) if node.op == Op::Join => y,
            Some((true, y)) => y + FORK,
            Some((false, y)) => y - FORK,
            None => mean,
        };
        let mut rect = area(graph, &node, [x, y]);
        while let Some(other) = taken.iter().find(|t| t.expand(14.0).intersects(rect)) {
            rect = area(graph, &node, [x, other.bottom() + 30.0]);
        }
        taken.push(rect);
        graph.move_to(node.id, rect.min.into());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn placed_nodes_do_not_cover_each_other() {
        for (key, recipe) in peltit_work::recipes::known() {
            let mut p = recipe.project;
            place(&mut p);
            let all: Vec<egui::Rect> = p
                .nodes()
                .iter()
                .map(|n| egui::Rect::from_min_size(n.at.unwrap().into(), size(&p, n)))
                .collect();
            for (i, a) in all.iter().enumerate() {
                assert!(all[i + 1..].iter().all(|b| !a.intersects(*b)), "{key}");
            }
            // Data goes to the right.
            for node in p.nodes() {
                for wire in &node.inputs {
                    let from = p.node(wire.node).unwrap().at.unwrap()[0];
                    assert!(from + WIDTH < node.at.unwrap()[0], "{key}");
                }
            }
        }
    }
}
