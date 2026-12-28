// SPDX-License-Identifier: Apache-2.0

//! A run told as JSON, for programs and for the assistant.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use peltit_bake::Report;
use peltit_project::{Op, Project};
use serde_json::{Value, json};

use crate::run::{Event, Fact, Fault, Options, Outcome, Runner, State, Task};

/// An asset that is done, or has failed.
pub struct Told<'a> {
    pub at: usize,
    pub count: usize,
    pub name: &'a str,
    pub seconds: f64,
    pub result: &'a Result<Vec<PathBuf>, Fault>,
}

pub fn op_name(op: &Op) -> String {
    let value = serde_json::to_value(op).unwrap_or_default();
    value["op"].as_str().unwrap_or_default().to_owned()
}

fn fact(fact: &Fact) -> Value {
    match fact {
        Fact::Triangles(n) => json!({ "triangles": n }),
        Fact::Islands(n) => json!({ "islands": n }),
        Fact::Levels(n) => json!({ "levels": n }),
        Fact::Good(good, tries) => json!({ "good": good, "tries": tries }),
        Fact::Answer(value, yes) => json!({ "value": value, "yes": yes }),
        Fact::Files(n) => json!({ "files": n }),
        Fact::Materials(n) => json!({ "materials": n }),
        Fact::Side(n) => json!({ "size": n }),
    }
}

fn rounded(seconds: f64) -> f64 {
    (seconds * 1e3).round() / 1e3
}

/// What a bake has found, part by part, the worst first.
pub fn report(of: &Report) -> Value {
    let total = of.total();
    let percent = |x: f32| (f64::from(x) * 1e4).round() / 1e2;
    let mut parts: Vec<_> = of.parts.iter().collect();
    parts.sort_by(|a, b| a.good().total_cmp(&b.good()));
    let parts = parts.into_iter().take(50).map(|p| {
        json!({
            "name": p.name,
            "missed_percent": percent(1.0 - p.good()),
            "far_percent": percent(p.far as f32 / p.pixels.max(1) as f32),
            "no_high_poly_of_that_name": p.alone,
        })
    });
    json!({
        "missed_percent": percent(1.0 - total.good()),
        "far_percent": percent(total.far as f32 / total.pixels.max(1) as f32),
        "parts": parts.collect::<Vec<_>>(),
        "seconds": rounded(f64::from(of.seconds)),
        "graphics_card": of.card,
        "why_not_on_the_card": of.fallback,
        "why_noise_was_kept": of.noisy,
    })
}

/// Runs the graph and gives what happened to each asset. `advice` words a
/// fault; `each` hears of an asset as soon as it is done.
pub fn run(
    runner: &mut Runner,
    graph: &Project,
    given: &[Task],
    options: &Options,
    go_on: &(dyn Fn() -> bool + Sync),
    advice: &(dyn Fn(&Fault) -> String + Sync),
    each: &(dyn Fn(&Told<'_>) + Sync),
) -> (Outcome, Vec<Value>) {
    struct Heard {
        names: Vec<String>,
        steps: Vec<Value>,
        results: Vec<Value>,
        since: Instant,
    }
    let heard = Mutex::new(Heard {
        names: Vec::new(),
        steps: Vec::new(),
        results: Vec::new(),
        since: Instant::now(),
    });
    let outcome = runner.run(graph, given, options, go_on, &|event| {
        let mut t = heard.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            Event::Tasks(tasks) => t.names = tasks.iter().map(|t| t.name.clone()).collect(),
            Event::Node(_, id, state) => {
                let mut step = match state {
                    State::Works(_) | State::Halted => return,
                    State::Done {
                        seconds,
                        kept,
                        fact: what,
                    } => {
                        let mut step = what.as_ref().map_or(json!({}), fact);
                        step["seconds"] = json!(rounded(f64::from(seconds)));
                        step["kept"] = json!(kept);
                        step
                    }
                    State::Skipped => json!({ "skipped": true }),
                    State::Failed(e) => json!({ "error": advice(&e) }),
                };
                step["node"] = json!(id);
                step["op"] = json!(graph.node(id).map(|n| op_name(&n.op)));
                t.steps.push(step);
            }
            Event::Task(at, result) => {
                let name = t.names.get(at).cloned().unwrap_or_default();
                let seconds = t.since.elapsed().as_secs_f64();
                t.since = Instant::now();
                let steps = std::mem::take(&mut t.steps);
                let mut about = json!({
                    "name": name,
                    "ok": result.is_ok(),
                    "seconds": rounded(seconds),
                    "steps": steps,
                });
                match &result {
                    Ok(files) => about["files"] = json!(files),
                    Err(e) => about["error"] = json!(advice(e)),
                }
                each(&Told {
                    at,
                    count: t.names.len(),
                    name: &name,
                    seconds,
                    result: &result,
                });
                t.results.push(about);
            }
        }
    });
    let heard = heard.into_inner().unwrap_or_else(PoisonError::into_inner);
    (outcome, heard.results)
}

/// What is in a model file.
pub fn model(file: &Path, go_on: &(dyn Fn() -> bool + Sync)) -> Result<Value, String> {
    let source = crate::plan::source(file)?;
    let scene = crate::source::read_all(&source, &|| !go_on()).map_err(|e| e.to_string())?;
    let parts = &scene.parts;
    let findings: Vec<_> = parts.iter().flat_map(peltit_mesh::check).collect();
    let serious = findings.iter().filter(|f| f.fault.serious()).count();
    let points = parts.iter().flat_map(|p| p.points.iter().copied());
    let low = points.clone().reduce(|a, b| a.min(b));
    let high = points.reduce(|a, b| a.max(b));
    let size = high.zip(low).map(|(h, l)| (h - l).to_array());
    Ok(json!({
        "parts": parts.len(),
        "triangles": scene.triangles(),
        "points": parts.iter().map(|p| p.points.len()).sum::<usize>(),
        "size": size,
        "uv": parts.iter().all(|p| p.uvs.len() == p.triangles.len()),
        "materials": scene.materials,
        "bones": scene.joints.len(),
        "faults": findings.len(),
        "serious": serious,
    }))
}
