// SPDX-License-Identifier: Apache-2.0

//! The guided tours: one thing is lit, the rest is dimmed, and the user does
//! the real action. A step counts when its result is there, not when a
//! button was pressed.

use eframe::egui::{self, Rect, Vec2, vec2};
use peltit_project::Slot;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::asset::Asset;
use crate::bake::Shown;
use crate::layout::Preset;
use crate::{Page, PeltItApp, sample};

const HINT_WIDTH: f32 = 300.0;

/// The tours there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Course {
    /// From a model to the files of an engine.
    First,
    Window,
    Import,
    Uv,
    Bake,
    Material,
    Paint,
    Export,
    Pipeline,
    Assistant,
}

impl Course {
    /// The name in the settings.
    pub fn id(self) -> &'static str {
        match self {
            Course::First => "first",
            Course::Window => "window",
            Course::Import => "import",
            Course::Uv => "uv",
            Course::Bake => "bake",
            Course::Material => "material",
            Course::Paint => "paint",
            Course::Export => "export",
            Course::Pipeline => "pipeline",
            Course::Assistant => "assistant",
        }
    }

    fn steps(self) -> &'static [Step] {
        match self {
            Course::First => &FIRST,
            Course::Window => &WINDOW,
            Course::Import => &IMPORT,
            Course::Uv => &UV,
            Course::Bake => &BAKE,
            Course::Material => &MATERIAL,
            Course::Paint => &PAINT,
            Course::Export => &EXPORT,
            Course::Pipeline => &PIPELINE,
            Course::Assistant => &ASSISTANT,
        }
    }
}

/// Something a tour can show. The screen marks it where it draws it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    NavAsset,
    NavSettings,
    NavHelp,
    Themes,
    Layout,
    Undo,
    Shading,
    Faults,
    Repair,
    Apply,
    Unwrap,
    Seams,
    Stretch,
    UvMap,
    Turn,
    Draft,
    Heat,
    Reach,
    Brush,
    View,
    Bake,
    Maps,
    Shelf,
    Light,
    MaterialCard,
    WriteTextures,
    Export,
    Findings,
    WriteAsset,
    Flow,
    NavPipeline,
    NavRecipes,
    Canvas,
    AddStep,
    RunSteps,
    NavAssistant,
    ChatExamples,
    ChatProposal,
    ChatSetup,
    ChatAccess,
    PaintSwitch,
    PaintBrush,
    PaintPanel,
    Describe,
    Link,
    Show,
    Example,
}

/// What finishes a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Done {
    Opened(Page),
    ThemeChanged,
    LayoutChanged,
    /// The sides of the faces are shown.
    Facing,
    Marked,
    Proposed,
    Repaired,
    Undone,
    Unwrapped,
    SeamsShown,
    StretchShown,
    IslandPicked,
    IslandMoved,
    Drafted,
    HeatShown,
    Extended,
    BrushTaken,
    Painted,
    Baked,
    NormalShown,
    Dressed,
    /// Another light, or the line between before and after.
    Lit,
    Tuned,
    NodeChosen,
    /// The button was pressed; the tour writes nothing.
    TexturesAsked,
    /// The brush is in the hand, has left a stroke, and a layer was changed.
    HandTaken,
    Stroked,
    LayerChanged,
    ExportOpened,
    Mended,
    /// The same for the asset.
    AssetAsked,
    StepChosen,
    StepAdded,
    Ran,
    /// The assistant has proposed a change.
    ChangeProposed,
    /// The change is in the project.
    ChangeAccepted,
    SetupOpened,
    /// The models of an example are open.
    ExampleOpened,
    ShowOpened,
    /// There is nothing to do, only to read.
    Read,
}

/// One step of a tour.
struct Step {
    target: Target,
    /// The page the target is on; the tour opens it if need be.
    page: Option<Page>,
    done: Done,
}

const WINDOW: [Step; 5] = [
    Step {
        target: Target::NavSettings,
        page: None,
        done: Done::Opened(Page::Settings),
    },
    Step {
        target: Target::Themes,
        page: Some(Page::Settings),
        done: Done::ThemeChanged,
    },
    Step {
        target: Target::NavAsset,
        page: None,
        done: Done::Opened(Page::Asset),
    },
    Step {
        target: Target::Layout,
        page: Some(Page::Asset),
        done: Done::LayoutChanged,
    },
    Step {
        target: Target::NavHelp,
        page: None,
        done: Done::Opened(Page::Help),
    },
];

const fn on_asset(target: Target, done: Done) -> Step {
    Step {
        target,
        page: Some(Page::Asset),
        done,
    }
}

/// All of the way with one of the examples. Whoever skips a step goes on with
/// the ball of the other tours.
const FIRST: [Step; 7] = [
    on_asset(Target::Example, Done::ExampleOpened),
    on_asset(Target::Unwrap, Done::Unwrapped),
    on_asset(Target::Bake, Done::Baked),
    on_asset(Target::Shelf, Done::Dressed),
    on_asset(Target::Export, Done::ExportOpened),
    on_asset(Target::WriteAsset, Done::AssetAsked),
    on_asset(Target::Show, Done::ShowOpened),
];

/// Where the panels are for a step of it.
fn first_layout(step: usize) -> Preset {
    match step {
        0 | 1 => Preset::Uv,
        3 => Preset::Materials,
        _ => Preset::Baking,
    }
}

/// Goes over a model of its own, see `sample`.
const IMPORT: [Step; 6] = [
    on_asset(Target::Shading, Done::Facing),
    on_asset(Target::Faults, Done::Marked),
    on_asset(Target::Repair, Done::Proposed),
    on_asset(Target::Apply, Done::Repaired),
    on_asset(Target::Undo, Done::Undone),
    on_asset(Target::Link, Done::Read),
];

/// The same: a ball without a UV.
const UV: [Step; 5] = [
    on_asset(Target::Unwrap, Done::Unwrapped),
    on_asset(Target::Seams, Done::SeamsShown),
    on_asset(Target::Stretch, Done::StretchShown),
    on_asset(Target::UvMap, Done::IslandPicked),
    on_asset(Target::Turn, Done::IslandMoved),
];

/// A ball with bumps on a plain one, whose rays are too short.
const BAKE: [Step; 7] = [
    on_asset(Target::Draft, Done::Drafted),
    on_asset(Target::Heat, Done::HeatShown),
    on_asset(Target::Reach, Done::Extended),
    on_asset(Target::Brush, Done::BrushTaken),
    on_asset(Target::View, Done::Painted),
    on_asset(Target::Bake, Done::Baked),
    on_asset(Target::Maps, Done::NormalShown),
];

/// The ball without a material.
const MATERIAL: [Step; 5] = [
    on_asset(Target::Shelf, Done::Dressed),
    on_asset(Target::Light, Done::Lit),
    on_asset(Target::MaterialCard, Done::Tuned),
    on_asset(Target::Flow, Done::NodeChosen),
    on_asset(Target::WriteTextures, Done::TexturesAsked),
];

/// The ball with a material, to be painted.
const PAINT: [Step; 4] = [
    on_asset(Target::PaintSwitch, Done::HandTaken),
    on_asset(Target::PaintBrush, Done::Stroked),
    on_asset(Target::PaintPanel, Done::LayerChanged),
    on_asset(Target::Describe, Done::Read),
];

/// The ball with a material and a draft bake.
const EXPORT: [Step; 3] = [
    on_asset(Target::Export, Done::ExportOpened),
    on_asset(Target::Findings, Done::Mended),
    on_asset(Target::WriteAsset, Done::AssetAsked),
];

const fn on_canvas(target: Target, done: Done) -> Step {
    Step {
        target,
        page: Some(Page::Pipeline),
        done,
    }
}

/// The ball with bumps, in files of their own for as long as the tour goes.
const PIPELINE: [Step; 5] = [
    Step {
        target: Target::NavPipeline,
        page: None,
        done: Done::Opened(Page::Pipeline),
    },
    on_canvas(Target::Canvas, Done::StepChosen),
    on_canvas(Target::AddStep, Done::StepAdded),
    on_canvas(Target::RunSteps, Done::Ran),
    Step {
        target: Target::NavRecipes,
        page: None,
        done: Done::Opened(Page::Recipes),
    },
];

const fn on_chat(target: Target, done: Done) -> Step {
    Step {
        target,
        page: Some(Page::Assistant),
        done,
    }
}

/// The ball with bumps. The answers are rehearsed: no language model is
/// needed, and nothing is sent.
const ASSISTANT: [Step; 5] = [
    Step {
        target: Target::NavAssistant,
        page: None,
        done: Done::Opened(Page::Assistant),
    },
    on_chat(Target::ChatExamples, Done::ChangeProposed),
    on_chat(Target::ChatProposal, Done::ChangeAccepted),
    on_chat(Target::ChatSetup, Done::SetupOpened),
    on_chat(Target::ChatAccess, Done::Read),
];

/// What the user had open while a tour shows a model of its own.
pub struct Stash {
    pub asset: Asset,
    layouts: crate::layout::Layouts,
    /// The conversation of the user.
    chat: Option<peltit_tools::chats::Chat>,
}

impl Step {
    fn text_keys(&self) -> (&'static str, &'static str) {
        match self.target {
            Target::NavSettings => ("tour-settings", "tour-settings-text"),
            Target::Themes => ("tour-themes", "tour-themes-text"),
            Target::NavAsset => ("tour-asset", "tour-asset-text"),
            Target::Layout => ("tour-layout", "tour-layout-text"),
            Target::NavHelp => ("tour-help", "tour-help-text"),
            Target::Undo => ("tour-undo", "tour-undo-text"),
            Target::Shading => ("tour-facing", "tour-facing-text"),
            Target::Faults => ("tour-faults", "tour-faults-text"),
            Target::Repair => ("tour-repair", "tour-repair-text"),
            Target::Apply => ("tour-apply", "tour-apply-text"),
            Target::Unwrap => ("tour-unwrap", "tour-unwrap-text"),
            Target::Seams => ("tour-seams", "tour-seams-text"),
            Target::Stretch => ("tour-stretch", "tour-stretch-text"),
            Target::UvMap => ("tour-map", "tour-map-text"),
            Target::Turn => ("tour-turn", "tour-turn-text"),
            Target::Draft => ("tour-draft", "tour-draft-text"),
            Target::Heat => ("tour-heat", "tour-heat-text"),
            Target::Reach => ("tour-reach", "tour-reach-text"),
            Target::Brush => ("tour-brush", "tour-brush-text"),
            Target::View => ("tour-paint", "tour-paint-text"),
            Target::Bake => ("tour-bake", "tour-bake-text"),
            Target::Maps => ("tour-maps", "tour-maps-text"),
            Target::Shelf => ("tour-shelf", "tour-shelf-text"),
            Target::Light => ("tour-light", "tour-light-text"),
            Target::MaterialCard => ("tour-material", "tour-material-text"),
            Target::Flow => ("tour-flow", "tour-flow-text"),
            Target::WriteTextures => ("tour-textures", "tour-textures-text"),
            Target::Export => ("tour-export", "tour-export-text"),
            Target::Findings => ("tour-findings", "tour-findings-text"),
            Target::WriteAsset => ("tour-write", "tour-write-text"),
            Target::NavPipeline => ("tour-pipeline", "tour-pipeline-text"),
            Target::Canvas => ("tour-canvas", "tour-canvas-text"),
            Target::AddStep => ("tour-add-step", "tour-add-step-text"),
            Target::RunSteps => ("tour-run", "tour-run-text"),
            Target::NavRecipes => ("tour-recipes", "tour-recipes-text"),
            Target::NavAssistant => ("tour-assistant", "tour-assistant-text"),
            Target::ChatExamples => ("tour-chat-ask", "tour-chat-ask-text"),
            Target::ChatProposal => ("tour-chat-accept", "tour-chat-accept-text"),
            Target::ChatSetup => ("tour-chat-setup", "tour-chat-setup-text"),
            Target::ChatAccess => ("tour-chat-access", "tour-chat-access-text"),
            Target::PaintSwitch => ("tour-hand", "tour-hand-text"),
            Target::PaintBrush => ("tour-stroke", "tour-stroke-text"),
            Target::PaintPanel => ("tour-layers", "tour-layers-text"),
            Target::Describe => ("tour-describe", "tour-describe-text"),
            Target::Link => ("tour-link", "tour-link-text"),
            Target::Example => ("tour-example", "tour-example-text"),
            Target::Show => ("tour-show", "tour-show-text"),
        }
    }
}

/// Where `target` was drawn, and in which pass.
fn slot(target: Target) -> egui::Id {
    egui::Id::unique(("tour-target", target))
}

/// Tells the tours that `response` is `target`.
pub fn mark(response: &egui::Response, target: Target) {
    let ctx = &response.ctx;
    let place = (response.rect, ctx.cumulative_pass_nr());
    let wanted = ctx.data_mut(|d| {
        d.insert_temp(slot(target), place);
        d.get_temp(wanted()) == Some((target, place.1))
    });
    // What is seen already asks for nothing: a panel that does not scroll
    // would pass the wish on to another one, which can never fulfil it.
    let hidden = !response
        .interact_rect
        .expand(1.0)
        .contains_rect(response.rect);
    if wanted && hidden {
        // It lies outside of what a small window shows of its panel.
        response.scroll_to_me(None);
    }
}

/// Where the lit target is kept, with the pass it is wanted in.
fn wanted() -> egui::Id {
    egui::Id::unique("tour-wanted")
}

/// Where `target` is in the frame being drawn.
pub fn place(ctx: &egui::Context, target: Target) -> Option<Rect> {
    let (rect, pass): (Rect, u64) = ctx.data(|d| d.get_temp(slot(target)))?;
    (pass == ctx.cumulative_pass_nr()).then_some(rect)
}

/// A tour under way.
pub struct Tour {
    pub course: Course,
    pub step: usize,
    /// The theme and layout when the step began.
    before: (String, String),
    /// The size of the hint, known after it was drawn once.
    /// The material as the step found it.
    graph: Option<peltit_graph::Graph>,
    /// How many steps the pipeline had.
    steps: usize,
    /// The layers as the step found them, without what is painted.
    layers: Vec<peltit_project::Worn>,
    hint: Vec2,
}

/// What the user asked of the tour.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Back,
    Next,
    Pause,
}

impl PeltItApp {
    /// Starts a tour, or goes on from where it was paused.
    pub(crate) fn start_tour(&mut self, course: Course) {
        self.end_tour();
        let progress = self.settings.tours.get(course.id());
        let progress = progress.cloned().unwrap_or_default();
        let step = if progress.passed || progress.step >= course.steps().len() {
            0
        } else {
            progress.step
        };
        self.enter_step(course, step, true);
    }

    /// Gives back what the user had open.
    pub(crate) fn end_tour(&mut self) {
        self.tour = None;
        if let Some(stash) = self.stash.take() {
            self.asset = stash.asset;
            self.layouts = stash.layouts;
            self.pipeline.renew();
            if let Some(chat) = stash.chat {
                self.assistant.stop();
                self.assistant.end_rehearsal(chat);
            }
            // Files of the tour, and what it ran, go with it.
            if self.files.take().is_some() {
                self.runs.canvas = None;
            }
        }
    }

    /// `jump`: the step before was not done, so what it leaves behind has to
    /// be made.
    fn enter_step(&mut self, course: Course, step: usize, jump: bool) {
        let progress = self.settings.tours.entry(course.id().to_owned());
        let progress = progress.or_default();
        let Some(next) = course.steps().get(step) else {
            progress.step = 0;
            progress.passed = true;
            self.end_tour();
            let text = self.tr.tr("tour-passed");
            self.say(crate::journal::Level::Info, text);
            return;
        };
        progress.step = step;
        if course != Course::Window && jump {
            let render = self.asset.view.render.clone();
            let asset = match course {
                Course::First => sample::first(render, step),
                Course::Uv => sample::unwrapped(render, step),
                Course::Bake => sample::baked(render, step),
                Course::Material => sample::dressed(render, step),
                Course::Paint => sample::painted(render, step),
                Course::Export => sample::exported(render, step),
                Course::Pipeline => {
                    if self.files.is_none() {
                        self.files = sample::Files::new();
                    }
                    let folder = self.files.as_ref().map(|f| f.path());
                    sample::piped(render, step, folder.unwrap_or("".as_ref()))
                }
                Course::Assistant => self.rehearse(render, step),
                _ => sample::asset(render, step),
            };
            let asset = std::mem::replace(&mut self.asset, asset);
            let chat = (course == Course::Assistant && self.stash.is_none())
                .then(|| self.assistant.begin_rehearsal());
            // A node may be chosen from before.
            self.flow = crate::flow::Flow::default();
            self.pipeline.renew();
            if self.stash.is_none() {
                self.stash = Some(Stash {
                    asset,
                    layouts: std::mem::take(&mut self.layouts),
                    chat,
                });
                match course {
                    Course::Uv => self.layouts.choose(Preset::Uv.id()),
                    Course::Bake => self.layouts.choose(Preset::Baking.id()),
                    Course::Export => self.layouts.choose(Preset::Baking.id()),
                    Course::Material => self.layouts.choose(Preset::Materials.id()),
                    Course::Paint => self.layouts.choose(Preset::Painting.id()),
                    _ => {}
                }
            }
        }
        if course == Course::First {
            self.layouts.choose(first_layout(step).id());
            // The dialog of the step before.
            self.asset.export.open &= next.target != Target::Show;
        }
        if let Some(page) = next.page {
            self.page = page;
        } else if next.done == Done::Opened(self.page) {
            // Already there: the step would pass by itself, unseen.
            self.page = if self.page == Page::Asset {
                Page::About
            } else {
                Page::Asset
            };
        }
        self.tour = Some(Tour {
            course,
            step,
            before: (self.settings.theme.clone(), self.layouts.chosen.clone()),
            graph: {
                let worn = self.asset.history.now().materials().first();
                worn.map(|w| crate::dress::flat(&w.graph))
            },
            steps: self.asset.history.now().nodes().len(),
            layers: crate::dress::unpainted(self.asset.history.now().materials()),
            hint: vec2(HINT_WIDTH, 150.0),
        });
    }

    /// Offers the tour once, at the first start.
    pub(crate) fn tour_offer(&mut self, ctx: &egui::Context) {
        if !self.first_run {
            return;
        }
        let tr = &self.tr;
        let (mut start, mut later) = (false, false);
        let answer = controls::dialog(
            ctx,
            "tour-offer",
            &tr.tr("tour-offer"),
            &tr.tr("dialog-close"),
            controls::DIALOG,
            |ui| {
                ui.label(tr.tr("tour-offer-text"));
            },
            |ui| {
                let yes = Button::new(tr.tr("tour-start-first")).kind(Kind::Primary);
                start = ui.add(yes).clicked();
                later = ui.add(Button::new(tr.tr("tour-later"))).clicked();
            },
        );
        if start || later || answer == DialogAnswer::Dismissed {
            self.first_run = false;
            // Not offered again; the help page has the button.
            self.settings
                .tours
                .entry(Course::First.id().to_owned())
                .or_default();
        }
        if start {
            self.start_tour(Course::First);
        }
    }

    /// Lights the target of the step and dims the rest. Called after the
    /// page is drawn, so it knows where the target is in this very frame.
    pub(crate) fn tour_overlay(&mut self, ctx: &egui::Context) {
        let Some(tour) = &self.tour else {
            return;
        };
        let (course, at) = (tour.course, tour.step);
        let Some(step) = course.steps().get(at) else {
            self.end_tour();
            return;
        };
        let asset = &self.asset;
        let still = asset.bake.progress().is_none();
        let skin = asset.view.shading == peltit_render::Shading::Skin;
        let normal = Shown::Map(peltit_bake::Key::Map(peltit_bake::Map::Normal));
        let done = match step.done {
            Done::Opened(page) => self.page == page,
            Done::ThemeChanged => self.settings.theme != tour.before.0,
            Done::LayoutChanged => self.layouts.chosen != tour.before.1,
            Done::Facing => asset.view.shading == peltit_render::Shading::Facing,
            Done::Marked => asset.view.marked.is_some(),
            Done::Proposed => asset.proposal.is_some(),
            Done::Repaired => Slot::ALL.into_iter().any(|s| {
                let source = asset.history.now().source(s);
                source.is_some_and(|s| s.repair.is_some())
            }),
            Done::Undone => asset.history.can_redo(),
            Done::Unwrapped => asset.unwrapped().is_some(),
            Done::SeamsShown => asset.uv.cutting,
            Done::StretchShown => asset.uv.view.heat,
            Done::IslandPicked => !asset.uv.view.picked.is_empty(),
            Done::IslandMoved => {
                let how = asset.history.now().uv();
                how.is_some_and(|s| !s.edits.is_empty())
            }
            Done::Drafted => asset.fitting().is_some(),
            Done::HeatShown => skin && asset.bake.shown == Shown::Heat,
            Done::Extended => {
                let reach = asset.history.now().bake().and_then(|b| b.reach);
                still && reach.is_some_and(|r| r.front > sample::SHORT)
            }
            Done::BrushTaken => asset.bake.brush.is_some(),
            Done::Painted => {
                let how = asset.history.now().bake();
                still && how.is_some_and(|b| b.paint != Default::default())
            }
            Done::Baked => still && asset.fitting().is_some_and(|d| !d.draft),
            Done::NormalShown => skin && asset.bake.shown == normal,
            Done::Dressed => !asset.worn().is_empty(),
            Done::Lit => {
                let view = &asset.view;
                view.split.is_some() || view.place != peltit_render::Place::default()
            }
            Done::Tuned => {
                // Once the slider is let go.
                let worn = asset.history.now().materials().first();
                worn.is_some_and(|w| {
                    let new =
                        peltit_project::Worn::new(String::new(), w.graph.clone(), w.on.clone());
                    let moved = (w.times, w.offset) != (new.times, new.offset);
                    let graph = tour.graph.as_ref() != Some(&crate::dress::flat(&w.graph));
                    moved || !w.adjust.is_empty() || graph
                })
            }
            Done::NodeChosen => self.flow.has_chosen(),
            Done::HandTaken => asset.paint.on,
            Done::Stroked => asset.worn().iter().any(|l| !l.look.marks.is_empty()),
            Done::LayerChanged => {
                let draft = asset.dress.draft.is_some();
                !draft && crate::dress::unpainted(asset.worn()) != tour.layers
            }
            Done::TexturesAsked => asset.ask == Some(crate::asset::Ask::Textures),
            Done::ExportOpened => asset.export.open,
            Done::Mended => still && asset.fitting().is_some_and(|d| !d.draft),
            Done::StepChosen => !self.pipeline.chosen.is_empty(),
            Done::StepAdded => asset.history.now().nodes().len() > tour.steps,
            Done::Ran => {
                let board = self.runs.canvas.as_ref();
                board.is_some_and(|b| b.outcome == Some(peltit_work::run::Outcome::Done))
            }
            Done::ChangeProposed => self.assistant.proposal().is_some(),
            Done::ChangeAccepted => {
                let how = asset.history.now().bake();
                how.is_some_and(|b| b.size == LARGER) && !self.assistant.busy()
            }
            Done::SetupOpened => self.assistant.setup_open,
            Done::ExampleOpened => {
                asset.jobs.is_empty()
                    && [Slot::Low, Slot::High]
                        .iter()
                        .all(|s| asset.model(*s).is_some())
            }
            Done::ShowOpened => self.showing.is_some(),
            Done::Read => false,
            Done::AssetAsked => asset.ask == Some(crate::asset::Ask::AssetFolder),
        };
        if done {
            if matches!(step.done, Done::TexturesAsked | Done::AssetAsked) {
                self.asset.ask = None;
            }
            self.enter_step(course, at + 1, false);
            ctx.request_repaint();
            return;
        }
        let pass = ctx.cumulative_pass_nr() + 1;
        ctx.data_mut(|d| d.insert_temp(wanted(), (step.target, pass)));
        let hint = tour.hint;
        let Some(target) = place(ctx, step.target) else {
            // The user went to another page: bring the target back.
            if let Some(page) = step.page
                && self.page != page
            {
                self.page = page;
            }
            // Or closed the dialog it is in.
            if matches!(step.target, Target::Findings | Target::WriteAsset) {
                self.asset.export.open = true;
            }
            // The setting of the assistant was closed again, or opened too soon.
            match step.target {
                Target::ChatAccess => self.assistant.setup_open = true,
                Target::ChatExamples | Target::ChatProposal => self.assistant.setup_open = false,
                _ => {}
            }
            ctx.request_repaint();
            return;
        };
        let time = ctx.global_style().animation_time * 2.0;
        let id = egui::Id::unique("tour");
        let ease = |name: &str, value: f32| ctx.animate_value_with_time(id.with(name), value, time);
        let lit = target.expand(5.0);
        let lit = Rect::from_min_max(
            egui::pos2(ease("x0", lit.left()), ease("y0", lit.top())),
            egui::pos2(ease("x1", lit.right()), ease("y1", lit.bottom())),
        );
        let screen = ctx.content_rect();
        // Over a dialog the light has to lie higher than usual.
        let (low, high) = if self.asset.export.open {
            (egui::Order::Tooltip, egui::Order::Debug)
        } else {
            (egui::Order::Middle, egui::Order::Foreground)
        };
        dim(ctx, id, low, screen, lit);

        let (texts, last) = (step.text_keys(), at + 1 == course.steps().len());
        let (corner, toward) = beside(
            screen,
            target.expand(5.0),
            hint,
            matches!(step.target, Target::Layout | Target::Shading),
        );
        let mut ask = ctx
            .input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            .then_some(Ask::Pause);
        let tr = &self.tr;
        let shown = egui::Area::new(id.with("hint"))
            .order(high)
            .fixed_pos(corner)
            .show(ctx, |ui| {
                let p = controls::palette(ui);
                egui::Frame::new()
                    .fill(p.surface_raised)
                    .corner_radius(peltit_ui_kit::CARD_RADIUS)
                    .inner_margin(16)
                    .show(ui, |ui| {
                        ui.set_width(HINT_WIDTH - 32.0);
                        let number = tr.tr_args(
                            "tour-step",
                            &[
                                ("step", &(at + 1).to_string()),
                                ("steps", &course.steps().len().to_string()),
                            ],
                        );
                        controls::hint(ui, &number);
                        controls::heading(ui, &tr.tr(texts.0), 16.0);
                        ui.label(tr.tr(texts.1));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let pause = Button::new(tr.tr("tour-pause")).kind(Kind::Ghost);
                            if ui.add(pause).clicked() {
                                ask = Some(Ask::Pause);
                            }
                            let back = Button::new(tr.tr("tour-back"));
                            if ui.add_enabled(at > 0, back).clicked() {
                                ask = Some(Ask::Back);
                            }
                            let next = if last {
                                tr.tr("tour-finish")
                            } else {
                                tr.tr("tour-skip")
                            };
                            if ui.add(Button::new(next)).clicked() {
                                ask = Some(Ask::Next);
                            }
                        });
                    });
                let rect = ui.min_rect();
                let tip = match toward {
                    t if t == Vec2::LEFT => egui::pos2(rect.left() - 8.0, arrow_y(rect, target)),
                    t if t == Vec2::RIGHT => egui::pos2(rect.right() + 8.0, arrow_y(rect, target)),
                    t if t == Vec2::UP => egui::pos2(arrow_x(rect, target), rect.top() - 8.0),
                    _ => egui::pos2(arrow_x(rect, target), rect.bottom() + 8.0),
                };
                // The arrow is outside the area of the hint.
                let painter = ui.painter().with_clip_rect(screen);
                controls::pointer(&painter, &p, tip, toward);
            });
        let size = shown.response.rect.size();
        if let Some(tour) = &mut self.tour
            && (tour.hint - size).length() > 0.5
        {
            tour.hint = size;
            ctx.request_repaint();
        }
        match ask {
            Some(Ask::Back) => self.enter_step(course, at.saturating_sub(1), true),
            Some(Ask::Next) => self.enter_step(course, at + 1, true),
            Some(Ask::Pause) => {
                self.end_tour();
                let text = self.tr.tr("tour-paused");
                self.say(crate::journal::Level::Info, text);
            }
            None => {}
        }
    }
}

/// The side of the maps that the rehearsed answer proposes.
const LARGER: u32 = 2048;

impl PeltItApp {
    /// The model and the conversation as `step` finds them.
    fn rehearse(&mut self, render: Option<eframe::egui_wgpu::RenderState>, step: usize) -> Asset {
        let mut asset = sample::baked(render, 0);
        let now = asset.history.now();
        let mut bakes = now.nodes().iter();
        let bake = bakes.find(|n| matches!(n.op, peltit_project::Op::Bake { .. }));
        let bake = bake.map_or(0, |n| n.id);
        if step >= 3 {
            asset.change_bake(|b| b.size = LARGER);
        }
        self.assistant.stop();
        self.assistant.setup_open = step >= 4;
        self.assistant.rehearse(crate::assistant::Rehearsal {
            bake,
            size: LARGER,
            done: self.tr.tr("tour-chat-done"),
        });
        asset
    }
}

fn arrow_y(hint: Rect, target: Rect) -> f32 {
    let (low, high) = (hint.top() + 20.0, hint.bottom() - 20.0);
    target.center().y.clamp(low.min(high), high)
}

fn arrow_x(hint: Rect, target: Rect) -> f32 {
    let (low, high) = (hint.left() + 20.0, hint.right() - 20.0);
    target.center().x.clamp(low.min(high), high)
}

/// Dims everything around `lit` with four areas, which also take the clicks
/// meant for what is under them. The lit thing itself stays free.
fn dim(ctx: &egui::Context, id: egui::Id, order: egui::Order, screen: Rect, lit: Rect) {
    let t = ctx.animate_bool_with_time(id.with("dim"), true, ctx.global_style().animation_time);
    let lit = lit.intersect(screen);
    let sides = [
        Rect::from_min_max(screen.min, egui::pos2(screen.right(), lit.top())),
        Rect::from_min_max(egui::pos2(screen.left(), lit.bottom()), screen.max),
        Rect::from_min_max(
            egui::pos2(screen.left(), lit.top()),
            egui::pos2(lit.left(), lit.bottom()),
        ),
        Rect::from_min_max(
            egui::pos2(lit.right(), lit.top()),
            egui::pos2(screen.right(), lit.bottom()),
        ),
    ];
    for (i, side) in sides.into_iter().enumerate() {
        if side.width() < 0.5 || side.height() < 0.5 {
            continue;
        }
        egui::Area::new(id.with(("side", i)))
            .order(order)
            .fixed_pos(side.min)
            .constrain(false)
            .show(ctx, |ui| {
                ui.allocate_exact_size(side.size(), egui::Sense::click_and_drag());
                controls::shade(&ui.painter().with_clip_rect(screen), side, t);
            });
    }
    egui::Area::new(id.with("ring"))
        .order(order)
        .fixed_pos(lit.min)
        .constrain(false)
        .interactable(false)
        .show(ctx, |ui| {
            let p = controls::palette(ui);
            controls::spotlight(&ui.painter().with_clip_rect(screen), &p, lit, t);
        });
}

/// Where a hint of `size` fits next to `target`, and which way its arrow
/// points. `menu`: the target opens a menu below itself, keep that free.
fn beside(screen: Rect, target: Rect, size: Vec2, menu: bool) -> (egui::Pos2, Vec2) {
    const GAP: f32 = 18.0;
    let room = screen.shrink(12.0);
    let keep = |corner: egui::Pos2| {
        egui::pos2(
            corner.x.min(room.right() - size.x).max(room.left()),
            corner.y.min(room.bottom() - size.y).max(room.top()),
        )
    };
    let middle = target.center() - size / 2.0;
    if target.right() + GAP + size.x <= room.right() {
        (keep(egui::pos2(target.right() + GAP, middle.y)), Vec2::LEFT)
    } else if !menu && target.bottom() + GAP + size.y <= room.bottom() {
        (keep(egui::pos2(middle.x, target.bottom() + GAP)), Vec2::UP)
    } else if target.left() - GAP - size.x >= room.left() {
        let x = target.left() - GAP - size.x;
        (keep(egui::pos2(x, middle.y)), Vec2::RIGHT)
    } else {
        let y = target.top() - GAP - size.y;
        (keep(egui::pos2(middle.x, y)), Vec2::DOWN)
    }
}

/// Where `target` was when last drawn, for the tests between frames.
#[cfg(test)]
pub fn last_place(ctx: &egui::Context, target: Target) -> Option<Rect> {
    ctx.data(|d| d.get_temp::<(Rect, u64)>(slot(target)))
        .map(|(rect, _)| rect)
}

#[cfg(test)]
impl Tour {
    pub fn target(&self) -> Option<Target> {
        self.course.steps().get(self.step).map(|s| s.target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hint_stays_on_the_screen_and_off_the_target() {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(960.0, 600.0));
        let size = vec2(300.0, 180.0);
        for target in [
            Rect::from_min_size(egui::pos2(8.0, 60.0), vec2(170.0, 36.0)),
            Rect::from_min_size(egui::pos2(820.0, 10.0), vec2(120.0, 34.0)),
            Rect::from_min_size(egui::pos2(220.0, 90.0), vec2(720.0, 250.0)),
            Rect::from_min_size(egui::pos2(700.0, 560.0), vec2(240.0, 34.0)),
        ] {
            let (corner, _) = beside(screen, target, size, false);
            let hint = Rect::from_min_size(corner, size);
            assert!(screen.contains_rect(hint), "{target:?} {hint:?}");
            assert!(!hint.intersects(target), "{target:?} {hint:?}");
        }
    }
}
