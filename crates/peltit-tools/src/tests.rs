// SPDX-License-Identifier: Apache-2.0

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use peltit_ai::chat::{ChatFault, Message, Reply, Role, ToolCall};
use serde_json::json;

use super::*;
use crate::assistant::{Assistant, Model, Source, Told};

const CALL: Call<'static> = Call {
    go_on: &|| true,
    share: &|_| {},
};

struct Place {
    dir: tempfile::TempDir,
    agents: Arc<Mutex<Agents>>,
    tools: Tools,
}

fn place() -> Place {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("open")).unwrap();
    let agents = Arc::new(Mutex::new(Agents {
        folders: vec![dir.path().join("open")],
        ..Agents::default()
    }));
    let paths = Paths::portable_in(dir.path());
    let ai = Arc::new(Ai::new(paths.models_dir()));
    let now = Arc::clone(&agents);
    let tools = Tools {
        runner: Arc::new(Mutex::new(Runner::new(Arc::clone(&ai)))),
        paths,
        ai,
        agents: Arc::new(move || now.lock().unwrap().clone()),
        host: None,
    };
    Place { dir, agents, tools }
}

impl Place {
    fn open(&self, name: &str) -> PathBuf {
        self.dir.path().join("open").join(name)
    }

    fn model(&self, to: &Path) {
        let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../peltit-mesh/tests/data");
        std::fs::copy(Path::new(fixtures).join("model.glb"), to).unwrap();
    }

    fn call(&self, name: &str, arguments: Value) -> Result<Value, Refusal> {
        self.tools.call(name, &arguments, &CALL)
    }

    fn allow(&self, change: impl FnOnce(&mut Agents)) {
        change(&mut self.agents.lock().unwrap());
    }
}

/// From nothing to files, the way an agent outside goes.
#[test]
fn a_project_is_made_and_run() {
    let p = place();
    p.model(&p.open("crate_low.glb"));
    p.model(&p.open("crate_high.glb"));
    let list = p
        .call("list_files", json!({ "folder": p.open("") }))
        .unwrap();
    assert_eq!(list["files"].as_array().unwrap().len(), 2);
    let info = json!({ "files": [p.open("crate_low.glb")] });
    assert!(p.call("file_info", info).unwrap()["files"][0]["triangles"].as_u64() > Some(0));

    let project = p.open("crate.peltit");
    let made = p.call(
        "edit_pipeline",
        json!({ "project": project, "changes": [
            { "do": "add", "op": "model", "values": { "path": p.open("crate_low.glb") }, "as": "low" },
            { "do": "add", "op": "model", "values": { "path": p.open("crate_high.glb"), "slot": "high" }, "as": "high" },
            { "do": "add", "op": "unwrap", "values": { "size": 128, "padding": 2 }, "after": ["low"], "as": "uv" },
            { "do": "add", "op": "bake", "values": { "size": 128, "padding": 2, "maps": ["normal"], "cpu": true }, "after": ["uv", "high"], "as": "bake" },
            { "do": "add", "op": "maps", "after": ["bake"] },
        ] }),
    );
    assert_eq!(made.unwrap()["changed"], true);

    // A second change would replace the file.
    let more = json!({ "project": project, "changes": [
        { "do": "set", "node": 4, "values": { "samples": 1 } },
    ] });
    let e = p.call("edit_pipeline", more.clone()).unwrap_err();
    assert_eq!(e.code, "overwrite");
    p.allow(|a| a.overwrite = true);
    p.call("edit_pipeline", more).unwrap();

    let run = json!({ "project": project, "folder": p.open("out") });
    let done = p.call("run_pipeline", run.clone()).unwrap();
    assert_eq!(done["ok"], true, "{done:#}");
    assert!(done["bake_of_the_last_asset"][0]["report"]["missed_percent"].is_number());
    let file = done["results"][0]["files"][0].as_str().unwrap();
    assert!(Path::new(file).exists());

    // Its own files are made anew, but not one that somebody has changed.
    p.allow(|a| a.overwrite = false);
    assert_eq!(p.call("run_pipeline", run.clone()).unwrap()["ok"], true);
    std::fs::write(file, b"painted by hand").unwrap();
    assert_eq!(p.call("run_pipeline", run).unwrap()["ok"], false);
    assert_eq!(std::fs::read(file).unwrap(), b"painted by hand");
    let replace = json!({ "project": project, "folder": p.open("out"), "replace": true });
    assert_eq!(
        p.call("run_pipeline", replace).unwrap_err().code,
        "overwrite"
    );
}

#[test]
fn nothing_outside_the_open_folders_is_touched() {
    let p = place();
    let shut = p.dir.path().join("shut_low.glb");
    p.model(&shut);
    p.model(&p.open("a_low.glb"));
    let project = p.open("a.peltit");
    let reads = json!([{ "do": "add", "op": "model", "values": { "path": shut } }]);
    for (name, arguments) in [
        ("list_files", json!({ "folder": p.dir.path() })),
        ("file_info", json!({ "files": [shut] })),
        ("enlarge_images", json!({ "files": [shut] })),
        (
            "run_pipeline",
            json!({ "recipe": "Godot 4", "models": [shut] }),
        ),
        (
            "run_pipeline",
            json!({ "recipe": "Godot 4", "models": [p.open("a_low.glb")], "folder": p.dir.path() }),
        ),
        (
            "edit_pipeline",
            json!({ "project": p.dir.path().join("a.peltit"), "changes": [{ "do": "add", "op": "join" }] }),
        ),
        (
            "edit_pipeline",
            json!({ "project": project, "changes": reads }),
        ),
    ] {
        let e = p.call(name, arguments).unwrap_err();
        assert_eq!(e.code, "folder", "{name}: {}", e.text);
    }
    assert!(!project.exists());
    // A preset must not lead files out of the folder it is given.
    let mut preset = serde_json::to_value(p.tools.shelves().preset("godot").unwrap()).unwrap();
    preset["folders"]["textures"] = json!("../../shut");
    let values = json!({ "preset": preset, "folder": p.open("game") });
    let changes = json!([{ "do": "add", "op": "export", "values": values }]);
    let e = p.call(
        "edit_pipeline",
        json!({ "project": project, "changes": changes }),
    );
    assert_eq!(e.unwrap_err().code, "arguments");
    // Nor a name.
    let values = json!({ "name": "../../out", "folder": p.open("game") });
    let changes = json!([
        { "do": "add", "op": "model", "values": { "path": p.open("a_low.glb") }, "as": "a" },
        { "do": "add", "op": "export", "values": values, "after": ["a"] },
    ]);
    p.call(
        "edit_pipeline",
        json!({ "project": project, "changes": changes }),
    )
    .unwrap();
    let done = p
        .call("run_pipeline", json!({ "project": project }))
        .unwrap();
    assert_eq!(done["ok"], true, "{done:#}");
    let files = done["results"][0]["files"].as_array().unwrap();
    assert!(!files.is_empty());
    for file in files {
        let file = Path::new(file.as_str().unwrap()).canonicalize().unwrap();
        assert!(
            file.starts_with(p.open("game").canonicalize().unwrap()),
            "{file:?}"
        );
    }
}

#[test]
fn deleting_and_downloading_need_their_own_leave() {
    let p = place();
    let project = p.open("a.peltit");
    let changes = json!([{ "do": "add", "op": "model" }]);
    p.call(
        "edit_pipeline",
        json!({ "project": project, "changes": changes }),
    )
    .unwrap();
    p.call("save_recipe", json!({ "project": project, "name": "Mine" }))
        .unwrap();
    let library = p.call("list_library", json!({})).unwrap().to_string();
    assert!(library.contains("\"Mine\"") && library.contains("Rust"));
    let e = p
        .call("delete_recipe", json!({ "name": "Mine" }))
        .unwrap_err();
    assert_eq!(e.code, "delete");
    p.allow(|a| a.delete = true);
    p.call("delete_recipe", json!({ "name": "Mine" })).unwrap();
    assert!(p.call("delete_recipe", json!({ "name": "Mine" })).is_err());
    // Not every computer has every network.
    let mut networks = peltit_ai::catalog::ITEMS.iter();
    let offered = networks.find(|i| i.is_offered());
    let e = p
        .call("install_network", json!({ "id": offered.unwrap().id }))
        .unwrap_err();
    assert_eq!(e.code, "download");
    let status = p.call("status", json!({})).unwrap();
    assert_eq!(status["may_delete"], true);
}

#[test]
fn every_tool_has_a_sound_schema_and_refuses_what_it_does_not_know() {
    let p = place();
    for spec in p.tools.specs() {
        assert_eq!(spec.schema["type"], "object", "{}", spec.name);
        for needed in spec.schema["required"].as_array().unwrap() {
            let fields = &spec.schema["properties"];
            assert!(
                fields.get(needed.as_str().unwrap()).is_some(),
                "{}",
                spec.name
            );
        }
        let e = p.call(&spec.name, json!({ "nonsense": 1 })).unwrap_err();
        assert_eq!(e.code, "arguments", "{}", spec.name);
        assert_eq!(
            p.call(&spec.name, json!("text")).unwrap_err().code,
            "arguments"
        );
    }
    assert_eq!(
        p.call("format_disk", json!({})).unwrap_err().code,
        "unknown"
    );
    // What a model must read before it begins stays small.
    let guide = p.call("pipeline_guide", json!({})).unwrap().to_string();
    assert!(guide.len() < 14_000, "{}", guide.len());
    for (query, word) in [("cage", "the"), ("как запечь карты", "карт")] {
        let help = p.call("search_help", json!({ "query": query })).unwrap();
        let text = help["articles"][0]["text"].as_str().unwrap();
        assert!(text.contains(word), "{query}");
    }
}

struct Script(Mutex<VecDeque<Reply>>, Mutex<Vec<Vec<Message>>>);

impl Script {
    fn new(replies: Vec<Reply>) -> Self {
        Self(Mutex::new(replies.into()), Mutex::default())
    }
}

impl Model for Script {
    fn reply(
        &self,
        messages: &[Message],
        _: &[Spec],
        _: &dyn Fn() -> bool,
    ) -> Result<Reply, ChatFault> {
        self.1.lock().unwrap().push(messages.to_vec());
        self.0.lock().unwrap().pop_front().ok_or(ChatFault::NotSet)
    }
}

fn asks(name: &str, arguments: Value) -> Reply {
    Reply {
        content: String::new(),
        calls: vec![ToolCall {
            id: "c".to_owned(),
            name: name.to_owned(),
            arguments,
        }],
    }
}

fn says(text: &str) -> Reply {
    Reply {
        content: text.to_owned(),
        calls: Vec::new(),
    }
}

/// Tools of another program, which are asked for.
struct Other;

impl Source for Other {
    fn specs(&self) -> Vec<Spec> {
        ["ping", "status"]
            .map(|name| Spec {
                name: name.to_owned(),
                description: String::new(),
                schema: json!({ "type": "object" }),
            })
            .to_vec()
    }

    fn asks(&self, _: &str) -> bool {
        true
    }

    fn call(&self, _: &str, _: &Value, _: &Call<'_>) -> Result<Value, Refusal> {
        Ok(json!("x".repeat(50_000)))
    }
}

#[test]
fn the_assistant_calls_tools_until_it_has_an_answer() {
    let p = place();
    let assistant = Assistant {
        sources: vec![Arc::new(p.tools.clone()), Arc::new(Other)],
        prompt: "prompt".to_owned(),
    };
    let model = Script::new(vec![
        asks("status", json!({})),
        asks("ping", json!({})),
        asks("ping", json!({})),
        asks("nothing", json!({})),
        says("Done."),
    ]);
    let mut messages = vec![Message::new(Role::User, "Go")];
    let turn = AtomicBool::new(false);
    // The first time the user says no.
    let agrees = |_: &ToolCall| turn.swap(true, Ordering::Relaxed);
    let heard = Mutex::new(0);
    let tell = |t: Told<'_>| {
        if matches!(t, Told::Message(_)) {
            *heard.lock().unwrap() += 1;
        }
    };
    assistant
        .answer(&model, &mut messages, &agrees, &|| true, &tell)
        .unwrap();
    assert_eq!(messages.len(), 10);
    assert_eq!(*heard.lock().unwrap(), 9);
    // A tool of PeltIt cannot be replaced by one of another program.
    assert!(messages[2].content.contains("may_delete"));
    assert!(messages[4].failed && messages[4].content.contains("declined"));
    assert!(messages[6].content.len() < 17_000);
    assert!(messages[8].content.contains("no tool called nothing"));
    assert_eq!(messages[9].content, "Done.");
    assert_eq!(model.1.lock().unwrap()[0][0].role, Role::System);
}

#[test]
fn an_endless_or_cancelled_answer_ends_with_a_sound_conversation() {
    let p = place();
    let assistant = Assistant {
        sources: vec![Arc::new(p.tools.clone())],
        prompt: String::new(),
    };
    let model = Script::new(vec![asks("status", json!({})); 100]);
    let mut messages = vec![Message::new(Role::User, "Go")];
    let done = assistant.answer(&model, &mut messages, &|_| true, &|| true, &|_| {});
    assert_eq!(done, Err(ChatFault::Endless));
    // The next question still has its beginning, and no result lost its call.
    let last = model.1.lock().unwrap().last().unwrap().clone();
    assert_eq!(last[1].role, Role::User);

    let model = Script::new(vec![asks("status", json!({}))]);
    let mut messages = vec![Message::new(Role::User, "Go")];
    let on = AtomicBool::new(true);
    let tell = |t: Told<'_>| {
        if matches!(t, Told::Starts(_)) {
            on.store(false, Ordering::Relaxed);
        }
    };
    let go_on = || on.load(Ordering::Relaxed);
    let done = assistant.answer(&model, &mut messages, &|_| true, &go_on, &tell);
    assert_eq!(done, Err(ChatFault::Cancelled));
    assert_eq!(messages.len(), 3);
    assert!(messages[2].failed && messages[2].answers == "c");
}

struct Window(Open, AtomicBool);

impl Host for Window {
    fn open(&self) -> Open {
        self.0.clone()
    }

    fn propose(&self, old: Project, new: Project, _: &Call<'_>) -> Result<(), Refusal> {
        assert!(old == self.0.graph && new != old);
        if self.1.load(Ordering::Relaxed) {
            Ok(())
        } else {
            Err(Refusal::new("declined", "no"))
        }
    }
}

#[test]
fn a_change_of_the_open_project_is_proposed() {
    let mut p = place();
    let window = Arc::new(Window(Open::default(), AtomicBool::new(false)));
    p.tools.host = Some(window.clone());
    let changes = json!({ "changes": [{ "do": "add", "op": "model" }] });
    let e = p.call("edit_pipeline", changes.clone()).unwrap_err();
    assert_eq!(e.code, "declined");
    window.1.store(true, Ordering::Relaxed);
    assert_eq!(p.call("edit_pipeline", changes).unwrap()["accepted"], true);
    assert!(p.call("read_project", json!({})).is_ok());
}

#[test]
fn conversations_are_kept_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = chats::Chat::new();
    first
        .messages
        .push(Message::new(Role::User, "Запеки меч\nи щит"));
    first.touch();
    assert_eq!(first.title, "Запеки меч");
    first.changed = 5;
    chats::save(dir.path(), &first).unwrap();
    let second = chats::Chat {
        id: "b2".to_owned(),
        changed: 9,
        ..Default::default()
    };
    chats::save(dir.path(), &second).unwrap();
    std::fs::write(dir.path().join("broken.json"), "{").unwrap();
    assert_eq!(chats::list(dir.path()), [second, first.clone()]);
    chats::delete(dir.path(), &first.id).unwrap();
    assert_eq!(chats::list(dir.path()).len(), 1);
    assert!(chats::delete(dir.path(), "../settings").is_err());
}
