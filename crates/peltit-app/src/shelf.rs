// SPDX-License-Identifier: Apache-2.0

//! The library of materials: a panel with a ball for each. Files are read
//! and balls are made aside.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{self, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, vec2};
use peltit_graph::{Engine, Graph};
use peltit_i18n::Localizer;
use peltit_material::{Builtin, Entry, Error, Found, Library, Loss, builtin, picture};
use peltit_project::Area;
use peltit_texture::Image;
use peltit_ui_kit::controls::{self, Button, Kind};
use peltit_ui_kit::{Icon, RADIUS};

use crate::PeltItApp;
use crate::asset::{Ask, Asset, file_name};
use crate::journal::Level;
use crate::shelf_dialogs::Dialog;
use crate::tour::{self, Target};

/// The side of a ball, in points and in pixels.
const BALL: f32 = 76.0;
const BALL_PIXELS: u32 = 160;

/// Files that may hold materials.
pub const FILES: [&str; 14] = [
    "peltmat", "zip", "mtlx", "gltf", "glb", "sbsar", "sbs", "spsm", "spmsk", "png", "jpg", "jpeg",
    "tga", "json",
];

/// Whether a dropped file is for the library. A glTF is a model first.
pub fn is_material(path: &Path) -> bool {
    let end = path.extension().and_then(|e| e.to_str());
    let end = end.unwrap_or_default().to_lowercase();
    let known = FILES.contains(&end.as_str());
    path.is_dir() || known && !["gltf", "glb", "json"].contains(&end.as_str())
}

/// Tells the materials of the library apart.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Id {
    Builtin(Builtin),
    Own(PathBuf),
}

pub struct Item {
    pub id: Id,
    /// None for one that comes with the program.
    pub entry: Option<Entry>,
    graph: Arc<Graph>,
    ball: Option<TextureHandle>,
}

/// What a material is, while it is dragged to the model.
pub struct Carried {
    name: String,
    graph: Arc<Graph>,
    ball: Option<TextureHandle>,
}

pub enum ShelfNews {
    Listed(Vec<Entry>),
    Ball(Id, Image),
    /// What was taken in, and what of it did not come along.
    Added(Result<(Vec<Entry>, Vec<Loss>), Error>),
    Found(Found),
    Exported(Result<(), Error>),
    Photo(u64, Box<crate::shelf_dialogs::Shot>),
    /// What the tool of Adobe told of a file.
    Described(u64, Result<String, Error>),
    Rendered(u64, Result<Found, Error>),
    /// The ball of a layer.
    Thumb(u64, Image),
}

/// Which materials are shown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Favourites,
    Own,
    Folder(String),
    Tag(String),
}

pub struct Shelf {
    pub library: Option<Library>,
    items: Vec<Item>,
    search: String,
    filter: Filter,
    pub picked: Option<Id>,
    pub dialog: Option<Dialog>,
    /// Imports that are under way.
    pub busy: usize,
    pub news: (Sender<ShelfNews>, Receiver<ShelfNews>),
    /// Nothing is read before the panel is seen.
    listed: bool,
    /// The balls of the layers on the model, by a number.
    thumbs: Vec<(u64, Graph, Option<TextureHandle>)>,
    next_thumb: u64,
}

impl Default for Shelf {
    fn default() -> Self {
        let own = |which| Item {
            id: Id::Builtin(which),
            entry: None,
            graph: Arc::new(builtin(which)),
            ball: None,
        };
        Self {
            library: None,
            items: Builtin::ALL.into_iter().map(own).collect(),
            search: String::new(),
            filter: Filter::All,
            picked: None,
            dialog: None,
            busy: 0,
            news: channel(),
            listed: false,
            thumbs: Vec::new(),
            next_thumb: 0,
        }
    }
}

pub fn builtin_key(which: Builtin) -> &'static str {
    match which {
        Builtin::Steel => "sample-steel",
        Builtin::Brushed => "sample-brushed",
        Builtin::Gold => "sample-gold",
        Builtin::Copper => "sample-copper",
        Builtin::Rust => "sample-rust",
        Builtin::Painted => "sample-painted",
        Builtin::Plastic => "sample-plastic",
        Builtin::Rubber => "sample-rubber",
        Builtin::Wood => "sample-wood",
        Builtin::Bricks => "sample-bricks",
        Builtin::Concrete => "sample-concrete",
        Builtin::Leather => "sample-leather",
        Builtin::Stone => "sample-stone",
        Builtin::Lamp => "sample-lamp",
    }
}

impl Item {
    fn name(&self, tr: &Localizer) -> String {
        match (&self.entry, &self.id) {
            (Some(entry), _) => entry.material.name.clone(),
            (None, Id::Builtin(which)) => tr.tr(builtin_key(*which)),
            (None, Id::Own(_)) => String::new(),
        }
    }

    fn is_favourite(&self) -> bool {
        self.entry.as_ref().is_some_and(|e| e.material.favourite)
    }

    fn fits(&self, filter: &Filter, search: &str, tr: &Localizer) -> bool {
        let own = self.entry.as_ref().map(|e| &e.material);
        let right = match filter {
            Filter::All => true,
            Filter::Favourites => self.is_favourite(),
            Filter::Own => own.is_some(),
            Filter::Folder(name) => own.is_some_and(|m| m.folder == *name),
            Filter::Tag(tag) => own.is_some_and(|m| m.tags.contains(tag)),
        };
        let search = search.trim().to_lowercase();
        let named = self.name(tr).to_lowercase().contains(&search);
        let tagged = own.is_some_and(|m| m.tags.iter().any(|t| t.to_lowercase().contains(&search)));
        right && (named || tagged)
    }
}

impl Shelf {
    pub fn open(&mut self, root: PathBuf) {
        self.library = Some(Library::new(root));
        self.listed = false;
    }

    /// Reads the library and makes the balls that are missing.
    fn list(&mut self, ctx: &egui::Context) {
        self.listed = true;
        let library = self.library.clone();
        let own: Vec<(Id, Arc<Graph>)> = self
            .items
            .iter()
            .filter(|i| i.entry.is_none())
            .map(|i| (i.id.clone(), Arc::clone(&i.graph)))
            .collect();
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let entries = library.map(|l| l.list()).unwrap_or_default();
            let _ = send.send(ShelfNews::Listed(entries.clone()));
            wake.request_repaint();
            let mut engine = Engine::default();
            for (id, graph) in own {
                if let Ok(image) = picture(&mut engine, &graph, BALL_PIXELS, &|| true)
                    && send.send(ShelfNews::Ball(id, image)).is_err()
                {
                    return;
                }
                wake.request_repaint();
            }
            for entry in entries {
                draw(&entry, &mut engine, &send, &wake);
            }
        });
    }

    fn redraw(&self, ctx: &egui::Context, entry: Entry) {
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || draw(&entry, &mut Engine::default(), &send, &wake));
    }

    fn put(&mut self, entry: Entry) {
        let id = Id::Own(entry.folder.clone());
        let graph = Arc::new(entry.material.graph.clone());
        match self.items.iter_mut().find(|i| i.id == id) {
            Some(item) => (item.entry, item.graph) = (Some(entry), graph),
            None => self.items.push(Item {
                id,
                entry: Some(entry),
                graph,
                ball: None,
            }),
        }
        let name = |i: &Item| i.entry.as_ref().map(|e| e.material.name.to_lowercase());
        // Those of the program come last, in their own order.
        self.items
            .sort_by_cached_key(|i| (i.entry.is_none(), name(i)));
    }

    /// The ball of any material, once it is made.
    pub fn ball_of(&mut self, ctx: &egui::Context, graph: &Graph) -> Option<TextureHandle> {
        let own = self.items.iter().find(|i| *i.graph == *graph);
        if let Some(ball) = own.and_then(|i| i.ball.clone()) {
            return Some(ball);
        }
        if let Some(thumb) = self.thumbs.iter().find(|t| t.1 == *graph) {
            return thumb.2.clone();
        }
        // While a slider moves there would be one for every place of it.
        if ctx.input(|i| i.pointer.any_down()) {
            return None;
        }
        self.next_thumb += 1;
        let number = self.next_thumb;
        if self.thumbs.len() >= 64 {
            self.thumbs.remove(0);
        }
        self.thumbs.push((number, graph.clone(), None));
        let (send, wake, graph) = (self.news.0.clone(), ctx.clone(), graph.clone());
        std::thread::spawn(move || {
            if let Ok(image) = picture(&mut Engine::default(), &graph, BALL_PIXELS, &|| true) {
                let _ = send.send(ShelfNews::Thumb(number, image));
                wake.request_repaint();
            }
        });
        None
    }

    /// The materials as a list to choose from.
    pub fn choose(&mut self, ui: &mut Ui, tr: &Localizer) -> Option<(String, Graph)> {
        if !self.listed {
            self.list(&ui.ctx().clone());
        }
        let mut out = None;
        egui::ScrollArea::vertical()
            .max_height(360.0)
            .show(ui, |ui| {
                ui.set_width(250.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                for item in &self.items {
                    let name = item.name(tr);
                    let row = controls::menu_item(ui, &name, false);
                    if let Some(ball) = &item.ball {
                        let at = row.rect.left_center() + vec2(19.0, 0.0);
                        let place = Rect::from_center_size(at, Vec2::splat(26.0));
                        paint_ball(ui.painter(), ball, place);
                    }
                    if row.clicked() {
                        out = Some((name, (*item.graph).clone()));
                    }
                }
            });
        out
    }

    pub fn picked_item(&self) -> Option<&Item> {
        let id = self.picked.as_ref()?;
        self.items.iter().find(|i| i.id == *id)
    }

    pub fn picked_name(&self, tr: &Localizer) -> Option<String> {
        self.picked_item().map(|i| i.name(tr))
    }

    /// Changes a material of the library, on the disk too.
    pub fn change(&mut self, id: &Id, change: impl FnOnce(&mut Entry)) -> Result<(), Error> {
        let item = self.items.iter().find(|i| i.id == *id);
        let (Some(mut entry), Some(library)) = (item.and_then(|i| i.entry.clone()), &self.library)
        else {
            return Ok(());
        };
        change(&mut entry);
        let saved = library.save(&entry)?;
        self.put(saved);
        Ok(())
    }

    pub fn delete(&mut self, id: &Id) -> Result<(), Error> {
        let at = self.items.iter().position(|i| i.id == *id);
        if let (Some(at), Some(library)) = (at, &self.library)
            && let Some(entry) = &self.items[at].entry
        {
            library.remove(entry)?;
            self.items.remove(at);
            self.picked = None;
        }
        Ok(())
    }

    /// Takes files or folders into the library. Sets of images are shown
    /// first, with what each image is taken for.
    pub fn take(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        let Some(library) = self.library.clone() else {
            return;
        };
        let substance = |p: &PathBuf| {
            let end = p.extension().map(|e| e.to_ascii_lowercase());
            end.is_some_and(|e| e == "sbsar" || e == "sbs")
        };
        if let [file] = &paths[..]
            && substance(file)
        {
            self.dialog = Some(Dialog::substance(file.clone()));
            return;
        }
        self.busy += 1;
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let work = || -> Result<ShelfNews, Error> {
                let (own, others): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| {
                    p.extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("peltmat"))
                });
                let mut entries = Vec::new();
                for path in own {
                    entries.push(library.import(&path)?);
                }
                let mut lost = Vec::new();
                if !others.is_empty() {
                    match peltit_material::look(&library, &others)? {
                        Some(found) if entries.is_empty() => return Ok(ShelfNews::Found(found)),
                        Some(found) => {
                            for set in &found.sets {
                                entries.push(library.add(set.draft())?);
                            }
                        }
                        None => {
                            for path in others {
                                for draft in peltit_material::import(&library, &path)? {
                                    lost.extend(draft.lost.clone());
                                    entries.push(library.add(draft)?);
                                }
                            }
                        }
                    }
                }
                Ok(ShelfNews::Added(Ok((entries, lost))))
            };
            let news = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .unwrap_or_else(|_| Err(Error::Damaged("internal error".to_owned())));
            let _ = send.send(news.unwrap_or_else(|e| ShelfNews::Added(Err(e))));
            wake.request_repaint();
        });
    }

    /// Adds finished drafts aside.
    pub fn add(
        &mut self,
        ctx: &egui::Context,
        drafts: Vec<peltit_material::Draft>,
        keep: Option<Found>,
    ) {
        let Some(library) = self.library.clone() else {
            return;
        };
        self.busy += 1;
        let (send, wake) = (self.news.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let done = drafts.into_iter().map(|d| library.add(d));
            let done: Result<Vec<Entry>, Error> = done.collect();
            // What an archive was unpacked to is needed until now.
            drop(keep);
            let _ = send.send(ShelfNews::Added(done.map(|e| (e, Vec::new()))));
            wake.request_repaint();
        });
    }

    pub fn picked(&mut self, ctx: &egui::Context, files: Vec<PathBuf>, ask: Ask) {
        match ask {
            Ask::Photo => {
                if let Some(first) = files.into_iter().next() {
                    self.photo(ctx, first);
                }
            }
            Ask::MaterialAs => {
                let entry = self.picked_item().and_then(|i| i.entry.clone());
                let (Some(entry), Some(mut to)) = (entry, files.into_iter().next()) else {
                    return;
                };
                if to
                    .extension()
                    .is_none_or(|e| !e.eq_ignore_ascii_case("peltmat"))
                {
                    let mut name = to.into_os_string();
                    name.push(".peltmat");
                    to = name.into();
                }
                let (send, wake) = (self.news.0.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let done = Library::export(&entry, &to);
                    let _ = send.send(ShelfNews::Exported(done));
                    wake.request_repaint();
                });
            }
            _ => self.take(ctx, files),
        }
    }

    /// The whole panel.
    pub fn show(&mut self, ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
        if !self.listed {
            self.list(&ui.ctx().clone());
        }
        let area = ui.available_rect_before_wrap();
        let panel = ui.interact(area, ui.scope_id().with("shelf"), Sense::hover());
        tour::mark(&panel, Target::Shelf);
        egui::Frame::new().inner_margin(10).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            self.head(ui, asset, tr);
            let foot = if self.picked_item().is_some() {
                44.0
            } else {
                0.0
            };
            let height = (ui.available_height() - foot).max(60.0);
            egui::ScrollArea::vertical()
                .max_height(height)
                .auto_shrink(false)
                .show(ui, |ui| self.grid(ui, asset, tr));
            self.foot(ui, asset, tr);
        });
    }

    fn head(&mut self, ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 34.0;
            let search = egui::TextEdit::singleline(&mut self.search)
                .hint_text(tr.tr("shelf-search"))
                .margin(egui::Margin::symmetric(8, 8))
                .desired_width(180.0);
            let search = ui.add(search);
            let name = tr.tr("shelf-search");
            ui.ctx()
                .accesskit_node_builder(search.id, |n| n.set_label(name));
            let name = match &self.filter {
                Filter::All => tr.tr("shelf-all"),
                Filter::Favourites => tr.tr("shelf-favourites"),
                Filter::Own => tr.tr("shelf-own"),
                Filter::Folder(name) | Filter::Tag(name) => name.clone(),
            };
            let button = ui.add(Button::new(name).icon(Icon::DOWN));
            egui::Popup::menu(&button).show(|ui| {
                ui.set_width(220.0);
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| self.filters(ui, tr));
            });
            let import = Button::new(tr.tr("shelf-import")).icon(Icon::IMPORT);
            let import = ui.add_enabled(self.library.is_some(), import);
            egui::Popup::menu(&import).show(|ui| {
                ui.set_width(260.0);
                for (icon, name, ask) in [
                    (Icon::IMPORT, tr.tr("shelf-import-files"), Ask::Materials),
                    (
                        Icon::FOLDER,
                        tr.tr("shelf-import-folder"),
                        Ask::MaterialFolder,
                    ),
                    (Icon::IMAGE, tr.tr("shelf-import-photo"), Ask::Photo),
                    (Icon::IMAGE, tr.tr("normals-title"), Ask::NormalMap),
                    (Icon::MODEL, tr.tr("enlarge-open"), Ask::Enlarge),
                ] {
                    if controls::menu_action(ui, icon, &name, "").clicked() {
                        asset.ask = Some(ask);
                    }
                }
            });
            if self.busy > 0 {
                ui.spinner();
            }
        });
    }

    fn filters(&mut self, ui: &mut Ui, tr: &Localizer) {
        let mut folders: Vec<&str> = Vec::new();
        let mut tags: Vec<&str> = Vec::new();
        for material in self
            .items
            .iter()
            .filter_map(|i| Some(&i.entry.as_ref()?.material))
        {
            folders.push(&material.folder);
            tags.extend(material.tags.iter().map(String::as_str));
        }
        for list in [&mut folders, &mut tags] {
            list.sort_unstable();
            list.dedup();
            list.retain(|n| !n.is_empty());
        }
        let mut wanted = None;
        let mut line = |ui: &mut Ui, name: &str, filter: Filter| {
            if controls::menu_item(ui, name, self.filter == filter).clicked() {
                wanted = Some(filter);
            }
        };
        line(ui, &tr.tr("shelf-all"), Filter::All);
        line(ui, &tr.tr("shelf-favourites"), Filter::Favourites);
        line(ui, &tr.tr("shelf-own"), Filter::Own);
        if !folders.is_empty() {
            controls::hint(ui, &tr.tr("shelf-folders"));
        }
        for name in folders {
            line(ui, name, Filter::Folder(name.to_owned()));
        }
        if !tags.is_empty() {
            controls::hint(ui, &tr.tr("shelf-tags"));
        }
        for name in tags {
            line(ui, name, Filter::Tag(name.to_owned()));
        }
        if let Some(filter) = wanted {
            self.filter = filter;
        }
    }

    fn grid(&mut self, ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
        let fitting: Vec<usize> = (0..self.items.len())
            .filter(|i| self.items[*i].fits(&self.filter, &self.search, tr))
            .collect();
        if fitting.is_empty() {
            controls::hint(ui, &tr.tr("shelf-nothing"));
            return;
        }
        let gap = 8.0;
        let size = vec2(BALL + 16.0, BALL + 32.0);
        let columns = ((ui.available_width() + gap) / (size.x + gap))
            .floor()
            .max(1.0) as usize;
        let mut star = None;
        ui.spacing_mut().item_spacing = Vec2::splat(gap);
        for row in fitting.chunks(columns) {
            ui.horizontal(|ui| {
                for &i in row {
                    let item = &self.items[i];
                    let on = self.picked.as_ref() == Some(&item.id);
                    let name = item.name(tr);
                    let response = card(ui, item, &name, on, size);
                    if ui.is_rect_visible(response.rect)
                        && response.hovered()
                        && item.entry.is_some()
                        || item.is_favourite()
                    {
                        let at = response.rect.right_top() + vec2(-14.0, 14.0);
                        let place = Rect::from_center_size(at, Vec2::splat(24.0));
                        let id = response.id.with("star");
                        let button = ui.interact(place, id, Sense::click());
                        let label = tr.tr("shelf-favourite");
                        let set = item.is_favourite();
                        button.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, true, set, &label)
                        });
                        let p = controls::palette(ui);
                        let (icon, ink) = if set {
                            (Icon::STARRED, p.warning)
                        } else {
                            (Icon::STAR, p.text_muted)
                        };
                        icon.paint(ui.painter(), place.shrink(4.0), ink);
                        if button.clicked() {
                            star = Some(item.id.clone());
                        }
                    }
                    response.dnd_set_drag_payload(Carried {
                        name: name.clone(),
                        graph: Arc::clone(&item.graph),
                        ball: item.ball.clone(),
                    });
                    let enter =
                        response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if response.clicked() {
                        self.picked = Some(item.id.clone());
                    }
                    if asset.paint.on {
                        // The brush has it at once.
                        if response.clicked() || enter {
                            asset.brush_material(name, (*item.graph).clone());
                        }
                    } else if response.double_clicked() || enter {
                        asset.put_on(name, (*item.graph).clone(), Area::All);
                    }
                }
            });
        }
        if let Some(id) = star
            && let Err(e) = self.change(&id, |e| e.material.favourite = !e.material.favourite)
        {
            self.fail(e);
        }
    }

    /// An error that belongs to no thread takes the same way.
    pub fn fail(&mut self, e: Error) {
        self.busy += 1;
        let _ = self.news.0.send(ShelfNews::Added(Err(e)));
    }

    fn foot(&mut self, ui: &mut Ui, asset: &mut Asset, tr: &Localizer) {
        let Some(item) = self.picked_item() else {
            return;
        };
        let (name, own) = (item.name(tr), item.entry.clone());
        let graph = Arc::clone(&item.graph);
        ui.horizontal(|ui| {
            let ready = asset.model(peltit_project::Slot::Low).is_some();
            let put = Button::new(tr.tr("shelf-put")).kind(Kind::Primary);
            let put = ui.add_enabled(ready, put);
            if put
                .on_disabled_hover_text(tr.tr("shelf-put-no-model"))
                .clicked()
            {
                asset.put_on(name.clone(), (*graph).clone(), Area::All);
            }
            if let (Some(entry), Some(id)) = (own, self.picked.clone()) {
                if controls::icon_button(ui, Icon::GEAR, &tr.tr("shelf-edit"), false).clicked() {
                    self.dialog = Some(Dialog::edit(id.clone(), &entry.material));
                }
                if controls::icon_button(ui, Icon::EXPORT, &tr.tr("shelf-export"), false).clicked()
                {
                    asset.ask = Some(Ask::MaterialAs);
                }
                if controls::icon_button(ui, Icon::TRASH, &tr.tr("shelf-delete"), false).clicked() {
                    self.dialog = Some(Dialog::Delete(id, name.clone()));
                }
            }
            let text = egui::RichText::new(&name).size(13.0);
            ui.add(egui::Label::new(text).truncate());
        });
    }
}

/// Makes the ball of a material and tells the panel.
fn draw(entry: &Entry, engine: &mut Engine, send: &Sender<ShelfNews>, wake: &egui::Context) {
    let image = Library::thumb(entry).or_else(|| {
        let image = picture(engine, &entry.material.graph, BALL_PIXELS, &|| true).ok()?;
        Library::keep_thumb(entry, &image);
        Some(image)
    });
    if let Some(image) = image {
        let _ = send.send(ShelfNews::Ball(Id::Own(entry.folder.clone()), image));
        wake.request_repaint();
    }
}

fn card(ui: &mut Ui, item: &Item, name: &str, on: bool, size: Vec2) -> egui::Response {
    let p = controls::palette(ui);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, on, name));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    let fill = if on {
        p.soft(p.accent)
    } else {
        p.surface_raised
    };
    let line = match (on, response.hovered() || response.has_focus()) {
        (true, _) => Stroke::new(2.0, p.accent),
        (false, true) => Stroke::new(1.0, p.text_muted),
        (false, false) => Stroke::new(1.0, p.divider()),
    };
    painter.rect(rect, RADIUS, fill, line, StrokeKind::Inside);
    let ball = Rect::from_min_size(rect.min + vec2(8.0, 6.0), Vec2::splat(BALL));
    match &item.ball {
        Some(texture) => paint_ball(painter, texture, ball),
        None => {
            painter.circle_filled(ball.center(), BALL * 0.44, p.surface_sunken);
        }
    }
    let ink = if on { p.ink_on_soft(p.accent) } else { p.text };
    let font = egui::FontId::proportional(12.0);
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(size.x - 10.0);
    let text = painter.layout_job(job);
    let cut = text.elided;
    let at = egui::pos2(rect.center().x - text.size().x / 2.0, ball.bottom() + 4.0);
    painter.galley(at, text, ink);
    let response = response.on_hover_cursor(egui::CursorIcon::Grab);
    if cut {
        return response.on_hover_text(name);
    }
    response
}

pub fn paint_ball(painter: &egui::Painter, texture: &TextureHandle, at: Rect) {
    let whole = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    painter.image(texture.id(), at, whole, peltit_ui_kit::UNTINTED);
}

/// A material that was let go over the model, until its place is chosen.
#[derive(Clone)]
struct Dropped {
    at: egui::Pos2,
    carried: Arc<Carried>,
    part: usize,
    triangle: u32,
}

/// What of the model a material can go on, for the triangle under it.
fn places(asset: &Asset, part: usize, triangle: u32, tr: &Localizer) -> Vec<(String, Area)> {
    let mut out = vec![(tr.tr("place-all"), Area::All)];
    let Some(scene) = asset.low().map(|m| &m.scene) else {
        return out;
    };
    let Some(on) = scene.parts.get(part) else {
        return out;
    };
    out.push((
        tr.tr("place-island"),
        Area::Island {
            part: part as u32,
            triangle,
            shape: peltit_uv::shape(scene),
        },
    ));
    let material = on.materials.get(triangle as usize);
    if let Some(name) = material.and_then(|m| scene.materials.get(*m as usize)) {
        let text = tr.tr_args("place-material", &[("name", name)]);
        out.push((text, Area::Material { name: name.clone() }));
    }
    out
}

/// A material over the model: its ball goes with the pointer, and where it
/// is let go a small menu asks for the place. `under` finds the triangle.
pub fn drop_on(
    ui: &mut Ui,
    response: &egui::Response,
    asset: &mut Asset,
    tr: &Localizer,
    under: impl Fn(egui::Pos2, &Asset) -> Option<(usize, u32)>,
) {
    let slot = ui.scope_id().with("dropped");
    let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
    if let (Some(at), Some(carried)) = (pointer, egui::DragAndDrop::payload::<Carried>(ui.ctx())) {
        let layer = egui::LayerId::new(egui::Order::Tooltip, slot.with("ball"));
        let painter = ui.ctx().layer_painter(layer);
        if let Some(ball) = &carried.ball {
            let place = Rect::from_center_size(at + vec2(18.0, 18.0), Vec2::splat(52.0));
            paint_ball(&painter, ball, place);
        }
    }
    if let (Some(at), Some(carried)) = (pointer, response.dnd_release_payload::<Carried>()) {
        let low = asset.shown == peltit_project::Slot::Low && asset.bake.level == 0;
        match under(at, asset).filter(|_| low) {
            Some((part, triangle)) => {
                let dropped = Dropped {
                    at,
                    carried,
                    part,
                    triangle,
                };
                ui.data_mut(|d| d.insert_temp(slot, dropped));
            }
            None => asset.put_on(carried.name.clone(), (*carried.graph).clone(), Area::All),
        }
    }
    let Some(dropped) = ui.data(|d| d.get_temp::<Dropped>(slot)) else {
        return;
    };
    let mut done = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let area = egui::Area::new(slot.with("menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(dropped.at)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(250.0);
                controls::hint(ui, &tr.tr("place-title"));
                for (name, on) in places(asset, dropped.part, dropped.triangle, tr) {
                    if controls::menu_item(ui, &name, false).clicked() {
                        let graph = (*dropped.carried.graph).clone();
                        asset.put_on(dropped.carried.name.clone(), graph, on);
                        done = true;
                    }
                }
            });
        });
    done |= area.response.clicked_elsewhere() && !response.drag_stopped();
    if done {
        ui.data_mut(|d| d.remove::<Dropped>(slot));
    }
}

impl PeltItApp {
    pub(crate) fn tend_shelf(&mut self, ctx: &egui::Context) {
        if let Some(draft) = self.asset.dress.keep.take() {
            self.shelf.add(ctx, vec![draft], None);
        }
        while let Ok(news) = self.shelf.news.1.try_recv() {
            match news {
                ShelfNews::Listed(entries) => {
                    // Others may have come or gone while the list was read.
                    let there = entries.into_iter().filter(|e| e.folder.is_dir());
                    there.for_each(|e| self.shelf.put(e));
                }
                ShelfNews::Ball(id, image) => {
                    let (w, h, pixels) = image.preview(BALL_PIXELS);
                    let size = [w as usize, h as usize];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
                    let options = egui::TextureOptions::LINEAR;
                    if let Some(item) = self.shelf.items.iter_mut().find(|i| i.id == id) {
                        item.ball = Some(ctx.load_texture("ball", image, options));
                    }
                }
                ShelfNews::Thumb(number, image) => {
                    let (w, h, pixels) = image.preview(BALL_PIXELS);
                    let size = [w as usize, h as usize];
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
                    let options = egui::TextureOptions::LINEAR;
                    let mut thumbs = self.shelf.thumbs.iter_mut();
                    if let Some(thumb) = thumbs.find(|t| t.0 == number) {
                        thumb.2 = Some(ctx.load_texture("ball", image, options));
                    }
                }
                ShelfNews::Added(result) => {
                    self.shelf.busy = self.shelf.busy.saturating_sub(1);
                    match result {
                        Ok((entries, lost)) => self.materials_added(ctx, entries, &lost),
                        Err(e) => {
                            let text = self.material_error(&e);
                            self.say(Level::Error, text);
                        }
                    }
                }
                ShelfNews::Found(found) => {
                    self.shelf.busy = self.shelf.busy.saturating_sub(1);
                    self.shelf.dialog = Some(Dialog::Sets(found));
                }
                ShelfNews::Exported(result) => {
                    let (level, text) = match result {
                        Ok(()) => (Level::Info, self.tr.tr("shelf-exported")),
                        Err(e) => (Level::Error, self.material_error(&e)),
                    };
                    self.say(level, text);
                }
                ShelfNews::Described(number, result) => {
                    let result = result.map_err(|e| self.material_error(&e));
                    self.shelf.described(number, result);
                }
                ShelfNews::Rendered(number, result) => {
                    let result = result.map_err(|e| self.material_error(&e));
                    self.shelf.rendered(number, result);
                }
                ShelfNews::Photo(number, shot) => self.shelf.photo_news(ctx, number, *shot),
            }
        }
    }

    fn materials_added(&mut self, ctx: &egui::Context, entries: Vec<Entry>, lost: &[Loss]) {
        let count = entries.len().to_string();
        for entry in entries {
            self.shelf.picked = Some(Id::Own(entry.folder.clone()));
            self.shelf.redraw(ctx, entry.clone());
            self.shelf.put(entry);
        }
        let text = self.tr.tr_args("shelf-added", &[("count", &count)]);
        self.say(Level::Info, text);
        if !lost.is_empty() {
            let name = |l: &Loss| match l {
                Loss::Node(name) | Loss::Image(name) => name.clone(),
            };
            let mut names: Vec<String> = lost.iter().map(name).collect();
            names.sort();
            names.dedup();
            let text = names.join(", ");
            let text = self.tr.tr_args("shelf-lost", &[("names", &text)]);
            self.say(Level::Warning, text);
        }
    }

    fn material_error(&self, e: &Error) -> String {
        let tr = &self.tr;
        match e {
            Error::Io { file, reason } => {
                let args = [("file", file_name(file)), ("reason", reason.clone())];
                let args = args.each_ref().map(|(k, v)| (*k, v.as_str()));
                tr.tr_args("shelf-error-io", &args)
            }
            Error::Damaged(reason) => tr.tr_args("shelf-error-damaged", &[("reason", reason)]),
            Error::TooLarge => tr.tr("shelf-error-large"),
            Error::Newer => tr.tr("shelf-error-newer"),
            Error::Empty => tr.tr("shelf-error-empty"),
            Error::Painter => tr.tr("shelf-error-painter"),
            Error::Substance => tr.tr("shelf-error-substance"),
            Error::Tool(reason) => tr.tr_args("shelf-error-tool", &[("reason", reason)]),
            Error::Cancelled => tr.tr("shelf-error-cancelled"),
        }
    }
}
