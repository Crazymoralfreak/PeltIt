// SPDX-License-Identifier: Apache-2.0

//! The page of the assistant, with a language model and a server of tools
//! that are both played by the tests.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};

use peltit_settings::{Permit, Server};
use serde_json::{Value, json};

use super::*;
use crate::assistant_setup::SetupNews;

/// A language model that says these things in turn, and lists `small` and
/// `large`. What it is asked comes out of the receiver.
fn model(answers: Vec<Value>) -> (String, Receiver<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let (send, heard) = channel();
    std::thread::spawn(move || {
        let mut answers = answers.into_iter();
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let (mut first, mut length) = (String::new(), 0);
            reader.read_line(&mut first).unwrap();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let answer = if first.contains("/models") {
                json!({ "data": [{ "id": "large" }, { "id": "small" }] })
            } else {
                let _ = send.send(serde_json::from_slice(&body).unwrap());
                let Some(answer) = answers.next() else {
                    // It thinks for ever.
                    std::mem::forget(reader);
                    continue;
                };
                json!({ "choices": [{ "message": answer }] })
            };
            let text = answer.to_string();
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", text.len());
            let _ = reader.get_mut().write_all((head + &text).as_bytes());
        }
    });
    (url, heard)
}

fn calls(name: &str, arguments: &Value) -> Value {
    let function = json!({ "name": name, "arguments": arguments.to_string() });
    json!({ "content": null, "tool_calls": [{ "id": "1", "function": function }] })
}

fn talks_to(w: &mut Harness<'_, PeltItApp>, url: &str) {
    let app = w.state_mut();
    app.settings.chat.url = url.to_owned();
    app.settings.chat.model = "small".to_owned();
    app.page = Page::Assistant;
    w.run_steps(3);
}

fn say(w: &mut Harness<'_, PeltItApp>, text: &str) {
    let ctx = w.ctx.clone();
    w.state_mut().ask_assistant(&ctx, text);
}

fn silent(w: &mut Harness<'_, PeltItApp>) {
    until(w, |a| !a.assistant.busy());
    wait(w);
    w.run_steps(3);
}

#[test]
fn a_question_is_answered_and_the_chat_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (url, heard) = model(vec![
        calls("read_project", &json!({})),
        json!({ "content": "The project is **empty**." }),
    ]);
    let mut w = window_in(dir.path());
    talks_to(&mut w, &url);
    w.get_by_label("Ask, or say what to do").click();
    w.run_steps(3);
    w.event(egui::Event::Text("What is open?".into()));
    w.run_steps(2);
    w.key_press(egui::Key::Enter);
    w.run_steps(2);
    silent(&mut w);
    let first = heard.recv().unwrap();
    assert_eq!(first["model"], "small");
    assert_eq!(first["messages"][1]["content"], "What is open?");
    assert!(first["tools"].as_array().unwrap().len() > 10);
    let messages = &w.state().assistant.chat.messages;
    assert_eq!(messages.len(), 4, "{messages:?}");
    assert_eq!(messages[0].content, "What is open?");
    assert!(!messages[2].failed && w.state().assistant.input.is_empty());
    w.get_by_label("Reads the project");
    // Another window finds the chat.
    drop(w);
    let mut w = window_in(dir.path());
    talks_to(&mut w, &url);
    w.get_by_label("Chats").click();
    w.run_steps(3);
    w.get_by_label_contains("What is open?: ").click();
    w.run_steps(3);
    assert_eq!(w.state().assistant.chat.messages.len(), 4);
    w.get_by_label("Delete the chat: What is open?").click();
    w.run_steps(10);
    w.get_by_label("Remove").click();
    w.run_steps(3);
    assert!(w.state().assistant.chat.messages.is_empty());
    // The last writes are waited for.
    drop(w);
    let left = std::fs::read_dir(Paths::portable_in(dir.path()).chats_dir());
    assert_eq!(left.unwrap().count(), 0);
}

/// Nothing changes without a yes, and a yes is one step of the history.
#[test]
fn a_change_is_only_proposed() {
    let dir = tempfile::tempdir().unwrap();
    let add = json!({ "changes": [
        { "do": "add", "op": "model", "as": "m" },
        { "do": "add", "op": "unwrap", "after": ["m"] },
    ] });
    let done = json!({ "content": "Done." });
    let (url, heard) = model(vec![
        calls("edit_pipeline", &add),
        done.clone(),
        calls("edit_pipeline", &add),
        done.clone(),
        calls("edit_pipeline", &add),
        done,
    ]);
    let mut w = window_in(dir.path());
    talks_to(&mut w, &url);
    let proposed = |a: &PeltItApp| a.assistant.proposal().is_some() || !a.assistant.busy();

    say(&mut w, "Build it");
    until(&mut w, proposed);
    w.run_steps(5);
    assert!(w.state().asset.history.now().is_empty());
    w.get_by_label("Decline").click();
    w.run_steps(3);
    silent(&mut w);
    assert!(w.state().asset.history.now().is_empty());
    heard.recv().unwrap();
    let told = heard.recv().unwrap()["messages"][3]["content"].to_string();
    assert!(told.contains("declined"), "{told}");

    say(&mut w, "Again");
    until(&mut w, proposed);
    w.run_steps(5);
    w.get_by_label("Accept").click();
    w.run_steps(3);
    silent(&mut w);
    assert_eq!(w.state().asset.history.now().nodes().len(), 2);
    w.state_mut().page = Page::Asset;
    w.run_steps(3);
    w.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    w.run_steps(3);
    assert!(w.state().asset.history.now().is_empty());

    // The user works on while a proposal waits: theirs is not overwritten.
    w.state_mut().page = Page::Assistant;
    say(&mut w, "Again");
    until(&mut w, proposed);
    w.state_mut().asset.history.change(|p| {
        p.add(
            peltit_project::Op::Repair {
                what: Default::default(),
            },
            [0.0; 2],
        );
    });
    w.run_steps(5);
    w.get_by_label("Accept").click();
    w.run_steps(3);
    silent(&mut w);
    assert_eq!(w.state().asset.history.now().nodes().len(), 1);
}

#[test]
fn an_answer_can_be_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let (url, heard) = model(Vec::new());
    let mut w = window_in(dir.path());
    talks_to(&mut w, &url);
    say(&mut w, "Think");
    heard.recv().unwrap();
    w.run_steps(3);
    let start = std::time::Instant::now();
    w.get_by_label("Stop").click();
    w.run_steps(2);
    silent(&mut w);
    assert!(start.elapsed().as_secs() < 5);
    w.get_by_label("Stopped.");
    w.get_by_label("Try again");
}

#[test]
fn a_server_elsewhere_needs_a_yes() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    talks_to(&mut w, "https://models.example/v1");
    w.get_by_label("Messages and details of the project go to models.example.");
    say(&mut w, "Hello");
    silent(&mut w);
    w.get_by_label_contains("models.example is not on this computer");
}

#[test]
fn the_model_is_chosen_from_what_the_server_has() {
    let dir = tempfile::tempdir().unwrap();
    let (url, _heard) = model(Vec::new());
    let mut w = window_in(dir.path());
    w.state_mut().page = Page::Assistant;
    w.run();
    w.get_by_label("Choose a model").click();
    w.run();
    w.state_mut().settings.chat.url = url;
    w.run_steps(3);
    w.get_by_label("Find models").click();
    w.run_steps(2);
    until(&mut w, |a| a.assistant.setup.is_settled());
    w.run_steps(3);
    assert_eq!(w.state().settings.chat.model, "large");
    w.get_by_label("small").click();
    w.run_steps(3);
    assert_eq!(w.state().settings.chat.model, "small");
    // The key goes into the keyring, not into the settings.
    let secret = egui::accesskit::Role::PasswordInput;
    w.get_by_role_and_label(secret, "Key").click();
    w.run_steps(2);
    w.event(egui::Event::Text("s3cret-key".into()));
    w.run_steps(2);
    w.get_by_label("Keep the key").click();
    w.run_steps(2);
    until(&mut w, |a| a.assistant.setup.has_key());
    // An answer from before it was kept comes late.
    let late = SetupNews::Key("127.0.0.1".into(), Ok(false));
    let ctx = w.ctx.clone();
    w.state_mut().take_setup(&ctx, late);
    w.run_steps(2);
    w.get_by_label("Remove the key");
    let kept = serde_json::to_string(&w.state().settings).unwrap();
    assert!(!kept.contains("s3cret-key"));
    let id = peltit_secrets::SecretId::ChatKey("127.0.0.1".into());
    let key = w.state().assistant.secrets.get(&id).unwrap();
    assert_eq!(key.as_deref(), Some("s3cret-key"));
}

/// Not a test: the program that the next one starts.
#[test]
#[ignore = "a server for the other tests"]
fn a_server_of_tools() {
    let Ok(folder) = std::env::var("PELTIT_TEST_SERVER") else {
        return;
    };
    let app = PeltItApp::new(None, Settings::default(), None);
    let tools = peltit_tools::Tools {
        paths: Paths::portable_in(std::path::Path::new(&folder)),
        ai: Arc::clone(&app.networks.ai),
        runner: Arc::new(std::sync::Mutex::new(peltit_work::run::Runner::new(
            Arc::clone(&app.networks.ai),
        ))),
        agents: Arc::new(Default::default),
        host: None,
    };
    peltit_mcp::serve(&tools, std::io::stdin().lock(), std::io::stdout());
}

#[test]
fn a_tool_of_another_program_is_used_with_a_yes() {
    let dir = tempfile::tempdir().unwrap();
    let use_it = calls("Other__search_help", &json!({ "query": "seam" }));
    let done = json!({ "content": "Found." });
    let (url, heard) = model(vec![use_it.clone(), done.clone(), use_it, done]);
    let mut w = window_in(dir.path());
    talks_to(&mut w, &url);
    let server = Server {
        id: "other".into(),
        name: "Other".into(),
        on: true,
        command: std::env::current_exe().unwrap().display().to_string(),
        args: ["a_server_of_tools", "--ignored", "--nocapture"]
            .map(str::to_owned)
            .into(),
        env: vec!["PELTIT_TEST_SERVER".into()],
        ..Server::default()
    };
    let secret = peltit_mcp::secret(&server, Some("PELTIT_TEST_SERVER"));
    let folder = dir.path().display().to_string();
    w.state().assistant.secrets.set(&secret, &folder).unwrap();
    w.state_mut().settings.servers.push(server);
    w.run_steps(2);

    say(&mut w, "Look for it there");
    until(&mut w, |a| a.assistant.asks() || !a.assistant.busy());
    w.run_steps(5);
    w.get_by_label("Allow “search_help” in “Other”?");
    w.get_by_label("Always allow").click();
    w.run_steps(3);
    silent(&mut w);
    let servers = &w.state().settings.servers;
    assert_eq!(servers[0].tools["search_help"], Permit::Allow);
    heard.recv().unwrap();
    let second = heard.recv().unwrap();
    let told = second["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(told["role"], "tool");
    assert!(told["content"].as_str().unwrap().len() > 100, "{told}");
    // Now it is not asked again.
    say(&mut w, "Once more");
    silent(&mut w);
    assert_eq!(w.state().assistant.chat.messages.len(), 8);

    // The setup shows what it can do.
    w.get_by_label("Set up").click();
    w.run_steps(5);
    w.get_by_label_contains("Tools: ");
}

#[test]
fn a_server_is_added_and_removed_in_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    w.state_mut().page = Page::Assistant;
    w.state_mut().assistant.setup_open = true;
    w.run();
    w.get_by_label("Add a server").scroll_to_me();
    w.run_steps(20);
    w.get_by_label("Add a server").click();
    w.run_steps(20);
    let write = |w: &mut Harness<'_, PeltItApp>, field: &str, text: &str| {
        let role = if field == "Value" {
            egui::accesskit::Role::PasswordInput
        } else {
            egui::accesskit::Role::TextInput
        };
        w.get_by_role_and_label(role, field).click();
        w.run_steps(2);
        w.event(egui::Event::Text(text.into()));
        w.run_steps(2);
    };
    write(&mut w, "Name", "Mine");
    write(&mut w, "Command", "no-such-program-here");
    w.get_by_label("Add a variable").click();
    w.run_steps(3);
    write(&mut w, "Name of the variable", "TOKEN");
    write(&mut w, "Value", "s3cret");
    w.get_by_label("Save").click();
    w.run_steps(3);
    until(&mut w, |a| {
        !a.settings.servers.is_empty() && a.assistant.setup.is_settled()
    });
    wait(&mut w);
    w.run_steps(5);
    w.get_by_label_contains("The program did not start");
    let kept = serde_json::to_string(&w.state().settings).unwrap();
    assert!(kept.contains("TOKEN") && !kept.contains("s3cret"));
    w.get_by_label("Remove: Mine").click();
    w.run_steps(20);
    w.get_by_label("Remove").click();
    w.run_steps(5);
    assert!(w.state().settings.servers.is_empty());
}

#[test]
fn the_tour_of_the_assistant_leaves_nothing() {
    for language in ["en", "ru"] {
        let dir = tempfile::tempdir().unwrap();
        let mut w = window_in(dir.path());
        w.state_mut().settings.language = language.into();
        w.state_mut().page = Page::Asset;
        w.state_mut().assistant.input = "mine".into();
        w.run_steps(3);
        w.state_mut().start_tour(tour::Course::Assistant);
        w.run_steps(40);
        let tr = Localizer::new(language_of(&settings(language, "dark")));
        let step = |w: &Harness<'_, PeltItApp>| w.state().tour.as_ref().map(|t| t.step);
        let press = |w: &mut Harness<'_, PeltItApp>, key: &str| {
            w.get_by_label(&tr.tr(key)).click();
            w.run_steps(40);
        };
        assert_eq!(step(&w), Some(0));
        let tab = egui::accesskit::Role::Tab;
        w.get_by_role_and_label(tab, &tr.tr("page-assistant"))
            .click();
        w.run_steps(40);
        assert_eq!(step(&w), Some(1));
        press(&mut w, "chat-example-sharper");
        until(&mut w, |a| a.tour.as_ref().is_some_and(|t| t.step == 2));
        w.run_steps(40);
        press(&mut w, "chat-accept");
        until(&mut w, |a| a.tour.as_ref().is_some_and(|t| t.step == 3));
        w.run_steps(40);
        press(&mut w, "chat-setup");
        assert_eq!(step(&w), Some(4));
        press(&mut w, "tour-finish");
        assert_eq!(step(&w), None);
        assert!(w.state().settings.tours["assistant"].passed);
        assert!(w.state().asset.history.now().is_empty());
        assert!(w.state().assistant.chat.messages.is_empty());
        assert_eq!(w.state().assistant.input, "mine");
        assert!(!Paths::portable_in(dir.path()).chats_dir().exists());
    }
}

#[test]
#[ignore = "draws pictures for a person to look at"]
fn assistant_pictures() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    let shots = [
        ("chat-first", "ru", "light", [1440.0, 900.0]),
        ("chat-empty", "en", "dark", [1440.0, 900.0]),
        ("chat-talk", "ru", "dark", [1440.0, 900.0]),
        ("chat-propose", "ru", "light", [1440.0, 900.0]),
        ("chat-small", "ru", "dark", [960.0, 600.0]),
        ("chat-setup", "ru", "light", [1440.0, 1500.0]),
        ("chat-server", "en", "dark", [1440.0, 900.0]),
        ("chat-tour", "ru", "dark", [1440.0, 900.0]),
    ];
    std::thread::scope(|scope| {
        for (name, language, theme, size) in shots {
            let out = &out;
            scope.spawn(move || picture(out, name, language, theme, size));
        }
    });
}

fn picture(out: &std::path::Path, name: &str, language: &str, theme: &str, size: [f32; 2]) {
    use peltit_ai::chat::{Message, Role, ToolCall};
    let settings = settings(language, theme);
    let mut w = Harness::builder()
        .with_size(size)
        .with_max_steps(30)
        .wgpu()
        .build_eframe(|_| PeltItApp::new(None, settings, None));
    let ctx = w.ctx.clone();
    w.step();
    let app = w.state_mut();
    app.page = Page::Assistant;
    if name != "chat-first" {
        app.settings.chat.url = "http://localhost:11434/v1".into();
        app.settings.chat.model = "qwen3:14b".into();
    }
    if matches!(name, "chat-talk" | "chat-small") {
        let call = |id: &str, name: &str| ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: json!({}),
        };
        let told = |id: &str, failed| Message {
            answers: id.into(),
            failed,
            ..Message::new(Role::Tool, "{\"error\":\"the folder is not open\"}")
        };
        app.assistant.chat.messages = vec![
            Message::new(
                Role::User,
                "Что не так с последним запеканием и как это исправить?",
            ),
            Message {
                calls: vec![call("1", "read_project"), call("2", "file_info")],
                ..Message::new(Role::Assistant, "")
            },
            told("1", false),
            told("2", true),
            Message::new(
                Role::Assistant,
                "Лучи не нашли High-Poly у **2,4 %** точек, почти все они на ручке.\n\n\
                 1. Откройте тепловую карту.\n2. Возьмите кисть Cage и увеличьте расстояние у ручки.\n\
                 3. Запустите `черновое` запекание.\n\nСделать расстояние больше для всей модели?",
            ),
            Message::new(Role::User, "Да"),
        ];
    } else if name == "chat-propose" {
        let step = 1;
        app.settings
            .tours
            .entry("assistant".into())
            .or_default()
            .step = step;
        app.start_tour(tour::Course::Assistant);
        app.tour = None;
        app.ask_assistant(&ctx, "Сделай карты вдвое больше");
        until(&mut w, |a| a.assistant.proposal().is_some());
    } else if matches!(name, "chat-setup" | "chat-server") {
        app.assistant.setup_open = true;
        app.settings.agents.folders = vec!["D:/Art/Sword".into()];
        app.settings.servers.push(Server {
            id: "b".into(),
            name: "Blender".into(),
            command: "uvx".into(),
            args: vec!["blender-mcp".into()],
            env: vec!["TOKEN".into()],
            ..Server::default()
        });
        if name == "chat-server" {
            w.run_steps(5);
            let button = "Change: Blender";
            w.get_by_label(button).scroll_to_me();
            w.run_steps(20);
            w.get_by_label(button).click();
        }
    } else if name == "chat-tour" {
        app.settings
            .tours
            .entry("assistant".into())
            .or_default()
            .step = 1;
        app.start_tour(tour::Course::Assistant);
    }
    w.run_steps(40);
    let image = w.render().unwrap();
    image.save(out.join(format!("{name}.png"))).unwrap();
}
