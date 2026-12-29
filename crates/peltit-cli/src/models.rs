// SPDX-License-Identifier: Apache-2.0

//! Neural networks: what can be downloaded, and larger textures.

use std::sync::Arc;

use peltit_ai::catalog::{self, Item};
use peltit_ai::{Ai, Enlarge, Holds, Quality};
use peltit_settings::Paths;
use peltit_work::enlarge;
use peltit_work::files::file_name;
use serde_json::{Value, json};

use crate::pictures::report;
use crate::work::told;
use crate::{ModelAction, ModelsArgs, Result, Screen, UpscaleArgs, wrong};

pub(crate) fn ai(paths: &Paths) -> Arc<Ai> {
    let ai = Ai::new(paths.models_dir());
    ai.store
        .choose(peltit_settings::load(&paths.settings_file()).0.models);
    Arc::new(ai)
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

fn item(id: &str) -> Result<&'static Item> {
    match catalog::find(id) {
        Some(item) if item.is_offered() => Ok(item),
        Some(item) => wrong(format!("there is no {} for this system", item.name)),
        None => {
            let all: Vec<&str> = catalog::ITEMS.iter().map(|i| i.id).collect();
            wrong(format!("{id} is not one of: {}", all.join(", ")))
        }
    }
}

pub(crate) fn models(args: &ModelsArgs, paths: &Paths, to: &mut Screen<'_>) -> Result<bool> {
    let store = ai(paths).store.clone();
    match &args.action {
        None => {
            let offered = catalog::ITEMS.iter().filter(|i| i.is_offered());
            if args.json {
                let one = |i: &Item| {
                    json!({
                        "id": i.id, "name": i.name, "version": i.version,
                        "license": i.license, "source": i.source,
                        "bytes": i.bytes(), "needs": i.needs, "installed": store.has(i.id),
                    })
                };
                let all: Vec<Value> = offered.map(one).collect();
                to.say(json!({ "models": all }));
                return Ok(true);
            }
            for i in offered {
                let state = if store.has(i.id) { "installed" } else { "-" };
                let size = megabytes(i.bytes());
                to.say(format_args!(
                    "{:22} {state:9} {size:>9}  {} {}, {}",
                    i.id, i.name, i.version, i.license
                ));
            }
            Ok(true)
        }
        Some(ModelAction::Install { id }) => {
            let item = item(id)?;
            for part in store.lacks(item) {
                to.fault(format_args!(
                    "{} {}, {}, {}: {}",
                    part.name,
                    part.version,
                    megabytes(part.bytes()),
                    part.license,
                    part.source
                ));
            }
            let all = store.bytes(item).max(1);
            let mut last = 0;
            let done = store.install(item, &mut |have| {
                let tenth = have * 10 / all;
                if tenth > last {
                    last = tenth;
                    to.fault(format_args!("{}%", tenth * 10));
                }
                true
            });
            let files = done.map(|()| vec![store.folder(item)]);
            let files = files.map_err(|e| e.to_string());
            Ok(report(vec![(id.clone(), files)], args.json, to))
        }
        Some(ModelAction::Remove { id }) => {
            let item = item(id)?;
            let done = store.remove(item).map(|()| Vec::new());
            let done = done.map_err(|e| e.to_string());
            Ok(report(vec![(id.clone(), done)], args.json, to))
        }
    }
}

pub(crate) fn upscale(args: &UpscaleArgs, paths: &Paths, to: &mut Screen<'_>) -> Result<bool> {
    if !matches!(args.times, 2 | 4) {
        return wrong("a texture can become 2 or 4 times larger");
    }
    let ai = ai(paths);
    let how = Enlarge {
        times: args.times,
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
        cpu: args.cpu,
    };
    let mut done = Vec::new();
    for source in &args.images {
        let flags = [args.deep, args.common.replace];
        let file = enlarge::file(&ai, source, args.out.as_deref(), how, flags, &|_| true);
        let file = file.map(|f| vec![f]).map_err(|e| told(&e));
        done.push((file_name(source), file));
    }
    Ok(report(done, args.common.json, to))
}
