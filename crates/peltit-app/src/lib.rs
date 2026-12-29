// SPDX-License-Identifier: Apache-2.0

//! The window of PeltIt: navigation, pages and what they share.

mod ai_page;
mod asset;
mod assistant;
mod assistant_setup;
mod bake;
mod bake_card;
mod batch;
mod brush;
mod brushes;
mod canvas;
mod describe_card;
mod dress;
mod enlarge_tool;
mod examples;
mod export;
mod export_dialog;
mod flow;
mod fonts;
#[cfg(debug_assertions)]
mod gallery;
mod help;
mod journal;
mod layout;
mod link;
mod maps_view;
mod material_card;
mod measure;
mod nodes;
mod normal_tool;
mod pages;
mod paint;
mod paint_panel;
mod painter;
mod parameters;
mod pipeline;
mod project;
mod recipes;
mod report;
mod runs;
mod sample;
mod saver;
mod shelf;
mod shelf_dialogs;
mod show_dialog;
mod toast;
mod touch_up;
mod tour;
mod unpack;
mod unwrap;
mod updates;
mod uv_card;
mod uv_view;
mod view3d;

pub use measure::Measure;

use std::sync::Arc;

use eframe::egui;
use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
use peltit_i18n::{Language, Localizer};
use peltit_settings::{LoadNotice, Paths, Settings};
use peltit_ui_kit::{Icon, Palette, SystemLook, UNTINTED, controls};

/// The pages of the window. A page is listed here once it works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Asset,
    Pipeline,
    Batch,
    Recipes,
    Assistant,
    Ai,
    Journal,
    Help,
    Settings,
    About,
    /// Every control in every state; only in developer builds.
    #[cfg(debug_assertions)]
    Gallery,
}

impl Page {
    fn icon(self) -> Icon {
        match self {
            Page::Asset => Icon::ASSET,
            Page::Pipeline => Icon::FLOW,
            Page::Batch => Icon::BATCH,
            Page::Recipes => Icon::RECIPE,
            Page::Assistant => Icon::CHAT,
            Page::Ai => Icon::MODEL,
            Page::Journal => Icon::LOG,
            Page::Help => Icon::HELP,
            Page::Settings => Icon::GEAR,
            Page::About => Icon::INFO,
            #[cfg(debug_assertions)]
            Page::Gallery => Icon::LAYERS,
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Page::Asset => "page-asset",
            Page::Pipeline => "page-pipeline",
            Page::Batch => "page-batch",
            Page::Recipes => "page-recipes",
            Page::Assistant => "page-assistant",
            Page::Ai => "page-ai",
            Page::Journal => "page-journal",
            Page::Help => "page-help",
            Page::Settings => "page-settings",
            Page::About => "page-about",
            #[cfg(debug_assertions)]
            Page::Gallery => "page-gallery",
        }
    }
}

/// The language chosen in the settings, or that of the system.
fn language_of(settings: &Settings) -> Language {
    match settings.language.as_str() {
        "ru" => Language::Russian,
        "en" => Language::English,
        _ => Language::from_system(),
    }
}

/// The side of the logo in the navigation.
const LOGO: f32 = 26.0;

struct PeltItApp {
    tr: Localizer,
    settings: Settings,
    /// The settings as last given to the saver.
    saved: Settings,
    saver: Option<saver::Saver>,
    paths: Option<Paths>,
    system: SystemLook,
    /// What the fonts and colours were last set up from.
    applied: Option<(String, String)>,
    page: Page,
    notice: Option<LoadNotice>,
    /// The graphics card failed and the window draws without it.
    fell_back: bool,
    /// The graphics card and its driver.
    graphics: Option<String>,
    journal: Vec<journal::Entry>,
    redactor: peltit_redact::Redactor,
    toasts: Vec<toast::Toast>,
    report: Option<report::Report>,
    updater: updates::Updater,
    /// Before the saver is dropped the last copy must be written, so this
    /// stands after it.
    keeper: project::Keeper,
    asset: asset::Asset,
    /// Files that are about to leave the window under the pointer.
    drag_out: Vec<std::path::PathBuf>,
    /// They have just left: the window has not heard that the button is up.
    dragged_out: bool,
    /// The canvas with the nodes of a material.
    flow: flow::Flow,
    /// The canvas with the steps of the project.
    pipeline: pipeline::Pipeline,
    runs: runs::Runs,
    batch: batch::Batch,
    recipes: recipes::Recipes,
    /// The library of materials.
    shelf: shelf::Shelf,
    brushes: brushes::Brushes,
    normals: Option<normal_tool::NormalTool>,
    enlarge: Option<enlarge_tool::EnlargeTool>,
    showing: Option<show_dialog::Showing>,
    describe: describe_card::Describe,
    /// The live link with Blender.
    link: link::Blender,
    /// Maps that are open in PixelIt.
    touch_up: touch_up::TouchUp,
    networks: ai_page::Networks,
    assistant: assistant::Assistant,
    layouts: layout::Layouts,
    /// The layouts as last given to the saver.
    layouts_saved: String,
    tour: Option<tour::Tour>,
    stash: Option<tour::Stash>,
    /// The models of the tour that runs a pipeline.
    files: Option<sample::Files>,
    /// The tour is still to be offered.
    first_run: bool,
    help_article: &'static str,
    help_query: String,
    help_cache: egui_commonmark::CommonMarkCache,
    measuring: Option<measure::Measuring>,
    /// The logo at the size it is shown, in pixels.
    logo: Option<(usize, egui::TextureHandle)>,
    #[cfg(debug_assertions)]
    gallery: gallery::Gallery,
}

impl PeltItApp {
    fn new(paths: Option<Paths>, settings: Settings, notice: Option<LoadNotice>) -> Self {
        // Without a folder nothing is found, and nothing is downloaded.
        let models = paths.as_ref().map(Paths::models_dir).unwrap_or_default();
        let ai = Arc::new(peltit_ai::Ai::new(models));
        ai.store.choose(settings.models.clone());
        let networks = ai_page::Networks::new(Arc::clone(&ai), paths.is_some());
        let assistant = assistant::Assistant::new(&ai);
        let mut asset = asset::Asset::default();
        asset.bake.use_networks(&ai);
        asset.bake.can_clean = networks.ready(peltit_ai::catalog::OIDN);
        Self {
            tr: Localizer::new(language_of(&settings)),
            saved: settings.clone(),
            saver: None,
            settings,
            paths,
            system: SystemLook::default(),
            applied: None,
            page: Page::Asset,
            notice,
            fell_back: false,
            graphics: None,
            journal: Vec::new(),
            redactor: peltit_redact::Redactor::for_current_user(),
            toasts: Vec::new(),
            report: None,
            updater: updates::Updater::new(),
            keeper: project::Keeper::default(),
            asset,
            drag_out: Vec::new(),
            dragged_out: false,
            flow: flow::Flow::default(),
            pipeline: pipeline::Pipeline::default(),
            runs: runs::Runs::new(ai),
            batch: batch::Batch::default(),
            recipes: recipes::Recipes::default(),
            shelf: shelf::Shelf::default(),
            brushes: brushes::Brushes::default(),
            normals: None,
            enlarge: None,
            showing: None,
            describe: describe_card::Describe::new(),
            link: link::Blender::default(),
            touch_up: touch_up::TouchUp::default(),
            networks,
            assistant,
            layouts: layout::Layouts::default(),
            layouts_saved: String::new(),
            tour: None,
            stash: None,
            files: None,
            first_run: false,
            help_article: peltit_help::DEFAULT,
            help_query: String::new(),
            help_cache: egui_commonmark::CommonMarkCache::default(),
            measuring: None,
            logo: None,
            #[cfg(debug_assertions)]
            gallery: gallery::Gallery::default(),
        }
    }

    /// Puts the theme, scale and language of the settings into effect. Only
    /// what changed is done again, so a quiet frame costs nothing.
    fn apply_settings(&mut self, ctx: &egui::Context) {
        let look = (self.settings.theme.clone(), self.settings.accent.clone());
        if self.applied.as_ref() != Some(&look) {
            peltit_ui_kit::apply(ctx, &look.0, &look.1, self.system, &[]);
            fonts::install(ctx);
            self.applied = Some(look);
        }
        let scale = self.settings.ui_scale.clamp(75, 200) as f32 / 100.0;
        if (ctx.zoom_factor() - scale).abs() > 0.001 {
            ctx.set_zoom_factor(scale);
        }
        let time = if self.settings.animations { 0.12 } else { 0.0 };
        if ctx.global_style().animation_time != time {
            ctx.all_styles_mut(|s| s.animation_time = time);
        }
        if self.tr.language() != language_of(&self.settings) {
            self.tr = Localizer::new(language_of(&self.settings));
        }
        controls::set_palette(ctx, self.palette(ctx));
    }

    fn palette(&self, ctx: &egui::Context) -> Palette {
        peltit_ui_kit::active_palette(
            ctx,
            &self.settings.theme,
            &self.settings.accent,
            self.system,
            &[],
        )
    }

    /// One frame of the whole window; separate from `eframe::App` so tests
    /// can drive it without a real window.
    fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.apply_settings(&ctx);
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1)) {
            self.help_article = help::article_for(self.page);
            self.page = Page::Help;
        }
        self.take_writer_news(&ctx);
        self.tend_asset(&ctx);
        self.tend_project(&ctx);
        self.tend_shelf(&ctx);
        self.tend_runs(&ctx);
        self.tend_assistant();
        self.tend_describe(&ctx);
        self.tend_link(&ctx);
        self.tend_examples(&ctx);
        self.tend_touch(&ctx);
        if std::mem::take(&mut self.asset.to_ai) {
            self.page = Page::Ai;
        }
        self.navigation(ui);
        self.settle_pipeline(&ctx);
        match self.page {
            Page::Asset => self.asset_page(ui),
            Page::Pipeline => self.pipeline_page(ui),
            Page::Batch => self.batch_page(ui),
            Page::Recipes => self.recipes_page(ui),
            Page::Assistant => self.assistant_page(ui),
            Page::Ai => self.ai_page(ui),
            Page::Journal => self.journal_page(ui),
            Page::Help => self.help_page(ui),
            Page::Settings => self.settings_page(ui),
            Page::About => self.about_page(ui),
            #[cfg(debug_assertions)]
            Page::Gallery => self.gallery_page(ui),
        }
        self.report_dialog(&ctx);
        self.project_dialogs(&ctx);
        self.recipe_dialogs(&ctx);
        self.export_dialog(&ctx);
        self.show_dialog(&ctx);
        self.overwrite_dialog(&ctx);
        self.shelf_dialogs(&ctx);
        self.brush_dialog(&ctx);
        self.unpack_dialog(&ctx);
        self.normal_dialog(&ctx);
        self.enlarge_dialog(&ctx);
        self.link_dialog(&ctx);
        self.touch_dialog(&ctx);
        self.update_dialog(&ctx);
        self.tour_offer(&ctx);
        self.tour_overlay(&ctx);
        self.show_toasts(&ctx);
        if self.settings != self.saved {
            self.saved = self.settings.clone();
            if let Some(saver) = &self.saver {
                saver.settings(self.settings.clone());
            }
            // The change shows at once, not at the next move of the mouse.
            ui.ctx().request_repaint();
        }
    }

    fn navigation(&mut self, ui: &mut egui::Ui) {
        let p = controls::palette(ui);
        let frame = egui::Frame::new()
            .fill(p.surface_raised)
            .inner_margin(egui::Margin::symmetric(8, 14));
        egui::Panel::left("navigation")
            .resizable(false)
            .exact_size(188.0)
            .frame(frame)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    if let Some(logo) = self.logo(ui.ctx()) {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(LOGO), egui::Sense::hover());
                        ui.painter().image(
                            logo.id(),
                            rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            UNTINTED,
                        );
                    }
                    controls::heading(ui, &self.tr.tr("app-title"), 17.0);
                });
                ui.add_space(12.0);
                self.nav(ui, Page::Asset);
                self.nav(ui, Page::Pipeline);
                self.nav(ui, Page::Batch);
                self.nav(ui, Page::Recipes);
                self.nav(ui, Page::Assistant);
                self.nav(ui, Page::Ai);
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    self.nav(ui, Page::About);
                    self.nav(ui, Page::Settings);
                    self.nav(ui, Page::Help);
                    self.nav(ui, Page::Journal);
                    #[cfg(debug_assertions)]
                    self.nav(ui, Page::Gallery);
                });
            });
    }

    fn nav(&mut self, ui: &mut egui::Ui, page: Page) {
        let label = self.tr.tr(page.label_key());
        let item = controls::nav_item(ui, page.icon(), &label, self.page == page);
        match page {
            Page::Asset => tour::mark(&item, tour::Target::NavAsset),
            Page::Pipeline => tour::mark(&item, tour::Target::NavPipeline),
            Page::Recipes => tour::mark(&item, tour::Target::NavRecipes),
            Page::Assistant => tour::mark(&item, tour::Target::NavAssistant),
            Page::Settings => tour::mark(&item, tour::Target::NavSettings),
            Page::Help => tour::mark(&item, tour::Target::NavHelp),
            _ => {}
        }
        if item.clicked() {
            self.page = page;
        }
    }

    /// What the thread that writes files has to say.
    fn take_writer_news(&mut self, ctx: &egui::Context) {
        let news: Vec<_> = self
            .saver
            .iter()
            .flat_map(|s| s.written.try_iter())
            .collect();
        for item in news {
            if matches!(item, saver::Written::ProjectFailed(_)) {
                self.save_failed();
            }
            let (level, text) = match item {
                saver::Written::Report(file) => {
                    if let Some(folder) = file.parent() {
                        peltit_system::open_path(folder);
                    }
                    let event = journal::Event::ReportSaved {
                        file: file.display().to_string(),
                    };
                    self.note(event);
                    (journal::Level::Info, self.tr.tr("report-saved"))
                }
                saver::Written::Project(file, project) => {
                    self.project_saved(ctx, file, *project);
                    continue;
                }
                saver::Written::ProjectFailed(reason) | saver::Written::Failed(reason) => {
                    let text = self.tr.tr_args("write-failed", &[("reason", &reason)]);
                    self.note(journal::Event::WriteFailed { reason });
                    (journal::Level::Error, text)
                }
            };
            self.say(level, text);
        }
    }

    /// What is done once, when the window opens.
    fn begin(&mut self, ctx: &egui::Context) {
        if let Some(paths) = &self.paths {
            let wake = ctx.clone();
            self.saver = Some(saver::Saver::new(paths, move || wake.request_repaint()));
            if let Ok(text) = std::fs::read_to_string(paths.layout_file()) {
                self.layouts = layout::Layouts::from_text(&text);
            }
            self.layouts_saved = self.layouts.to_text();
            self.shelf.open(paths.materials_dir());
            if let Ok(text) = std::fs::read_to_string(paths.brushes_file()) {
                self.brushes.read(&text);
            }
        }
        self.begin_project();
        self.note(journal::Event::Started {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            system: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        });
        if let Some(name) = self.graphics.clone() {
            self.note(journal::Event::Graphics { name });
        }
        if self.fell_back {
            self.note(journal::Event::FellBack);
        }
        if let Some(LoadNotice::SetAside(file)) = &self.notice {
            let file = file.display().to_string();
            self.note(journal::Event::SettingsReset { file });
        }
        let crash = self
            .paths
            .as_ref()
            .and_then(|p| report::latest_crash(&p.crash_dir()));
        if let Some((time, _)) = crash
            && self.settings.crash_seen.is_none_or(|seen| seen < time)
        {
            self.settings.crash_seen = Some(time);
            self.note(journal::Event::Crashed);
            let text = self.tr.tr("crash-last-time");
            self.say(journal::Level::Warning, text);
        }
        if self.measuring.is_none() {
            self.first_run = self.paths.is_some() && self.settings.tours.is_empty();
            self.check_on_start(ctx);
        }
    }

    /// The logo, scaled down to exactly the pixels it covers: a picture
    /// shrunk by the graphics card would be grainy.
    fn logo(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let side = (LOGO * ctx.pixels_per_point()).round().max(1.0) as usize;
        if self.logo.as_ref().is_none_or(|(s, _)| *s != side) {
            let image = shrink(&window_icon(), side)?;
            let texture = ctx.load_texture("logo", image, egui::TextureOptions::LINEAR);
            self.logo = Some((side, texture));
        }
        self.logo.as_ref().map(|(_, texture)| texture.clone())
    }
}

/// `icon` as a square of `side` pixels, each the average of what it covers.
fn shrink(icon: &egui::IconData, side: usize) -> Option<egui::ColorImage> {
    let from = icon.width as usize;
    if from == 0 || icon.height as usize != from {
        return None;
    }
    let side = side.min(from);
    let mut out = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let (x0, x1) = (x * from / side, ((x + 1) * from).div_ceil(side));
            let (y0, y1) = (y * from / side, ((y + 1) * from).div_ceil(side));
            let mut sum = [0u32; 4];
            for row in y0..y1 {
                for column in x0..x1 {
                    let at = (row * from + column) * 4;
                    let pixel = icon.rgba.get(at..at + 4)?;
                    let alpha = u32::from(pixel[3]);
                    for c in 0..3 {
                        sum[c] += u32::from(pixel[c]) * alpha;
                    }
                    sum[3] += alpha;
                }
            }
            let count = ((x1 - x0) * (y1 - y0)) as u32;
            for c in 0..3 {
                out.push((sum[c] / sum[3].max(1)) as u8);
            }
            out.push((sum[3] / count) as u8);
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([side, side], &out))
}

impl eframe::App for PeltItApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if let Some((out, results)) = self.measuring.as_mut().and_then(|m| m.frame(ui.ctx())) {
            if let Err(e) = std::fs::write(&out, results.to_json()) {
                eprintln!("peltit: {}: {e}", out.display());
            }
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.draw(ui);
        let ctx = ui.ctx().clone();
        self.file_dialog(&ctx, frame);
        self.project_file_dialog(&ctx, frame);
        #[cfg(any(windows, target_os = "macos"))]
        if !self.drag_out.is_empty() {
            self.drag_files_out(frame);
            ctx.request_repaint();
        }
    }

    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        if !std::mem::take(&mut self.dragged_out) {
            return;
        }
        // The system took the pointer. Its own files are nothing to open.
        input.dropped_files.clear();
        input.hovered_files.clear();
        input.events.push(egui::Event::PointerButton {
            pos: egui::Pos2::new(-1.0, -1.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        input.events.push(egui::Event::PointerGone);
    }
}

fn window_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../peltit/icons/128x128@2x.png"))
        .unwrap_or_default()
}

/// Picks the software rasteriser of the system if there is one, else any
/// adapter: WARP on Windows, llvmpipe or lavapipe on Linux.
fn software_adapter(
    adapters: &[eframe::wgpu::Adapter],
    _surface: Option<&eframe::wgpu::Surface<'_>>,
) -> Result<eframe::wgpu::Adapter, String> {
    adapters
        .iter()
        .find(|a| a.get_info().device_type == eframe::wgpu::DeviceType::Cpu)
        .or_else(|| adapters.first())
        .cloned()
        .ok_or_else(|| "no graphics adapter, not even a software one".to_owned())
}

/// Opens the window and returns when it is closed. If the graphics card
/// cannot be used, the window opens again with software rendering.
/// `files`: a project or models to open.
pub fn run(
    software: bool,
    measure: Option<Measure>,
    files: Vec<std::path::PathBuf>,
) -> eframe::Result {
    // Without a home folder the window still opens; it keeps no settings.
    let paths = Paths::detect().ok();
    let (settings, notice) = paths
        .as_ref()
        .map(|p| peltit_settings::load(&p.settings_file()))
        .unwrap_or_default();
    if let Some(paths) = &paths {
        report::install_crash_hook(paths.crash_dir());
    }
    let software = software || settings.software_render;
    let open = |software, fell_back| {
        run_window(
            paths.clone(),
            settings.clone(),
            notice.clone(),
            software,
            fell_back,
            measure.clone(),
            files.clone(),
        )
    };
    match open(software, false) {
        Err(eframe::Error::Wgpu(_)) if !software => open(true, true),
        other => other,
    }
}

fn run_window(
    paths: Option<Paths>,
    settings: Settings,
    notice: Option<LoadNotice>,
    software: bool,
    fell_back: bool,
    measure: Option<Measure>,
    files: Vec<std::path::PathBuf>,
) -> eframe::Result {
    let mut wgpu_options = WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        if software {
            setup.native_adapter_selector = Some(Arc::new(software_adapter));
        }
        // Models of millions of triangles need larger buffers than the 256 MB
        // a device gives unless asked.
        let usual = Arc::clone(&setup.device_descriptor);
        setup.device_descriptor = Arc::new(move |adapter| {
            let mut descriptor = usual(adapter);
            descriptor.required_limits.max_buffer_size = adapter.limits().max_buffer_size;
            descriptor
        });
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(Localizer::new(language_of(&settings)).tr("app-title"))
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0])
            .with_icon(window_icon()),
        wgpu_options,
        // Kept with the settings, so in a portable copy too.
        persist_window: paths.is_some(),
        persistence_path: paths.as_ref().map(|p| p.config.join("window.ron")),
        ..Default::default()
    };
    eframe::run_native(
        "PeltIt",
        options,
        Box::new(move |cc| {
            let mut app = PeltItApp::new(paths, settings, notice);
            let look = peltit_system::appearance();
            app.system = SystemLook::new(look.accent.map(|c| (c.0, c.1, c.2)), look.high_contrast);
            app.asset.view.render = cc.wgpu_render_state.clone();
            app.fell_back = fell_back;
            app.measuring = measure.map(measure::Measuring::new);
            app.graphics = cc.wgpu_render_state.as_ref().map(|state| {
                let i = state.adapter.get_info();
                format!(
                    "{} ({:?}, {} {})",
                    i.name, i.backend, i.driver, i.driver_info
                )
            });
            app.begin(&cc.egui_ctx);
            app.open_files(&cc.egui_ctx, files);
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests;
