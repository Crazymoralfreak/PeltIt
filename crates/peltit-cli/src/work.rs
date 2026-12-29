// SPDX-License-Identifier: Apache-2.0

//! The commands that work with models: each makes a graph and runs it.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError, mpsc};

use peltit_bake::Map;
use peltit_project::{Export, Op, Project, RECIPE, Recipe, Slot, Source, Textures};
use peltit_settings::Paths;
use peltit_work::files::file_name;
use peltit_work::plan::{self, Shelves};
use peltit_work::run::{Fault, Options, Outcome, Runner, Task, tasks_of};
use peltit_work::tell::{self, Told};
use peltit_work::watch::{QUIET, Watch};
use serde_json::{Value, json};

use crate::models::ai;
use crate::pictures::{clear, report};
use crate::{
    BakeArgs, Common, ExportArgs, MapName, MeshName, Result, RunArgs, Screen, UnwrapArgs, UvArgs,
    Wrong, wrong,
};

impl MapName {
    fn map(self) -> Map {
        match self {
            MapName::Normal => Map::Normal,
            MapName::Ao => Map::Ao,
            MapName::Curvature => Map::Curvature,
            MapName::Cavity => Map::Cavity,
            MapName::Thickness => Map::Thickness,
            MapName::Id => Map::Id,
            MapName::Position => Map::Position,
            MapName::WorldNormal => Map::WorldNormal,
            MapName::Color => Map::Color,
        }
    }
}

fn uv(args: &UvArgs) -> Result<peltit_uv::Settings> {
    let how = peltit_uv::Settings {
        size: args.size,
        padding: args.padding,
        tiles: args.tiles,
        density: args.density,
        ..peltit_uv::Settings::default()
    };
    if how.is_sound() {
        Ok(how)
    } else {
        wrong("the padding may be an eighth of the size, and the density must be above 0")
    }
}

fn source(path: &Path) -> Result<Source> {
    Ok(plan::source(path)?)
}

fn shelves(paths: &Paths) -> Shelves {
    Shelves {
        engines: paths.engines_dir(),
        materials: paths.materials_dir(),
        recipes: paths.recipes_dir(),
    }
}

/// The folder of a file, also of one that is named alone.
fn beside(file: &Path) -> PathBuf {
    let parent = file.parent().filter(|p| !p.as_os_str().is_empty());
    parent.unwrap_or(Path::new(".")).to_owned()
}

pub(crate) fn bake(args: BakeArgs, paths: &Paths, to: &mut Screen<'_>) -> Result<bool> {
    let mut p = Project::default();
    p.set_source(Slot::Low, Some(source(&args.low)?));
    for (slot, file) in [(Slot::High, &args.high), (Slot::Cage, &args.cage)] {
        if let Some(file) = file {
            p.set_source(slot, Some(source(file)?));
        }
    }
    let how = uv(&args.uv)?;
    if args.unwrap {
        p.set_uv(Some(how));
    }
    let mut maps: Vec<Map> = Vec::new();
    for map in args.maps.iter().map(|m| m.map()) {
        if !maps.contains(&map) {
            maps.push(map);
        }
    }
    p.set_bake(Some(peltit_bake::Settings {
        maps,
        size: args.uv.size,
        padding: args.uv.padding,
        flip_y: args.directx,
        denoise: args.denoise,
        ..peltit_bake::Settings::default()
    }));
    match &args.preset {
        Some(name) => {
            let preset = shelves(paths).preset(name)?;
            p.set_export(Some(Export {
                preset,
                ..Export::default()
            }));
        }
        None => {
            let nodes = p.nodes().iter();
            let mut bake = nodes.filter(|n| matches!(n.op, Op::Bake { .. }));
            let bake = bake.next().map(|n| n.id);
            let maps = p.add(Op::Maps { folder: None }, [0.0; 2]);
            if let Some((bake, maps)) = bake.zip(maps) {
                p.join(bake.into(), maps);
            }
        }
    }
    let options = Options {
        folder: Some(args.out.unwrap_or_else(|| beside(&args.low))),
        replace: args.common.replace,
        draft: args.draft,
        cpu: args.cpu,
        ..chosen(&[Some(args.low), args.high, args.cage])
    };
    Ok(go(&p, &[], &options, &args.common, paths, to))
}

/// The user has named these files by hand, so they may be anywhere.
fn chosen(files: &[Option<PathBuf>]) -> Options {
    Options {
        known: files.iter().flatten().cloned().collect(),
        ..Options::default()
    }
}

pub(crate) fn unwrap(args: &UnwrapArgs, to: &mut Screen<'_>) -> Result<bool> {
    let mut how = uv(&args.uv)?;
    if args.pack_only {
        how.cut = peltit_uv::Cut::Keep { pack: true };
    }
    let mut done = Vec::new();
    for model in &args.models {
        let source = source(model)?;
        let one = || -> std::result::Result<Vec<PathBuf>, String> {
            let folder = args.out.clone().unwrap_or_else(|| beside(model));
            let end = match args.format {
                MeshName::Glb => "glb",
                MeshName::Obj => "obj",
            };
            let stem = model.file_stem().unwrap_or_default().to_string_lossy();
            let file = folder.join(format!("{stem}_uv.{end}"));
            clear(
                std::slice::from_ref(&file),
                std::slice::from_ref(model),
                args.common.replace,
            )?;
            let text = |e: peltit_mesh::Error| e.to_string();
            let scene = peltit_work::source::read_all(&source, &|| false).map_err(text)?;
            let layout = peltit_uv::unwrap(&scene, &how, None, &|_| true);
            let layout = layout.map_err(|e| e.to_string())?;
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            peltit_mesh::write::save(&file, &layout.apply(&scene)).map_err(|e| e.to_string())?;
            Ok(vec![file])
        };
        done.push((file_name(model), one()));
    }
    Ok(report(done, args.common.json, to))
}

pub(crate) fn export(args: ExportArgs, paths: &Paths, to: &mut Screen<'_>) -> Result<bool> {
    let mut p = Project::default();
    for model in &args.models {
        source(model)?;
    }
    p.set_source(Slot::Low, Some(source(&args.models[0])?));
    if args.unwrap {
        p.set_uv(Some(peltit_uv::Settings {
            size: args.size,
            padding: (args.size / 256).max(2),
            ..peltit_uv::Settings::default()
        }));
    }
    if let Some(name) = &args.material {
        p.set_materials(vec![shelves(paths).material(name)?]);
        p.set_textures(Textures {
            size: Some(args.size),
            ..Textures::default()
        });
    }
    let preset = shelves(paths).preset(&args.preset)?;
    p.set_export(Some(Export {
        preset,
        ..Export::default()
    }));
    let tasks: Vec<Task> = args.models.into_iter().map(Task::new).collect();
    let options = Options {
        folder: Some(args.out),
        replace: args.common.replace,
        ..Options::default()
    };
    Ok(go(&p, &tasks, &options, &args.common, paths, to))
}

pub(crate) fn recipes(paths: &Paths, json: bool, to: &mut Screen<'_>) {
    let all = shelves(paths).recipes();
    if json {
        let one = |(file, r): &(Option<PathBuf>, Recipe)| {
            json!({
                "name": r.name,
                "about": r.about,
                "file": file,
                "steps": r.project.nodes().len(),
            })
        };
        let all: Vec<Value> = all.iter().map(one).collect();
        to.say(json!({ "recipes": all }));
        return;
    }
    for (_, recipe) in all {
        to.say(recipe.name);
    }
}

pub(crate) fn run(args: RunArgs, paths: &Paths, to: &mut Screen<'_>) -> Result<bool> {
    let file = PathBuf::from(&args.recipe);
    let end = file.extension().unwrap_or_default().to_string_lossy();
    let end = end.to_lowercase();
    let text = |e: peltit_project::Error| Wrong(format!("{}: {e}", file.display()));
    let graph = if end == RECIPE {
        Recipe::load(&file).map_err(text)?.project
    } else if end == "peltit" {
        peltit_project::load(&file).map_err(text)?.project
    } else {
        shelves(paths).recipe(&args.recipe)?.project
    };
    if let Some(gone) = args.models.iter().find(|m| !m.exists()) {
        return wrong(format!("{} is not there", gone.display()));
    }
    let mut ops = graph.nodes().iter().map(|n| &n.op);
    let reads = ops.any(|o| match o {
        Op::Files { .. } => true,
        Op::Model { slot, path, .. } => *slot == Slot::Low && !path.as_os_str().is_empty(),
        _ => false,
    });
    if !reads && args.models.is_empty() {
        return wrong("this recipe needs models or a folder with models");
    }
    let given = tasks_of(&args.models, args.deep);
    let options = Options {
        folder: args.out,
        replace: args.common.replace,
        draft: args.draft,
        cpu: args.cpu,
        ..Options::default()
    };
    let written = peltit_work::run::outputs(&graph, &options);
    let folders: Vec<PathBuf> = args.models.iter().filter(|m| m.is_dir()).cloned().collect();
    let left = |t: &Task| !folders.iter().any(|f| t.is_in(&written, f));
    let given: Vec<Task> = given.into_iter().filter(left).collect();
    if !args.watch {
        if !args.models.is_empty() && given.is_empty() {
            return wrong("there are no models in the folder");
        }
        return Ok(go(&graph, &given, &options, &args.common, paths, to));
    }
    // What to watch, the folders in it too, and the node it stands for.
    let mut places: Vec<(PathBuf, bool, Option<u32>)> = Vec::new();
    places.extend(folders.into_iter().map(|f| (f, args.deep, None)));
    if args.models.is_empty() {
        for node in graph.nodes() {
            if let Op::Files { folder, deep } = &node.op {
                places.push((folder.clone(), *deep, Some(node.id)));
            }
        }
    }
    if places.is_empty() {
        return wrong("--watch needs a folder");
    }
    if places
        .iter()
        .any(|p| peltit_work::files::is_network(&p.0) && p.2.is_some())
    {
        return wrong("name the folder on the other computer in the command to watch it");
    }
    if let Some(folder) = written
        .iter()
        .find(|w| places.iter().any(|p| p.0.starts_with(w)))
    {
        let folder = folder.display();
        return wrong(format!(
            "{folder} is watched, so nothing can be written there"
        ));
    }
    let (tell, heard) = mpsc::channel::<Vec<Task>>();
    let mut watches = Vec::new();
    for (folder, deep, from) in places {
        let tell = tell.clone();
        let found = move |tasks: Vec<Task>| {
            let own = tasks.into_iter().map(|t| Task { from, ..t }).collect();
            let _ = tell.send(own);
        };
        let watch = Watch::start(&folder, deep, written.clone(), QUIET, found);
        watches.push(watch.map_err(|e| Wrong(format!("{}: {e}", folder.display())))?);
    }
    let mut runner = Runner::new(ai(paths));
    if !given.is_empty() || args.models.is_empty() {
        one(&mut runner, &graph, &given, &options, &args.common, to);
    }
    to.fault("watching; Ctrl+C ends it");
    while let Ok(tasks) = heard.recv() {
        one(&mut runner, &graph, &tasks, &options, &args.common, to);
    }
    Ok(true)
}

fn go(
    graph: &Project,
    given: &[Task],
    options: &Options,
    common: &Common,
    paths: &Paths,
    to: &mut Screen<'_>,
) -> bool {
    one(
        &mut Runner::new(ai(paths)),
        graph,
        given,
        options,
        common,
        to,
    )
}

pub(crate) fn told(fault: &Fault) -> String {
    match fault {
        Fault::Exists(_) => format!("{fault}; use --replace to write over it"),
        Fault::NoUv => format!("{fault}; use --unwrap or a recipe that makes one"),
        Fault::NoFolder => format!("{fault}; name one with --out"),
        _ => fault.to_string(),
    }
}

/// Runs the graph once and tells of it.
fn one(
    runner: &mut Runner,
    graph: &Project,
    given: &[Task],
    options: &Options,
    common: &Common,
    to: &mut Screen<'_>,
) -> bool {
    let lines = Mutex::new(Vec::new());
    let err = Mutex::new(&mut *to.err);
    let each = |t: &Told<'_>| {
        if common.json {
            return;
        }
        // Told at once: a folder may take an hour.
        if t.count > 1 {
            let state = if t.result.is_ok() { "done" } else { "failed" };
            let mut err = err.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = writeln!(err, "[{}/{}] {}: {state}", t.at + 1, t.count, t.name);
        }
        let line = match t.result {
            Ok(files) => {
                let mut line = format!("{}: {} files, {:.1} s", t.name, files.len(), t.seconds);
                for file in files {
                    line.push_str(&format!("\n  {}", file.display()));
                }
                (true, line)
            }
            Err(e) => (false, format!("{}: {}", t.name, told(e))),
        };
        let mut lines = lines.lock().unwrap_or_else(PoisonError::into_inner);
        lines.push(line);
    };
    let (outcome, results) = tell::run(runner, graph, given, options, &|| true, &told, &each);
    let well = outcome == Outcome::Done;
    if common.json {
        to.say(json!({ "ok": well, "results": results }));
    }
    for (good, line) in lines.into_inner().unwrap_or_else(PoisonError::into_inner) {
        if good {
            to.say(line);
        } else {
            to.fault(line);
        }
    }
    well
}
