// SPDX-License-Identifier: Apache-2.0

//! The page of the recipes: pipelines that are ready to be used, those of
//! the program and those of the user.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Ui};
use peltit_i18n::Localizer;
use peltit_project::{Op, Project, RECIPE, Recipe, Slot};
use peltit_ui_kit::Icon;
use peltit_ui_kit::controls::{self, Button, DialogAnswer, Kind};

use crate::asset::{Ask, slot_key};
use crate::journal::Level;
use crate::parameters::row;
use crate::runs::News;
use crate::{Page, PeltItApp, nodes, pages};

/// Tells recipes apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Id {
    Builtin(&'static str),
    Own(PathBuf),
}

#[derive(Clone)]
pub struct Entry {
    pub key: Id,
    pub recipe: Recipe,
}

impl Entry {
    pub fn name(&self, tr: &Localizer) -> String {
        match self.key {
            Id::Builtin("unreal") => tr.tr("recipe-unreal"),
            Id::Builtin("unity-urp") => tr.tr("recipe-unity-urp"),
            Id::Builtin("unity-hdrp") => tr.tr("recipe-unity-hdrp"),
            Id::Builtin("godot") => tr.tr("recipe-godot"),
            Id::Builtin("from-high") => tr.tr("recipe-from-high"),
            _ if self.recipe.name.is_empty() => tr.tr("project-unnamed"),
            _ => self.recipe.name.clone(),
        }
    }

    fn about(&self, tr: &Localizer) -> String {
        match self.key {
            Id::Builtin("from-high") => tr.tr("recipe-from-high-about"),
            Id::Builtin(_) => tr.tr("recipe-engine-about"),
            Id::Own(_) => self.recipe.about.clone(),
        }
    }
}

enum Dialog {
    Keep {
        name: String,
        about: String,
        project: Box<Project>,
        /// Models that stay the same for every asset.
        same: Vec<(Slot, bool)>,
    },
    Edit {
        file: PathBuf,
        recipe: Recipe,
    },
    Delete(PathBuf, String),
}

pub struct Recipes {
    pub entries: Vec<Entry>,
    /// Files that could not be read, and why.
    bad: Vec<(PathBuf, String)>,
    dialog: Option<Dialog>,
    /// The one that is saved to a file of its own.
    out: Option<Recipe>,
    /// The folder is to be read.
    stale: bool,
}

impl Default for Recipes {
    fn default() -> Self {
        Self {
            entries: builtin(),
            bad: Vec::new(),
            dialog: None,
            out: None,
            stale: true,
        }
    }
}

fn builtin() -> Vec<Entry> {
    let all = peltit_work::recipes::known().into_iter();
    all.map(|(key, recipe)| Entry {
        key: Id::Builtin(key),
        recipe,
    })
    .collect()
}

/// A name for a file that no other recipe has.
fn free(folder: &Path, name: &str) -> PathBuf {
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    let plain = match plain.trim() {
        "" => "recipe",
        plain => plain,
    };
    let numbered = (2..).map(|i| format!("{plain} {i}"));
    std::iter::once(plain.to_owned())
        .chain(numbered)
        .map(|n| folder.join(format!("{n}.{RECIPE}")))
        .find(|f| !f.exists())
        .unwrap_or_else(|| folder.join(format!("{plain}.{RECIPE}")))
}

impl Recipes {
    /// Asks for a name to keep `project` under.
    pub fn keep(&mut self, project: &Project) {
        let models = [Slot::High, Slot::Decals].into_iter();
        let same = models.filter(|s| project.source(*s).is_some());
        self.dialog = Some(Dialog::Keep {
            name: String::new(),
            about: String::new(),
            project: Box::new(project.clone()),
            same: same.map(|s| (s, false)).collect(),
        });
    }

    pub fn listed(&mut self, list: Vec<(PathBuf, Result<Recipe, String>)>) {
        self.entries = builtin();
        self.bad.clear();
        for (file, recipe) in list {
            match recipe {
                Ok(recipe) => self.entries.push(Entry {
                    key: Id::Own(file),
                    recipe,
                }),
                Err(e) => self.bad.push((file, e)),
            }
        }
    }
}

enum Act {
    Apply(Recipe),
    Many(Entry),
    Edit(PathBuf, Recipe),
    Copy(Recipe),
    Export(Recipe),
    Delete(PathBuf, String),
}

impl PeltItApp {
    fn recipes_folder(&self) -> Option<PathBuf> {
        self.paths.as_ref().map(|p| p.recipes_dir())
    }

    pub(crate) fn tend_recipes(&mut self, ctx: &egui::Context) {
        let wanted = matches!(self.page, Page::Recipes | Page::Batch);
        if !self.recipes.stale || !wanted {
            return;
        }
        self.recipes.stale = false;
        if let Some(folder) = self.recipes_folder() {
            self.runs.aside(ctx, move || {
                let all = Recipe::list(&folder).into_iter();
                let text = |e: peltit_project::Error| e.to_string();
                News::Recipes(all.map(|(f, r)| (f, r.map_err(text))).collect())
            });
        }
    }

    /// Writes a recipe aside. `own`: it is one of the library.
    fn write_recipe(&self, ctx: &egui::Context, file: PathBuf, recipe: Recipe, own: bool) {
        self.runs.aside(ctx, move || {
            if let Some(folder) = file.parent().filter(|_| own) {
                // If this fails, so does the writing.
                let _ = std::fs::create_dir_all(folder);
            }
            let done = recipe.save(&file).map_err(|e| e.to_string());
            News::Kept(done.map(|()| (recipe.name, own)))
        });
    }

    pub(crate) fn recipe_kept(
        &mut self,
        ctx: &egui::Context,
        result: Result<(String, bool), String>,
    ) {
        match result {
            Ok((name, own)) => {
                self.recipes.stale |= own;
                let text = self.tr.tr_args("recipe-kept", &[("name", &name)]);
                self.say(Level::Info, text);
                ctx.request_repaint();
            }
            Err(reason) => {
                let text = self.tr.tr_args("write-failed", &[("reason", &reason)]);
                self.note(crate::journal::Event::WriteFailed { reason });
                self.say(Level::Error, text);
            }
        }
    }

    pub(crate) fn recipe_picked(&mut self, ctx: &egui::Context, files: Vec<PathBuf>, ask: Ask) {
        match ask {
            Ask::RecipeAs => {
                let file = files.into_iter().next();
                if let (Some(file), Some(recipe)) = (file, self.recipes.out.take()) {
                    self.write_recipe(ctx, file, recipe, false);
                }
            }
            Ask::RecipeFiles => self.take_recipes(ctx, files),
            _ => {}
        }
    }

    /// Takes recipes into the library.
    pub(crate) fn take_recipes(&mut self, ctx: &egui::Context, files: Vec<PathBuf>) {
        let Some(folder) = self.recipes_folder() else {
            return;
        };
        for file in files {
            let folder = folder.clone();
            self.runs.aside(ctx, move || {
                let done = Recipe::load(&file).map_err(|e| e.to_string());
                let done = done.and_then(|recipe| {
                    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
                    let to = free(&folder, &recipe.name);
                    recipe.save(&to).map_err(|e| e.to_string())?;
                    Ok((recipe.name, true))
                });
                News::Kept(done)
            });
        }
        self.page = Page::Recipes;
    }

    /// The name for the dialog of the system.
    pub(crate) fn recipe_name(&self) -> String {
        let name = self.recipes.out.as_ref().map(|r| r.name.as_str());
        let file = free(Path::new(""), name.unwrap_or_default());
        file.to_string_lossy().into_owned()
    }

    pub(crate) fn recipes_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let library = self.recipes_folder();
        pages::header_with(ui, &self.tr.tr("page-recipes"), |ui| {
            let some = !self.asset.history.now().nodes().is_empty();
            let keep = Button::new(self.tr.tr("recipe-keep"))
                .icon(Icon::PLUS)
                .kind(Kind::Primary);
            if ui.add_enabled(some && library.is_some(), keep).clicked() {
                self.recipes.keep(self.asset.history.now());
            }
            let import = Button::new(self.tr.tr("shelf-import")).icon(Icon::IMPORT);
            if ui.add_enabled(library.is_some(), import).clicked() {
                self.asset.ask = Some(Ask::RecipeFiles);
            }
        });
        let mut act = None;
        pages::column(ui, |ui| {
            let tr = &self.tr;
            controls::hint(ui, &tr.tr("recipes-hint"));
            for (file, reason) in &self.recipes.bad {
                let name = crate::asset::file_name(file);
                let args = [("file", name.as_str()), ("reason", reason.as_str())];
                let text = egui::RichText::new(tr.tr_args("model-failed", &args));
                let tone = controls::palette(ui).danger;
                ui.add(egui::Label::new(text.size(13.0).color(tone)).wrap());
            }
            let own = |e: &&Entry| matches!(e.key, Id::Own(_));
            if self.recipes.entries.iter().any(|e| own(&e)) {
                controls::heading(ui, &tr.tr("recipes-own"), 15.0);
                for entry in self.recipes.entries.iter().filter(own) {
                    act = card(ui, entry, tr).or(act.take());
                }
            }
            controls::heading(ui, &tr.tr("recipes-ready"), 15.0);
            for entry in self.recipes.entries.iter().filter(|e| !own(e)) {
                act = card(ui, entry, tr).or(act.take());
            }
        });
        match act {
            None => {}
            Some(Act::Apply(recipe)) => self.apply_recipe(&ctx, recipe),
            Some(Act::Many(entry)) => {
                self.batch.recipe = Some(entry);
                self.page = Page::Batch;
            }
            Some(Act::Edit(file, recipe)) => {
                self.recipes.dialog = Some(Dialog::Edit { file, recipe });
            }
            Some(Act::Copy(mut recipe)) => {
                if let Some(folder) = library {
                    recipe.name = self.tr.tr_args("recipe-copy-of", &[("name", &recipe.name)]);
                    let file = free(&folder, &recipe.name);
                    self.write_recipe(&ctx, file, recipe, true);
                }
            }
            Some(Act::Export(recipe)) => {
                self.recipes.out = Some(recipe);
                self.asset.ask = Some(Ask::RecipeAs);
            }
            Some(Act::Delete(file, name)) => {
                self.recipes.dialog = Some(Dialog::Delete(file, name));
            }
        }
    }

    /// Puts the steps of a recipe in place of those of the project; its
    /// models stay. One undo brings the old ones back.
    pub(crate) fn apply_recipe(&mut self, ctx: &egui::Context, recipe: Recipe) {
        let graph = recipe.project.filled(self.asset.history.now());
        self.asset.history.change(|p| *p = graph);
        self.asset.sync(ctx);
        self.pipeline.renew();
        self.page = Page::Pipeline;
        let text = self.tr.tr("recipe-applied");
        self.say(Level::Info, text);
    }

    pub(crate) fn recipe_dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.recipes.dialog.take() else {
            return;
        };
        let tr = &self.tr;
        let (mut yes, mut no) = (false, false);
        let title = match &dialog {
            Dialog::Keep { .. } => tr.tr("recipe-keep"),
            Dialog::Edit { .. } => tr.tr("recipe-edit"),
            Dialog::Delete(..) => tr.tr("recipe-delete-title"),
        };
        let deletes = matches!(dialog, Dialog::Delete(..));
        let named = match &dialog {
            Dialog::Keep { name, .. } => !name.trim().is_empty(),
            Dialog::Edit { recipe, .. } => !recipe.name.trim().is_empty(),
            Dialog::Delete(..) => true,
        };
        let answer = controls::dialog(
            ctx,
            "recipe",
            &title,
            &tr.tr("dialog-close"),
            controls::DIALOG,
            |ui| match &mut dialog {
                Dialog::Keep {
                    name, about, same, ..
                } => {
                    words(ui, name, about, tr);
                    if !same.is_empty() {
                        controls::hint(ui, &tr.tr("recipe-same"));
                    }
                    for (slot, on) in same {
                        controls::toggle(ui, on, &tr.tr(slot_key(*slot)));
                    }
                }
                Dialog::Edit { recipe, .. } => {
                    words(ui, &mut recipe.name, &mut recipe.about, tr);
                }
                Dialog::Delete(_, name) => {
                    ui.label(tr.tr_args("recipe-delete-text", &[("name", name)]));
                }
            },
            |ui| {
                let button = if deletes {
                    Button::new(tr.tr("shelf-delete")).kind(Kind::Danger)
                } else {
                    Button::new(tr.tr("shelf-save")).kind(Kind::Primary)
                };
                yes = ui.add_enabled(named, button).clicked();
                let cancel = Button::new(tr.tr("dialog-cancel")).kind(Kind::Ghost);
                no = ui.add(cancel).clicked();
            },
        );
        if !yes {
            if !no && answer == DialogAnswer::Open {
                self.recipes.dialog = Some(dialog);
            }
            return;
        }
        match dialog {
            Dialog::Keep {
                name,
                about,
                project,
                same,
            } => {
                let same: Vec<Slot> = same.into_iter().filter(|s| s.1).map(|s| s.0).collect();
                let mut recipe = Recipe::new(&name, &project, &same);
                recipe.about = about;
                if let Some(folder) = self.recipes_folder() {
                    self.write_recipe(ctx, free(&folder, &recipe.name), recipe, true);
                }
            }
            Dialog::Edit { file, recipe } => self.write_recipe(ctx, file, recipe, true),
            Dialog::Delete(file, _) => {
                if let Err(e) = std::fs::remove_file(file) {
                    self.recipe_kept(ctx, Err(e.to_string()));
                }
                self.recipes.stale = true;
            }
        }
    }
}

/// The name of a recipe and what it is for.
fn words(ui: &mut Ui, name: &mut String, about: &mut String, tr: &Localizer) {
    let label = controls::hint(ui, &tr.tr("shelf-name")).id;
    let edit = egui::TextEdit::singleline(name)
        .char_limit(200)
        .desired_width(f32::INFINITY);
    ui.add(edit).labelled_by(label);
    let label = controls::hint(ui, &tr.tr("recipe-about")).id;
    let edit = egui::TextEdit::multiline(about)
        .char_limit(4000)
        .desired_rows(3)
        .desired_width(f32::INFINITY);
    ui.add(edit).labelled_by(label);
}

fn card(ui: &mut Ui, entry: &Entry, tr: &Localizer) -> Option<Act> {
    let mut act = None;
    let name = entry.name(tr);
    controls::card(ui, &name, |ui| {
        let about = entry.about(tr);
        if !about.is_empty() {
            controls::hint(ui, &about);
        }
        let steps = entry.recipe.project.nodes().iter();
        let steps = steps.filter(|n| !matches!(n.op, Op::Model { .. } | Op::Join));
        let steps: Vec<String> = steps.map(|n| nodes::name(&n.op, tr)).collect();
        ui.add(egui::Label::new(egui::RichText::new(steps.join(" → ")).size(13.0)).wrap());
        let slots = Slot::ALL.into_iter().filter(|s| entry.recipe.asks(*s));
        let slots: Vec<String> = slots.map(|s| tr.tr(slot_key(s))).collect();
        if !slots.is_empty() {
            let slots = slots.join(", ");
            controls::hint(ui, &tr.tr_args("recipe-asks", &[("slots", &slots)]));
        }
        row(ui, |ui| {
            // Several cards have the same words on their buttons.
            let button = |ui: &mut Ui, text: String, icon, kind| {
                let r = ui.add(Button::new(&*text).icon(icon).kind(kind));
                let full = format!("{text}: {name}");
                ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(full));
                r
            };
            let recipe = || Recipe {
                name: name.clone(),
                ..entry.recipe.clone()
            };
            if button(ui, tr.tr("recipe-apply"), Icon::FLOW, Kind::Primary)
                .on_hover_text(tr.tr("recipe-apply-hint"))
                .clicked()
            {
                act = Some(Act::Apply(recipe()));
            }
            if button(ui, tr.tr("recipe-many"), Icon::BATCH, Kind::Plain).clicked() {
                act = Some(Act::Many(entry.clone()));
            }
            let more = button(ui, tr.tr("recipe-more"), Icon::DOTS, Kind::Ghost);
            egui::Popup::menu(&more).show(|ui| {
                ui.set_width(230.0);
                if let Id::Own(file) = &entry.key {
                    let text = tr.tr("recipe-edit");
                    if controls::menu_action(ui, Icon::RECIPE, &text, "").clicked() {
                        act = Some(Act::Edit(file.clone(), recipe()));
                    }
                }
                let text = tr.tr("recipe-copy");
                if controls::menu_action(ui, Icon::PLUS, &text, "").clicked() {
                    act = Some(Act::Copy(recipe()));
                }
                let text = tr.tr("shelf-export");
                if controls::menu_action(ui, Icon::EXPORT, &text, "").clicked() {
                    act = Some(Act::Export(recipe()));
                }
                if let Id::Own(file) = &entry.key {
                    let text = tr.tr("shelf-delete");
                    if controls::menu_action(ui, Icon::TRASH, &text, "").clicked() {
                        act = Some(Act::Delete(file.clone(), name.clone()));
                    }
                }
            });
        });
    });
    act
}

/// Whether `path` is a recipe, by its name.
pub fn is_recipe(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(RECIPE))
}
