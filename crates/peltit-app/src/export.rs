// SPDX-License-Identifier: Apache-2.0

//! The way into an engine: which files go out, what is wrong with the asset
//! before that, and the writing itself, aside from the window.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use peltit_bake::{Key, Map};
use peltit_engines::{Content, Engine, MeshFile, Output, Planned, Preset, Request, Set};
use peltit_graph::{Baked, Channel, ImageKind, Maps};
use peltit_i18n::{Language, Localizer};
use peltit_material::{Role, guess};
use peltit_mesh::{Repair, Scene};
use peltit_project::{Export as How, Project, Slot, Worn};
use peltit_texture::{Holds, Image, normals};
use peltit_uv::{Cut, Layout, Settings as Uv};

use crate::PeltItApp;
use crate::asset::{Asset, News, file_name};
use crate::bake::{Finished, Overwrite, What, own_file};
use crate::dress::{Fault, Order, Workshop, bare, count, prepared, tiles};
use crate::journal::{Event, Level as Weight};

/// The side of the textures when nothing says it.
const USUAL: u32 = 2048;
/// How long the asset must rest before it is written anew by itself.
const REST: Duration = Duration::from_millis(700);

/// A file this run wrote: what was in it, and when.
#[derive(Clone, Debug, PartialEq)]
struct Mark {
    hash: u64,
    at: Option<SystemTime>,
}

type Marks = HashMap<PathBuf, Mark>;

/// All that the files are made of.
#[derive(Clone, PartialEq)]
struct State {
    low: u64,
    bake: Option<u64>,
    layers: Vec<Worn>,
    size: u32,
    how: How,
}

/// What came of an export.
pub struct Shipped {
    pub folder: PathBuf,
    pub files: Vec<PathBuf>,
    /// Those that had changed.
    pub written: usize,
    state: State,
    marks: Marks,
}

#[derive(Default)]
pub struct Export {
    pub open: bool,
    /// What the project says, and what is being typed over it.
    pub edit: Option<(How, How)>,
    /// Stops the writing.
    pub job: Option<Arc<AtomicBool>>,
    /// The files are kept up to date while the window is open.
    pub follow: bool,
    pub last: Option<Shipped>,
    marks: Marks,
    changed: Option<(State, Instant)>,
    /// The presets of the user, read when the dialog opens.
    pub own: Vec<(PathBuf, Result<Preset, String>)>,
    /// How the UV of the file lies, by the number of the Low-Poly.
    measured: Option<(u64, Option<Arc<Layout>>)>,
    seen: Option<Seen>,
}

/// One set of textures: a level, its mesh, and what there is for it.
struct Ready {
    set: Set,
    scene: Arc<Scene>,
    order: Option<Order>,
}

/// The findings and files, and what they were worked out from.
struct Seen {
    of: (Project, Option<u64>, bool, bool, Language),
    stamp: Option<u64>,
    findings: Arc<Vec<Finding>>,
    files: Arc<Vec<PathBuf>>,
}

struct Shipment {
    planned: Vec<Planned>,
    ready: Vec<Ready>,
    meshes: Vec<Arc<Scene>>,
    /// The name of a material for a mesh that has none.
    name: String,
    bake: Option<Arc<Finished>>,
    state: State,
    folder: PathBuf,
    /// Tells the meshes of one export from those of the next.
    shape: u64,
}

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
    /// Whether the file is still as it was written.
    fn holds(&self, file: &Path) -> bool {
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
fn bare_maps(done: &Finished, level: usize, tile: u32) -> Maps {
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
fn with_slots(scene: &Arc<Scene>, name: &str) -> Arc<Scene> {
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

struct Writer<'a> {
    order: &'a Shipment,
    marks: Marks,
    written: usize,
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
        let preset = &self.order.state.how.preset;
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
                let done = count(order, &ready.scene, bake, &mut shop, go_on, &mut take);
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
                    let dressed = |b: &Arc<Finished>| {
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
fn gap(size: u32) -> u32 {
    (size / 256).max(2)
}

/// How bad a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    Bad,
    Warning,
    Note,
    Good,
}

/// What a button beside a finding does.
#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    Unwrap,
    Pack,
    Padding(u32),
    AnyDensity,
    OneTile,
    Bake,
    Reach,
    Glb,
    Repair,
    /// The kinds of images in the materials that their names speak against.
    Kinds(Vec<(usize, u32, ImageKind)>),
}

pub struct Finding {
    pub grade: Grade,
    pub title: String,
    pub detail: String,
    pub fix: Option<Fix>,
}

/// The kind an image should have by its name, if it has a wrong one.
fn better_kind(path: &Path, kind: ImageKind) -> Option<ImageKind> {
    let stem = path.file_stem()?.to_string_lossy();
    let wanted = match guess(&stem).1 {
        Role::BaseColor | Role::Emissive => ImageKind::Color,
        Role::NormalDx => ImageKind::NormalDx,
        Role::NormalGl => ImageKind::NormalGl,
        Role::Normal => {
            let normal = matches!(kind, ImageKind::NormalGl | ImageKind::NormalDx);
            return (!normal).then_some(ImageKind::NormalGl);
        }
        Role::Metallic | Role::Roughness | Role::Gloss | Role::Ao | Role::Height => ImageKind::Grey,
        _ => return None,
    };
    // One channel of a packed image is data as well.
    let data = |k| {
        !matches!(
            k,
            ImageKind::Color | ImageKind::NormalGl | ImageKind::NormalDx
        )
    };
    (wanted != kind && !(data(wanted) && data(kind))).then_some(wanted)
}

impl Asset {
    /// How the asset goes out: as the project says, or the usual way.
    pub fn export_how(&self) -> How {
        self.history.now().export().cloned().unwrap_or_default()
    }

    /// The name of the files.
    pub fn export_name(&self, how: &How) -> String {
        let name = how.name.clone().unwrap_or_else(|| self.maps_name());
        peltit_engines::safe_name(&name, how.preset.engine)
    }

    pub fn texture_size(&self) -> u32 {
        let project = self.history.now();
        let own = (!project.materials().is_empty())
            .then(|| project.textures().size)
            .flatten();
        let baked = self.fitting().and_then(|b| b.baked(0));
        own.or(baked.map(|b| b.settings.size))
            .unwrap_or_else(|| self.final_size())
    }

    /// The side the textures get once all is baked for good.
    fn final_size(&self) -> u32 {
        let project = self.history.now();
        let own = (!project.materials().is_empty())
            .then(|| project.textures().size)
            .flatten();
        own.or(project.bake().map(|b| b.size)).unwrap_or(USUAL)
    }

    fn export_state(&self) -> Option<State> {
        let project = self.history.now();
        let ready = project.uv().is_none() || self.unwrapped().is_some();
        let low = self.low().filter(|_| ready)?;
        Some(State {
            low: low.number,
            bake: self.fitting().map(|b| b.stamp),
            layers: bare(project.materials()),
            size: self.texture_size(),
            how: self.export_how(),
        })
    }

    /// The files and all they need; None while there is no Low-Poly.
    fn shipment(&self) -> Option<Shipment> {
        let state = self.export_state()?;
        let low = self.low()?;
        let bake = self.fitting().cloned();
        let name = self.export_name(&state.how);
        let has_uv = low.scene.parts.iter().any(|p| !p.uvs.is_empty());
        let levels = bake.as_ref().map_or(1, |b| b.levels.len());
        let mut ready = Vec::new();
        let mut meshes = Vec::new();
        for level in 0..levels {
            let scene = match &bake {
                Some(b) => Arc::clone(&b.levels.get(level)?.model.scene),
                None => Arc::clone(&low.scene),
            };
            let own = bake.as_ref().is_none_or(|b| b.owner(level) == level);
            if own && has_uv {
                ready.extend(self.set_of(&state, level, &scene, bake.as_deref()));
            }
            meshes.push(scene);
        }
        let sets: Vec<Set> = ready.iter().map(|r| r.set.clone()).collect();
        let mut slots = low.scene.materials.clone();
        let whole = |p: &peltit_mesh::Part| p.materials.len() == p.triangles.len();
        if slots.is_empty() || !low.scene.parts.iter().all(whole) {
            slots.push(name.clone());
        }
        let planned = peltit_engines::plan(&Request {
            preset: &state.how.preset,
            name: &name,
            sets: &sets,
            levels: meshes.len(),
            slots: &slots,
        });
        Some(Shipment {
            planned,
            ready,
            meshes,
            shape: hash((state.low, state.bake)),
            name,
            folder: state.how.folder.clone().unwrap_or_default(),
            bake,
            state,
        })
    }

    fn set_of(
        &self,
        state: &State,
        level: usize,
        scene: &Arc<Scene>,
        bake: Option<&Finished>,
    ) -> Option<Ready> {
        let mut tiles = tiles(scene);
        let worn: Vec<&Worn> = state.layers.iter().filter(|l| !l.hidden).collect();
        let order = (!worn.is_empty()).then(|| Order {
            layers: state.layers.clone(),
            low: state.low,
            bake: state.bake.map(|b| (b, level)),
            size: state.size,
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

    /// The findings and the files of now. They are worked out once for each
    /// change, not in every frame.
    pub fn look_over(&mut self, tr: &Localizer) -> (Arc<Vec<Finding>>, Arc<Vec<PathBuf>>) {
        let of = (
            self.history.now().clone(),
            self.low().map(|l| l.number),
            self.bake_is_stale(),
            self.layout().is_some(),
            tr.language(),
        );
        // A new bake of the same settings is another one.
        let stamp = self.bake.done.as_ref().map(|b| b.stamp);
        if let Some(seen) = self.export.seen.as_ref()
            && seen.of == of
            && seen.stamp == stamp
        {
            return (Arc::clone(&seen.findings), Arc::clone(&seen.files));
        }
        let findings = Arc::new(self.findings(&self.export_how(), tr));
        let planned = self.shipment().map(|s| s.planned).unwrap_or_default();
        let files: Arc<Vec<PathBuf>> = Arc::new(planned.into_iter().map(|p| p.path).collect());
        self.export.seen = Some(Seen {
            of,
            stamp,
            findings: Arc::clone(&findings),
            files: Arc::clone(&files),
        });
        (findings, files)
    }

    /// The layout that the textures use.
    fn layout(&self) -> Option<&Layout> {
        if self.history.now().uv().is_some() {
            return self.unwrapped().map(|d| &d.layout);
        }
        let low = self.low()?.number;
        let (number, layout) = self.export.measured.as_ref()?;
        layout.as_deref().filter(|_| *number == low)
    }

    /// Looks at the UV of the file aside: nothing else has done so.
    fn measure(&mut self, ctx: &egui::Context) {
        if self.history.now().uv().is_some() || !self.has_file_uv() {
            return;
        }
        let Some(low) = self.low() else { return };
        let number = low.number;
        if self.export.measured.as_ref().is_some_and(|m| m.0 == number) {
            return;
        }
        let how = Uv {
            cut: Cut::Keep { pack: false },
            size: self.texture_size(),
            tiles: peltit_uv::MAX_TILES,
            ..Uv::default()
        };
        let scene = Arc::clone(&low.scene);
        self.export.measured = Some((number, None));
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let work = || peltit_uv::unwrap(&scene, &how, None, &|_| true);
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            if let Ok(Ok(layout)) = done {
                let _ = send.send(News::Measured(number, Box::new(layout)));
                wake.request_repaint();
            }
        });
    }

    pub(crate) fn measured(&mut self, number: u64, layout: Layout) {
        if let Some(m) = self.export.measured.as_mut().filter(|m| m.0 == number) {
            m.1 = Some(Arc::new(layout));
        }
    }

    /// Looks at all that may go wrong inside of the engine; the worst first.
    pub fn findings(&self, how: &How, tr: &Localizer) -> Vec<Finding> {
        let mut out = Vec::new();
        let mut say = |grade, title: String, detail: String, fix| {
            out.push(Finding {
                grade,
                title,
                detail,
                fix,
            });
        };
        let Some(low) = self.low() else {
            let title = tr.tr("export-no-low");
            say(Grade::Bad, title, tr.tr("export-no-low-hint"), None);
            return out;
        };
        let project = self.history.now();
        let engine = how.preset.engine;
        let uvs = low.scene.parts.iter().all(|p| !p.uvs.is_empty());
        if !uvs {
            say(
                Grade::Bad,
                tr.tr("export-no-uv"),
                tr.tr("export-no-uv-hint"),
                Some(Fix::Unwrap),
            );
        }
        let serious = low.findings.iter().flatten().filter(|f| f.fault.serious());
        let serious: usize = serious.map(|f| f.triangles.len().max(1)).sum();
        if serious > 0 {
            let base = self.model(Slot::Low);
            let fix = base.filter(|m| m.repairable()).map(|_| Fix::Repair);
            say(
                Grade::Warning,
                tr.tr_args("export-faults", &[("count", &serious.to_string())]),
                tr.tr("export-faults-hint"),
                fix,
            );
        }
        self.check_uv(tr, &mut say);
        self.check_bake(tr, &mut say);

        let losses = peltit_mesh::write::losses(&low.scene, how.preset.mesh.format());
        if !losses.is_empty() {
            say(
                Grade::Warning,
                tr.tr("export-losses"),
                tr.tr("export-losses-hint"),
                Some(Fix::Glb),
            );
        }
        if how.preset.mesh == MeshFile::Glb && engine.is_unity() {
            let title = tr.tr("export-unity-glb");
            say(Grade::Note, title, tr.tr("export-unity-glb-hint"), None);
        }
        let udim = tiles(&low.scene).last().is_some_and(|t| *t > 0);
        if udim && (engine.is_unity() || engine == Engine::Godot) {
            say(
                Grade::Warning,
                tr.tr("export-udim"),
                tr.tr("export-udim-hint"),
                project.uv().map(|_| Fix::OneTile),
            );
        }

        let mut kinds = Vec::new();
        let mut names = Vec::new();
        for (l, layer) in project.materials().iter().enumerate() {
            for node in &layer.graph.nodes {
                if let peltit_graph::Op::Image { path, kind } = &node.op
                    && let Some(better) = better_kind(path, *kind)
                {
                    kinds.push((l, node.id, better));
                    names.push(file_name(path));
                }
            }
        }
        if kinds.is_empty() {
            let hint = tr.tr("export-colours-hint");
            say(Grade::Good, tr.tr("export-colours"), hint, None);
        } else {
            say(
                Grade::Warning,
                tr.tr("export-kinds"),
                tr.tr_args("export-kinds-hint", &[("files", &names.join(", "))]),
                Some(Fix::Kinds(kinds)),
            );
        }

        if let Some(all) = self.shipment() {
            let textures = all.planned.iter().filter_map(|p| match p.content {
                Content::Texture { output, .. } => how.preset.textures.get(output),
                _ => None,
            });
            // One byte for a pixel in blocks, half of it for grey ones; the
            // small copies are a third more.
            let grey = |o: &Output| {
                matches!(
                    o.map,
                    Some(Channel::Ao | Channel::Roughness | Channel::Metallic | Channel::Height)
                )
            };
            let halves: Vec<u64> = textures.map(|o| if grey(o) { 1 } else { 2 }).collect();
            let side = u64::from(all.state.size);
            let bytes = halves.iter().sum::<u64>() * side * side * 2 / 3;
            let mb = bytes.div_ceil(1 << 20);
            let detail = tr.tr_args(
                "export-memory-hint",
                &[
                    ("count", &halves.len().to_string()),
                    ("size", &all.state.size.to_string()),
                ],
            );
            let grade = if mb > 512 {
                Grade::Warning
            } else {
                Grade::Good
            };
            if !halves.is_empty() {
                let title = tr.tr_args("export-memory", &[("size", &mb.to_string())]);
                say(grade, title, detail, None);
            }
        }
        out.sort_by_key(|f| f.grade);
        out
    }

    fn check_uv(&self, tr: &Localizer, say: &mut dyn FnMut(Grade, String, String, Option<Fix>)) {
        let Some(layout) = self.layout() else { return };
        let by_program = self.history.now().uv();
        let packs = by_program.is_some_and(|u| u.cut != Cut::Keep { pack: false });
        let over = layout.over.iter().filter(|o| **o).count();
        if over > 0 {
            say(
                Grade::Bad,
                tr.tr_args("export-over", &[("count", &over.to_string())]),
                tr.tr("export-over-hint"),
                Some(Fix::Pack),
            );
        }
        let size = self.final_size();
        let (padding, need) = (layout.settings.padding, gap(size));
        // The islands of a larger map lie nearer in a smaller one.
        let padding = padding * size / layout.settings.size.max(1);
        if packs && padding < need {
            say(
                Grade::Warning,
                tr.tr_args("export-padding", &[("count", &padding.to_string())]),
                tr.tr_args(
                    "export-padding-hint",
                    &[("size", &size.to_string()), ("count", &need.to_string())],
                ),
                Some(Fix::Padding(
                    (need * layout.settings.size).div_ceil(size.max(1)),
                )),
            );
        }
        if layout.cramped() {
            say(
                Grade::Warning,
                tr.tr("export-cramped"),
                tr.tr("export-cramped-hint"),
                Some(Fix::AnyDensity),
            );
        }
        let Some(low) = self.low() else { return };
        // The share of the surface whose density is far from the mean.
        let (mut far, mut whole) = (0.0, 0.0);
        let mean = f64::from(layout.density) / f64::from(layout.settings.size.max(1));
        for island in layout.islands.iter() {
            let Some(part) = low.scene.parts.get(island.part as usize) else {
                continue;
            };
            let area = f64::from(island.area(part));
            if area > 0.0 && mean > 0.0 {
                let times = (f64::from(island.uv_area()) / area).sqrt() / mean;
                whole += area;
                if !(0.5..=2.0).contains(&times) {
                    far += area;
                }
            }
        }
        let density = f64::from(layout.density) * f64::from(size)
            / f64::from(layout.settings.size.max(1))
            / 100.0;
        let density = format!("{density:.1}");
        let detail = tr.tr_args("export-density-hint", &[("count", &density)]);
        if whole > 0.0 && far / whole > 0.05 {
            let share = format!("{:.0}", far / whole * 100.0);
            say(
                Grade::Warning,
                tr.tr_args("export-uneven", &[("count", &share)]),
                detail,
                Some(Fix::Pack),
            );
        } else if whole > 0.0 {
            say(Grade::Good, tr.tr("export-density"), detail, None);
        }
    }

    fn check_bake(&self, tr: &Localizer, say: &mut dyn FnMut(Grade, String, String, Option<Fix>)) {
        let project = self.history.now();
        let high = project.source(Slot::High).is_some();
        let done = self.fitting();
        if self.bake.done.is_some() && self.bake_is_stale() {
            say(
                Grade::Warning,
                tr.tr("export-stale"),
                tr.tr("export-stale-hint"),
                Some(Fix::Bake),
            );
        } else if let Some(done) = done {
            if done.draft {
                say(
                    Grade::Warning,
                    tr.tr("export-draft"),
                    tr.tr("export-draft-hint"),
                    Some(Fix::Bake),
                );
            }
            if let Some(baked) = done.baked(0).filter(|_| high) {
                let total = baked.report.total();
                let missed = total.missed as f64 / total.pixels.max(1) as f64;
                if missed > 0.01 {
                    let share = format!("{:.1}", missed * 100.0);
                    say(
                        Grade::Warning,
                        tr.tr_args("export-missed", &[("count", &share)]),
                        tr.tr("export-missed-hint"),
                        Some(Fix::Reach),
                    );
                } else {
                    let hint = tr.tr("export-baked-hint");
                    say(Grade::Good, tr.tr("export-baked"), hint, None);
                }
                if baked
                    .tiles
                    .iter()
                    .all(|t| t.map(&Key::Map(Map::Normal)).is_none())
                {
                    let hint = tr.tr("export-no-normal-hint");
                    say(Grade::Note, tr.tr("export-no-normal"), hint, None);
                }
            }
        } else if high || project.levels().is_some() || project.materials().is_empty() {
            let grade = if high { Grade::Warning } else { Grade::Note };
            say(
                grade,
                tr.tr("export-not-baked"),
                tr.tr("export-not-baked-hint"),
                Some(Fix::Bake),
            );
        }
    }

    /// Does what the button beside a finding says.
    pub fn mend(&mut self, ctx: &egui::Context, fix: &Fix) {
        match fix {
            Fix::Unwrap => {
                // For the maps that will lie on it, or the gaps between the
                // islands would be the next finding.
                let size = self.final_size();
                let how = Uv {
                    size,
                    padding: gap(size),
                    ..Uv::default()
                };
                self.show(Slot::Low);
                self.uv.view.fit = true;
                self.history.change(|p| p.set_uv(Some(how)));
            }
            Fix::Pack if self.history.now().uv().is_none() => {
                self.start_uv(Cut::Keep { pack: true });
            }
            Fix::Pack => self.pack_again(),
            Fix::Padding(n) => self.change_uv(|s| s.padding = *n),
            Fix::AnyDensity => self.change_uv(|s| s.density = None),
            Fix::OneTile => self.change_uv(|s| s.tiles = 1),
            Fix::Bake => self.start_bake(false),
            Fix::Reach => {
                self.extend_reach();
                self.start_bake(false);
            }
            Fix::Glb => {
                let mut how = self.export_how();
                how.preset.mesh = MeshFile::Glb;
                self.export.edit = None;
                self.history.change(|p| p.set_export(Some(how)));
            }
            Fix::Repair => {
                // The repaired model waits for a yes in the window behind.
                self.export.open = false;
                self.show(Slot::Low);
                self.repair(ctx, Repair::default());
            }
            Fix::Kinds(kinds) => self.change_worn(|layers| {
                for (layer, id, better) in kinds {
                    let node = layers.get_mut(*layer).and_then(|l| l.graph.node_mut(*id));
                    if let Some(peltit_graph::Op::Image { kind, .. }) = node.map(|n| &mut n.op) {
                        *kind = *better;
                    }
                }
            }),
        }
    }

    /// All that can be mended at once; new maps are made last, once.
    pub fn mend_all(&mut self, ctx: &egui::Context, fixes: &[Fix]) {
        let bakes = |f: &Fix| matches!(f, Fix::Bake | Fix::Reach);
        let moves = |f: &Fix| {
            matches!(
                f,
                Fix::Unwrap | Fix::Pack | Fix::Padding(_) | Fix::AnyDensity | Fix::OneTile
            )
        };
        let had_maps = self.bake.done.is_some();
        for fix in fixes.iter().filter(|f| !bakes(f)) {
            self.mend(ctx, fix);
        }
        if fixes.contains(&Fix::Reach) {
            self.extend_reach();
        }
        if fixes.iter().any(bakes) || (had_maps && fixes.iter().any(moves)) {
            self.start_bake(false);
        }
    }

    /// Whether something is still being made that belongs to the files.
    pub fn unfinished(&self) -> bool {
        let uv = self.history.now().uv().is_some() && self.unwrapped().is_none();
        (uv && self.uv.trouble().is_none())
            || self.bake.progress().is_some()
            || !self.jobs.is_empty()
            || self.dress.draft.is_some()
    }
}

impl PeltItApp {
    /// Opens the dialog and reads the presets of the user.
    pub(crate) fn open_export(&mut self) {
        self.asset.export.open = true;
        self.asset.export.edit = None;
        self.read_presets();
    }

    pub(crate) fn read_presets(&mut self) {
        let folder = self.paths.as_ref().map(|p| p.engines_dir());
        self.asset.export.own = folder.map(|f| peltit_engines::own(&f)).unwrap_or_default();
    }

    /// Writes the asset; asks first if that replaces files of others.
    pub(crate) fn write_asset(&mut self, ctx: &egui::Context, sure: bool) {
        let asset = &mut self.asset;
        if asset.export.job.is_some() {
            return;
        }
        let Some(order) = asset.shipment().filter(|o| !o.planned.is_empty()) else {
            return;
        };
        if order.folder.as_os_str().is_empty() {
            asset.ask = Some(crate::asset::Ask::AssetFolder);
            return;
        }
        let files: Vec<PathBuf> = order
            .planned
            .iter()
            .map(|p| order.folder.join(&p.path))
            .collect();
        if let Some(own) = own_file(files.iter(), &asset.read_files()) {
            let file = file_name(own);
            let text = self.tr.tr_args("bake-write-own", &[("file", &file)]);
            asset.export.follow = false;
            self.say(Weight::Error, text);
            return;
        }
        let marks = &asset.export.marks;
        let foreign = |f: &&PathBuf| f.exists() && !marks.get(*f).is_some_and(|m| m.holds(f));
        let foreign = files.iter().filter(foreign).count();
        if foreign > 0 && !sure {
            asset.bake.overwrite = Some(Overwrite {
                folder: order.folder,
                count: foreign,
                what: What::Asset,
            });
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        asset.export.job = Some(Arc::clone(&cancelled));
        let marks = marks.clone();
        let (send, wake) = (asset.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut writer = Writer {
                order: &order,
                marks,
                written: 0,
            };
            let go_on = || !cancelled.load(Ordering::Relaxed);
            let work = || writer.all(&go_on);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let result = result.unwrap_or_else(|_| Err("internal error".to_owned()));
            // What was written before a fault is known all the same.
            let shipped = Shipped {
                written: writer.written,
                marks: writer.marks,
                files,
                folder: order.folder.clone(),
                state: order.state.clone(),
            };
            let _ = send.send(News::Exported(Box::new((shipped, result))));
            wake.request_repaint();
        });
    }

    pub(crate) fn asset_written(&mut self, mut shipped: Shipped, result: Result<(), String>) {
        let export = &mut self.asset.export;
        export.job = None;
        export.marks = std::mem::take(&mut shipped.marks);
        match result {
            Ok(()) => {
                let count = shipped.written.to_string();
                let folder = shipped.folder.display().to_string();
                let quiet = export.follow && export.last.is_some();
                export.last = Some(shipped);
                if count == "0" && quiet {
                    return;
                }
                let args = [("count", count.as_str()), ("folder", folder.as_str())];
                let text = self.tr.tr_args("export-done", &args);
                self.note(Event::MapsWritten { count, folder });
                if !quiet {
                    self.say(Weight::Info, text);
                }
            }
            Err(reason) if reason.is_empty() => {}
            Err(reason) => {
                // Else the same fault would come again and again.
                export.follow = false;
                let text = self.tr.tr_args("write-failed", &[("reason", &reason)]);
                self.note(Event::WriteFailed { reason });
                self.say(Weight::Error, text);
            }
        }
    }

    /// Runs in every frame: keeps the files up to date if that is wished.
    pub(crate) fn tend_export(&mut self, ctx: &egui::Context) {
        if self.asset.export.open {
            self.asset.measure(ctx);
        }
        let export = &self.asset.export;
        let asked = self.asset.bake.overwrite.is_some();
        if !export.follow || export.job.is_some() || export.last.is_none() || asked {
            self.asset.export.changed = None;
            return;
        }
        let busy = self.asset.unfinished() || self.asset.bake_is_stale();
        let state = self.asset.export_state().filter(|_| !busy);
        let last = export.last.as_ref().map(|l| &l.state);
        let Some(state) = state.filter(|s| Some(s) != last) else {
            self.asset.export.changed = None;
            return;
        };
        match &self.asset.export.changed {
            Some((s, since)) if *s == state => {
                let left = REST.saturating_sub(since.elapsed());
                if left.is_zero() && !ctx.input(|i| i.pointer.any_down()) {
                    self.asset.export.changed = None;
                    self.write_asset(ctx, false);
                } else {
                    ctx.request_repaint_after(left.max(Duration::from_millis(50)));
                }
            }
            _ => {
                self.asset.export.changed = Some((state, Instant::now()));
                ctx.request_repaint_after(REST);
            }
        }
    }
}

impl Shipped {
    /// The models and textures: the rest only works from its folder.
    pub fn for_dragging(&self) -> Vec<PathBuf> {
        let preset = &self.state.how.preset;
        let wanted = [preset.file.extension(), preset.mesh.extension()];
        let fits = |f: &&PathBuf| {
            let end = f.extension().unwrap_or_default().to_string_lossy();
            wanted.contains(&end.as_ref()) && f.exists()
        };
        self.files.iter().filter(fits).cloned().collect()
    }
}

/// The channels of the materials as the window calls them.
pub fn output_text(output: &Output, tr: &Localizer) -> String {
    match output.map {
        Some(channel) => crate::material_card::channel_name(channel, tr),
        None => crate::material_card::scheme_hint(&output.scheme(), tr),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_kind_is_told_by_the_name() {
        let better = |file: &str, kind| better_kind(Path::new(file), kind);
        assert_eq!(
            better("wood_roughness.png", ImageKind::Color),
            Some(ImageKind::Grey)
        );
        assert_eq!(better("wood_roughness.png", ImageKind::Green), None);
        assert_eq!(better("wood_basecolor.png", ImageKind::Color), None);
        assert_eq!(
            better("wood_normal_dx.png", ImageKind::NormalGl),
            Some(ImageKind::NormalDx)
        );
        assert_eq!(better("wood_normal.png", ImageKind::NormalDx), None);
        assert_eq!(better("photo.png", ImageKind::Grey), None);
    }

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
