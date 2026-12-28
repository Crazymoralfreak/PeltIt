// SPDX-License-Identifier: Apache-2.0

//! The window of PeltIt: navigation, pages and what they share.

mod fonts;
#[cfg(debug_assertions)]
mod gallery;
mod pages;
mod saver;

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
            Page::Settings => Icon::GEAR,
            Page::About => Icon::INFO,
            #[cfg(debug_assertions)]
            Page::Gallery => Icon::LAYERS,
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Page::Asset => "page-asset",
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
    /// The logo at the size it is shown, in pixels.
    logo: Option<(usize, egui::TextureHandle)>,
    #[cfg(debug_assertions)]
    gallery: gallery::Gallery,
}

impl PeltItApp {
    fn new(paths: Option<Paths>, settings: Settings, notice: Option<LoadNotice>) -> Self {
        Self {
            tr: Localizer::new(language_of(&settings)),
            saved: settings.clone(),
            saver: paths.as_ref().map(|p| saver::Saver::new(p.settings_file())),
            settings,
            paths,
            system: SystemLook::default(),
            applied: None,
            page: Page::Asset,
            notice,
            fell_back: false,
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
        self.apply_settings(ui.ctx());
        self.navigation(ui);
        match self.page {
            Page::Asset => self.asset_page(ui),
            Page::Settings => self.settings_page(ui),
            Page::About => self.about_page(ui),
            #[cfg(debug_assertions)]
            Page::Gallery => self.gallery_page(ui),
        }
        if self.settings != self.saved {
            self.saved = self.settings.clone();
            if let Some(saver) = &self.saver {
                saver.save(self.settings.clone());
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
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    self.nav(ui, Page::About);
                    self.nav(ui, Page::Settings);
                    #[cfg(debug_assertions)]
                    self.nav(ui, Page::Gallery);
                });
            });
    }

    fn nav(&mut self, ui: &mut egui::Ui, page: Page) {
        let label = self.tr.tr(page.label_key());
        if controls::nav_item(ui, page.icon(), &label, self.page == page).clicked() {
            self.page = page;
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
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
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
pub fn run(software: bool) -> eframe::Result {
    // Without a home folder the window still opens; it keeps no settings.
    let paths = Paths::detect().ok();
    let (settings, notice) = paths
        .as_ref()
        .map(|p| peltit_settings::load(&p.settings_file()))
        .unwrap_or_default();
    let software = software || settings.software_render;
    let open = |software, fell_back| {
        run_window(
            paths.clone(),
            settings.clone(),
            notice.clone(),
            software,
            fell_back,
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
) -> eframe::Result {
    let mut wgpu_options = WgpuConfiguration::default();
    if software && let WgpuSetup::CreateNew(setup) = &mut wgpu_options.wgpu_setup {
        setup.native_adapter_selector = Some(Arc::new(software_adapter));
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
        Box::new(move |_| {
            let mut app = PeltItApp::new(paths, settings, notice);
            let look = peltit_system::appearance();
            app.system = SystemLook::new(look.accent.map(|c| (c.0, c.1, c.2)), look.high_contrast);
            app.fell_back = fell_back;
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests;
