// SPDX-License-Identifier: Apache-2.0

//! The tools themselves.

use std::path::{Path, PathBuf};
use std::sync::{MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use peltit_ai::catalog;
use peltit_ai::chat::Spec;
use peltit_ai::{Enlarge, Holds, Quality};
use peltit_help::Lang;
use peltit_mesh::Format;
use peltit_project::{Op, Project, RECIPE, Recipe, Slot};
use peltit_work::run::{Fault, Options, Outcome, Runner, Task, outputs, tasks_of};
use peltit_work::{enlarge, tell};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::access::Access;
use crate::edit::{self, Change, apply, shown};
use crate::{Call, Refusal, Tools};

/// The most files of a list.
const MANY: usize = 400;

fn text(about: &str) -> Value {
    json!({ "type": "string", "description": about })
}

fn flag(about: &str) -> Value {
    json!({ "type": "boolean", "description": about })
}

fn texts(about: &str) -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "description": about })
}

fn spec(name: &str, description: &str, fields: Value, required: &[&str]) -> Spec {
    Spec {
        name: name.to_owned(),
        description: description.to_owned(),
        schema: json!({
            "type": "object",
            "properties": fields,
            "required": required,
            "additionalProperties": false,
        }),
    }
}

pub fn specs(window: bool) -> Vec<Spec> {
    let project = if window {
        "A .peltit project file; without it, the project that is open in the window"
    } else {
        "The .peltit project file"
    };
    let needs: &[&str] = if window { &[] } else { &["project"] };
    let mut all = vec![
        spec(
            "status",
            "Tells which folders and actions are allowed and which neural networks are installed.",
            json!({}),
            &[],
        ),
        spec(
            "list_files",
            "Lists the models, images, projects and recipes of a folder.",
            json!({ "folder": text("Absolute path"), "deep": flag("The folders in it too") }),
            &["folder"],
        ),
        spec(
            "file_info",
            "Tells what is in models (triangles, parts, UV, materials, faults) and images (size, channels).",
            json!({ "files": texts("Absolute paths") }),
            &["files"],
        ),
        spec(
            "list_library",
            "Lists the recipes, the presets of game engines and the materials, by the names that other tools take.",
            json!({}),
            &[],
        ),
        spec(
            "pipeline_guide",
            "Tells which nodes a pipeline can have, with their settings and usual values. Read it before edit_pipeline.",
            json!({}),
            &[],
        ),
        spec(
            "read_project",
            "Reads a project: the nodes of its pipeline, how they are joined, and in the window what the last bake has found.",
            json!({ "project": text(project) }),
            needs,
        ),
        spec(
            "edit_pipeline",
            if window {
                "Changes the pipeline. For the open project the user sees the change first and accepts or declines it. Put all changes of one idea into one call."
            } else {
                "Changes the pipeline of a project file, or makes a new one. Put all changes of one idea into one call."
            },
            json!({
                "project": text(project),
                "save_as": text("Write the result to this .peltit file instead"),
                "changes": {
                    "type": "array",
                    "description": "Made in order, all or none. {\"do\":\"add\",\"op\":\"bake\",\"values\":{\"size\":2048},\"after\":[1,\"uv\"],\"as\":\"b\"} adds a node behind others and names it for this call; {\"do\":\"set\",\"node\":3,\"values\":{\"rays\":128}} changes settings; {\"do\":\"remove\",\"node\":3}; {\"do\":\"join\",\"from\":3,\"to\":4,\"no\":false}; {\"do\":\"part\",\"from\":3,\"to\":4}",
                    "items": {
                        "type": "object",
                        "properties": {
                            "do": { "type": "string", "enum": ["add", "set", "remove", "join", "part"] },
                        },
                        "required": ["do"],
                    },
                },
            }),
            if window {
                &["changes"]
            } else {
                &["project", "changes"]
            },
        ),
        spec(
            "run_pipeline",
            "Runs a project or a recipe and writes its files. Tells for each asset what every node did and what the bake has found. A bake of 4K maps takes seconds to minutes.",
            json!({
                "project": text(project),
                "recipe": text("Instead of a project: the name of a recipe, or a .peltrecipe file"),
                "models": texts("Models, or folders with models, to run it for; name_low and name_high go together"),
                "folder": text("Where the files go, whatever the pipeline says"),
                "replace": flag("Replace files that are in the way; only if the user allows it"),
                "draft": flag("Fast and small, to check the result"),
            }),
            &[],
        ),
        spec(
            "enlarge_images",
            "Makes textures 2 or 4 times larger with a neural network, beside them or in a folder.",
            json!({
                "files": texts("Absolute paths"),
                "folder": text("Where the results go; without it, beside each file"),
                "times": { "type": "integer", "enum": [2, 4] },
                "fine": flag("With the slower model, which draws finer"),
                "normals": flag("The images are normal maps"),
                "seamless": flag("The images repeat"),
                "replace": flag("Replace files that are in the way; only if the user allows it"),
            }),
            &["files"],
        ),
        spec(
            "save_recipe",
            "Keeps the pipeline of a project in the library, to be used for other models.",
            json!({
                "project": text(project),
                "name": text("A short name"),
                "about": text("What it is for"),
            }),
            if window {
                &["name"]
            } else {
                &["project", "name"]
            },
        ),
        spec(
            "delete_recipe",
            "Deletes a recipe of the user from the library, if the user allows deleting.",
            json!({ "name": text("Its exact name") }),
            &["name"],
        ),
        spec(
            "install_network",
            "Downloads a neural network, if the user allows downloads. The ids, sizes and licences are in status.",
            json!({ "id": text("The id from status") }),
            &["id"],
        ),
        spec(
            "search_help",
            "Searches the help of PeltIt; use it for questions on how to do something in the program.",
            json!({ "query": text("A few words, in the language of the user") }),
            &["query"],
        ),
    ];
    all.shrink_to_fit();
    all
}

fn read<T: DeserializeOwned>(arguments: &Value) -> Result<T, Refusal> {
    peltit_project::from_value(arguments)
        .map_err(|e| Refusal::new("arguments", format!("the arguments make no sense: {e}")))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

pub fn call(
    tools: &Tools,
    name: &str,
    arguments: &Value,
    call: &Call<'_>,
) -> Result<Value, Refusal> {
    let agents = (tools.agents)();
    let access = Access {
        agents: &agents,
        library: vec![tools.paths.materials_dir(), tools.paths.recipes_dir()],
    };
    let own = Own {
        tools,
        access,
        call,
    };
    match name {
        "status" => read(arguments).map(|Nothing {}| own.status()),
        "list_files" => own.list(read(arguments)?),
        "file_info" => own.info(&read::<Files>(arguments)?.files),
        "list_library" => read(arguments).map(|Nothing {}| own.library()),
        "pipeline_guide" => read(arguments).map(|Nothing {}| guide()),
        "read_project" => own.project(read(arguments)?),
        "edit_pipeline" => own.edit(read(arguments)?),
        "run_pipeline" => own.run(read(arguments)?),
        "enlarge_images" => own.enlarge(read(arguments)?),
        "save_recipe" => own.keep(read(arguments)?),
        "delete_recipe" => own.delete(&read::<Named>(arguments)?.name),
        "install_network" => own.install(&read::<Id>(arguments)?.id),
        "search_help" => Ok(Own::help(&read::<Query>(arguments)?.query)),
        _ => Err(Refusal::new(
            "unknown",
            format!("there is no tool called {name}"),
        )),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Files {
    files: Vec<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    query: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    folder: PathBuf,
    #[serde(default)]
    deep: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Which {
    project: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    #[serde(default)]
    project: Option<PathBuf>,
    #[serde(default)]
    save_as: Option<PathBuf>,
    changes: Vec<Change>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Run {
    project: Option<PathBuf>,
    recipe: Option<String>,
    models: Vec<PathBuf>,
    folder: Option<PathBuf>,
    replace: bool,
    draft: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Larger {
    files: Vec<PathBuf>,
    #[serde(default)]
    folder: Option<PathBuf>,
    #[serde(default)]
    times: Option<u32>,
    #[serde(default)]
    fine: bool,
    #[serde(default)]
    normals: bool,
    #[serde(default)]
    seamless: bool,
    #[serde(default)]
    replace: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Keep {
    #[serde(default)]
    project: Option<PathBuf>,
    name: String,
    #[serde(default)]
    about: String,
}

fn guide() -> Value {
    let kinds = edit::kinds();
    let nodes = kinds.iter().map(|(op, about)| {
        let mut values = edit::usual(op);
        if let Some(fields) = values.as_object_mut() {
            fields.remove("op");
        }
        json!({ "op": tell::op_name(op), "about": about, "values": values })
    });
    json!({
        "order": "model or files, repair, reduce, unwrap, levels, bake, retry, enlarge, material, export or maps",
        "lengths": "metres; null means that PeltIt finds the value",
        "nodes": nodes.collect::<Vec<_>>(),
    })
}

/// How a bake can be mended, for the model to choose from.
const ADVICE: &str = "missed: rays found no High-Poly there; raise reach or repair the pair. far: the hits are at the end of the reach, details may be cut off. no_high_poly_of_that_name: the names do not match; set matching to all or rename";

struct Own<'a> {
    tools: &'a Tools,
    access: Access<'a>,
    call: &'a Call<'a>,
}

/// Programs are installed by the user alone.
fn for_agents(item: &catalog::Item) -> bool {
    item.is_offered() && item.kind != catalog::Kind::Program
}

fn is_project(path: &Path) -> Result<(), Refusal> {
    let end = path.extension().unwrap_or_default();
    if end.eq_ignore_ascii_case("peltit") {
        Ok(())
    } else {
        let text = format!("{} is not a .peltit file", path.display());
        Err(Refusal::new("arguments", text))
    }
}

impl Own<'_> {
    fn status(&self) -> Value {
        let agents = self.access.agents;
        let store = &self.tools.ai.store;
        let networks = catalog::ITEMS.iter().filter(|i| for_agents(i));
        let networks = networks.map(|i| {
            json!({
                "id": i.id, "name": i.name, "license": i.license,
                "megabytes": i.bytes() / 1_000_000, "installed": store.has(i.id),
            })
        });
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "folders": agents.folders,
            "may_replace_files": agents.overwrite,
            "may_delete": agents.delete,
            "may_download": agents.download,
            "networks": networks.collect::<Vec<_>>(),
        })
    }

    fn list(&self, args: List) -> Result<Value, Refusal> {
        self.access.read(&args.folder)?;
        let mut left = vec![args.folder.clone()];
        let (mut files, mut folders) = (Vec::new(), Vec::new());
        let mut more = false;
        while let Some(folder) = left.pop() {
            if !(self.call.go_on)() {
                return Err(Refusal::cancelled());
            }
            let list = match std::fs::read_dir(&folder) {
                Ok(list) => list,
                Err(e) if folder == args.folder => return Err(Refusal::failed(e)),
                Err(_) => continue,
            };
            let mut entries: Vec<_> = list.flatten().collect();
            entries.sort_by_key(std::fs::DirEntry::path);
            for entry in entries {
                let path = entry.path();
                // A link may lead out of what is open.
                let Ok(about) = entry.metadata().and_then(|_| entry.file_type()) else {
                    continue;
                };
                if about.is_dir() {
                    folders.push(path.clone());
                    if args.deep {
                        left.push(path);
                    }
                    continue;
                }
                let Some(kind) = about.is_file().then(|| kind_of(&path)).flatten() else {
                    continue;
                };
                if files.len() == MANY {
                    more = true;
                    left.clear();
                    break;
                }
                let bytes = entry.metadata().map(|m| m.len()).unwrap_or_default();
                files.push(json!({ "path": path, "kind": kind, "bytes": bytes }));
            }
        }
        folders.truncate(MANY);
        Ok(json!({ "files": files, "folders": folders, "there_are_more": more }))
    }

    fn info(&self, files: &[PathBuf]) -> Result<Value, Refusal> {
        for file in files {
            self.access.read(file)?;
        }
        let mut out = Vec::new();
        for file in files.iter().take(MANY) {
            if !(self.call.go_on)() {
                return Err(Refusal::cancelled());
            }
            let about = if Format::of(file).is_some() {
                tell::model(file, self.call.go_on)
            } else {
                peltit_texture::Image::read(file)
                    .map(
                        |i| json!({ "width": i.width, "height": i.height, "channels": i.channels }),
                    )
                    .map_err(|e| e.to_string())
            };
            let mut about = about.unwrap_or_else(|e| json!({ "error": e }));
            about["file"] = json!(file);
            out.push(about);
        }
        Ok(json!({ "files": out }))
    }

    fn library(&self) -> Value {
        let shelves = self.tools.shelves();
        let recipes = shelves.recipes().into_iter().map(|(file, r)| {
            let asks = Slot::ALL.into_iter().filter(|s| r.asks(*s));
            json!({
                "name": r.name, "about": r.about, "of_the_user": file.is_some(),
                "needs_models": asks.collect::<Vec<_>>(),
            })
        });
        let names = |all: Vec<String>| json!(all);
        json!({
            "recipes": recipes.collect::<Vec<_>>(),
            "engine_presets": names(shelves.presets().into_iter().map(|p| p.0).collect()),
            "materials": names(shelves.materials().into_iter().map(|p| p.0).collect()),
        })
    }

    /// The project of a file, or the open one.
    fn graph(&self, file: Option<&Path>) -> Result<Project, Refusal> {
        if let Some(file) = file {
            is_project(file)?;
            self.access.read(file)?;
            let loaded = peltit_project::load(file);
            return Ok(loaded.map_err(Refusal::failed)?.project);
        }
        match &self.tools.host {
            Some(host) => Ok(host.open().graph),
            None => Err(Refusal::new("arguments", "name the project file")),
        }
    }

    fn project(&self, args: Which) -> Result<Value, Refusal> {
        let mut out = shown(&self.graph(args.project.as_deref())?);
        if let (None, Some(host)) = (&args.project, &self.tools.host) {
            let open = host.open();
            out["file"] = json!(open.file);
            out["last_bake"] = json!(open.bake);
            if open.bake.is_some() {
                out["about_the_bake"] = json!(ADVICE);
            }
        }
        Ok(out)
    }

    fn edit(&self, args: Edit) -> Result<Value, Refusal> {
        if args.changes.is_empty() {
            return Err(Refusal::new("arguments", "there are no changes"));
        }
        let target = args.save_as.as_ref().or(args.project.as_ref());
        if let Some(file) = target {
            is_project(file)?;
            self.access.write(file)?;
        }
        let new = args.project.as_ref().filter(|p| !p.exists());
        let old = match new {
            Some(_) => Project::default(),
            None => self.graph(args.project.as_deref())?,
        };
        let graph = apply(&old, &args.changes, &self.tools.shelves())?;
        // What an agent writes into a project is read by the user later.
        let before = peltit_project::paths(&old);
        let named = peltit_project::paths(&graph);
        for path in named.iter().filter(|p| !before.contains(p)) {
            self.access.read(path)?;
        }
        if graph == old {
            return Ok(json!({ "changed": false, "project": shown(&graph) }));
        }
        match (target, &self.tools.host) {
            (Some(file), _) => {
                peltit_project::save(file, &graph, None).map_err(Refusal::failed)?;
                Ok(json!({ "changed": true, "file": file, "project": shown(&graph) }))
            }
            (None, Some(host)) => {
                host.propose(old, graph.clone(), self.call)?;
                Ok(json!({ "changed": true, "accepted": true, "project": shown(&graph) }))
            }
            (None, None) => Err(Refusal::new("arguments", "name the project file")),
        }
    }

    fn run(&self, args: Run) -> Result<Value, Refusal> {
        let agents = self.access.agents;
        if args.replace && !agents.overwrite {
            let text = "the user does not allow agents to replace files; choose another folder";
            return Err(Refusal::new("overwrite", text));
        }
        let graph = match (&args.recipe, &args.project) {
            (Some(_), Some(_)) => {
                let text = "name a project or a recipe, not both";
                return Err(Refusal::new("arguments", text));
            }
            (Some(recipe), None) => {
                let file = Path::new(recipe);
                let end = file.extension().unwrap_or_default();
                if end.eq_ignore_ascii_case(RECIPE) {
                    self.access.read(file)?;
                    Recipe::load(file).map_err(Refusal::failed)?.project
                } else {
                    let found = self.tools.shelves().recipe(recipe);
                    found.map_err(Refusal::failed)?.project
                }
            }
            (None, project) => self.graph(project.as_deref())?,
        };
        self.access.graph(&graph)?;
        for model in &args.models {
            self.access.read(model)?;
        }
        let options = Options {
            folder: args.folder.clone(),
            replace: args.replace,
            draft: args.draft,
            ..Options::default()
        };
        let written = outputs(&graph, &options);
        for folder in &written {
            self.access.folder(folder)?;
        }
        let folders: Vec<&PathBuf> = args.models.iter().filter(|m| m.is_dir()).collect();
        let given = tasks_of(&args.models, false).into_iter();
        let given: Vec<Task> = given
            .filter(|t| !folders.iter().any(|f| t.is_in(&written, f)))
            .collect();
        if !args.models.is_empty() && given.is_empty() {
            return Err(Refusal::failed("there are no models among the files"));
        }
        let tasks = Runner::tasks(&graph, &given, &options);
        for model in tasks.iter().flat_map(|t| t.models.values()) {
            self.access.read(model)?;
        }
        let advice = |fault: &Fault| match fault {
            Fault::Exists(_) => format!("{fault}; choose another folder, or replace if allowed"),
            Fault::NoUv => format!("{fault}; add an unwrap node"),
            Fault::NoFolder => format!("{fault}; pass folder"),
            _ => fault.to_string(),
        };
        let count = tasks.len().max(1) as f32;
        let each = |t: &tell::Told<'_>| (self.call.share)((t.at + 1) as f32 / count);
        let mut runner = self.runner()?;
        let runner = &mut *runner;
        let (outcome, mut results) = tell::run(
            runner,
            &graph,
            &given,
            &options,
            self.call.go_on,
            &advice,
            &each,
        );
        if outcome == Outcome::Cancelled {
            return Err(Refusal::cancelled());
        }
        let bakes = graph.nodes().iter();
        let bakes = bakes.filter(|n| matches!(n.op, Op::Bake { .. }));
        let reports: Vec<Value> = bakes
            .filter_map(|n| {
                let report = tell::report(runner.report(n.id)?);
                Some(json!({ "node": n.id, "report": report }))
            })
            .collect();
        let total = results.len();
        results.truncate(100);
        let mut out = json!({
            "ok": outcome == Outcome::Done,
            "assets": total,
            "results": results,
        });
        if !reports.is_empty() {
            out["bake_of_the_last_asset"] = json!(reports);
            out["about_the_bake"] = json!(ADVICE);
        }
        Ok(out)
    }

    /// One pipeline runs at a time; who waits for it may still be cancelled.
    fn runner(&self) -> Result<MutexGuard<'_, Runner>, Refusal> {
        loop {
            match self.tools.runner.try_lock() {
                Ok(runner) => return Ok(runner),
                Err(TryLockError::Poisoned(e)) => return Ok(PoisonError::into_inner(e)),
                Err(TryLockError::WouldBlock) if !(self.call.go_on)() => {
                    return Err(Refusal::cancelled());
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    fn enlarge(&self, args: Larger) -> Result<Value, Refusal> {
        let times = args.times.unwrap_or(2);
        if !matches!(times, 2 | 4) {
            return Err(Refusal::new("arguments", "times is 2 or 4"));
        }
        if args.replace && !self.access.agents.overwrite {
            let text = "the user does not allow agents to replace files";
            return Err(Refusal::new("overwrite", text));
        }
        for file in &args.files {
            self.access.read(file)?;
            let folder = args.folder.as_deref().or(file.parent());
            self.access.folder(folder.unwrap_or(Path::new("")))?;
        }
        let how = Enlarge {
            times,
            quality: if args.fine {
                Quality::Fine
            } else {
                Quality::Fast
            },
            holds: if args.normals {
                Holds::Normals
            } else {
                Holds::Values
            },
            wraps: args.seamless,
            cpu: false,
        };
        let count = args.files.len().max(1) as f32;
        let mut out = Vec::new();
        for (i, source) in args.files.iter().enumerate() {
            let progress = |x: f32| {
                (self.call.share)((i as f32 + x.clamp(0.0, 1.0)) / count);
                (self.call.go_on)()
            };
            let flags = [args.normals, args.replace];
            let folder = args.folder.as_deref();
            let ai = &self.tools.ai;
            let done = enlarge::file(ai, source, folder, how, flags, &progress);
            if !(self.call.go_on)() {
                return Err(Refusal::cancelled());
            }
            out.push(match done {
                Ok(file) => json!({ "file": source, "written": file }),
                Err(Fault::Missing(id)) => {
                    let text = format!("{}; its id is {id}", Fault::Missing(id));
                    return Err(Refusal::new("network", text));
                }
                Err(e) => json!({ "file": source, "error": e.to_string() }),
            });
        }
        Ok(json!({ "results": out }))
    }

    fn keep(&self, args: Keep) -> Result<Value, Refusal> {
        let graph = self.graph(args.project.as_deref())?;
        let name = args.name.trim();
        if name.is_empty() || graph.nodes().is_empty() {
            let text = "a recipe needs a name and a pipeline that is not empty";
            return Err(Refusal::new("arguments", text));
        }
        let mut recipe = Recipe::new(name, &graph, &[]);
        recipe.about = args.about;
        let folder = self.tools.paths.recipes_dir();
        std::fs::create_dir_all(&folder).map_err(Refusal::failed)?;
        let file = peltit_work::recipes::free(&folder, name);
        recipe.save(&file).map_err(Refusal::failed)?;
        Ok(json!({ "saved": name }))
    }

    fn delete(&self, name: &str) -> Result<Value, Refusal> {
        if !self.access.agents.delete {
            let text = "the user does not allow agents to delete";
            return Err(Refusal::new("delete", text));
        }
        let all = self.tools.shelves().recipes();
        let found = all.into_iter().filter(|(_, r)| r.name == name);
        let mut found = found.filter_map(|(file, _)| file);
        match (found.next(), found.next()) {
            (Some(file), None) => {
                std::fs::remove_file(file).map_err(Refusal::failed)?;
                Ok(json!({ "deleted": name }))
            }
            (Some(_), Some(_)) => Err(Refusal::failed("several recipes are called so")),
            _ => Err(Refusal::failed(format!(
                "the user has no recipe called {name}"
            ))),
        }
    }

    fn install(&self, id: &str) -> Result<Value, Refusal> {
        let item = catalog::find(id).filter(|i| for_agents(i));
        let item = item.ok_or_else(|| Refusal::new("arguments", "status has the ids"))?;
        let store = &self.tools.ai.store;
        if store.lacks(item).is_empty() {
            return Ok(json!({ "installed": id }));
        }
        if !self.access.agents.download {
            let text = "the user does not allow agents to download; ask the user to install it on the page Models and AI";
            return Err(Refusal::new("download", text));
        }
        let all = store.bytes(item).max(1) as f32;
        let done = store.install(item, &mut |have| {
            (self.call.share)(have as f32 / all);
            (self.call.go_on)()
        });
        match done {
            Ok(()) => Ok(json!({ "installed": id })),
            Err(peltit_ai::Fault::Cancelled) => Err(Refusal::cancelled()),
            Err(e) => Err(Refusal::failed(e)),
        }
    }

    fn help(query: &str) -> Value {
        let russian = query
            .chars()
            .any(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё'));
        let lang = if russian { Lang::Ru } else { Lang::En };
        let mut found = peltit_help::search(query, lang);
        if found.is_empty() {
            // Any of the words, if no article has all of them.
            let words = query.split_whitespace().filter(|w| w.chars().count() > 3);
            found = words
                .flat_map(|w| peltit_help::search(w, lang))
                .collect::<Vec<_>>();
            found.dedup_by_key(|a| a.id);
        }
        let titles: Vec<&str> = peltit_help::ARTICLES
            .iter()
            .map(|a| a.title(lang))
            .collect();
        let found = found.iter().take(2);
        let found = found.map(|a| json!({ "title": a.title(lang), "text": a.text(lang) }));
        json!({ "articles": found.collect::<Vec<_>>(), "all_titles": titles })
    }
}

fn kind_of(path: &Path) -> Option<&'static str> {
    let end = path.extension()?.to_string_lossy().to_lowercase();
    if Format::of(path).is_some() {
        Some("model")
    } else if peltit_texture::EXTENSIONS.contains(&end.as_str()) {
        Some("image")
    } else if end == "peltit" {
        Some("project")
    } else if end == RECIPE {
        Some("recipe")
    } else {
        None
    }
}
