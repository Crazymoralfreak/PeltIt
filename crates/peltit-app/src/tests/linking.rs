// SPDX-License-Identifier: Apache-2.0

//! Blender, played by a client of its own, and PixelIt, played by files that
//! appear where it writes them.

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use peltit_graph::Channel;
use peltit_texture::Image;
use tungstenite::{Message, WebSocket};

use super::*;
use crate::link::State;
use crate::touch_up::Wish;

type Win = Harness<'static, PeltItApp>;
type Client = WebSocket<TcpStream>;

fn linked(dir: &Path) -> Win {
    let mut w = window_in(dir);
    w.state_mut().link.card = Some(dir.join("link.json"));
    // The way of the user: the button of the page, then the switch.
    w.get_by_label("Blender").click();
    w.run();
    w.get_by_label("Take from Blender").click();
    w.run_steps(3);
    assert_eq!(w.state().asset.link, State::Waits);
    w.key_press(egui::Key::Escape);
    w.run_steps(3);
    assert!(!w.state().link.open);
    w
}

fn join(w: &mut Win, dir: &Path) -> Client {
    let card = std::fs::read(dir.join("link.json")).unwrap();
    let card: serde_json::Value = serde_json::from_slice(&card).unwrap();
    let port = card["port"].as_u64().unwrap() as u16;
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let url = format!("ws://127.0.0.1:{port}/");
    let mut client = tungstenite::client(url, stream).unwrap().0;
    let hello = serde_json::json!({
        "protocol": peltit_live::PROTOCOL, "key": card["key"], "program": "Blender 5.3",
    });
    client.send(Message::text(hello.to_string())).unwrap();
    assert!(client.read().unwrap().to_string().contains("welcome"));
    until(w, |a| a.asset.link == State::Joined);
    client
}

/// Sends as Blender does, on a thread, while the window goes on.
fn send(
    client: Client,
    header: serde_json::Value,
    parts: Vec<Vec<u8>>,
) -> Receiver<(Client, String)> {
    let (tell, answer) = channel();
    std::thread::spawn(move || {
        let mut client = client;
        client.send(Message::text(header.to_string())).unwrap();
        for part in parts {
            client.send(Message::binary(part)).unwrap();
        }
        let said = client.read().unwrap().to_string();
        let _ = tell.send((client, said));
    });
    answer
}

fn told(
    w: &mut Win,
    client: Client,
    header: serde_json::Value,
    parts: Vec<Vec<u8>>,
) -> (Client, String) {
    let answer = send(client, header, parts);
    let start = std::time::Instant::now();
    loop {
        if let Ok(done) = answer.try_recv() {
            // What it leads to is awaited as well.
            for _ in 0..4 {
                w.run_steps(3);
                until(w, |a| {
                    let asset = &a.asset;
                    asset.jobs.is_empty()
                        && asset.uv.progress().is_none()
                        && asset.bake.progress().is_none()
                });
            }
            return done;
        }
        assert!(start.elapsed().as_secs() < 120, "no answer");
        std::thread::sleep(std::time::Duration::from_millis(5));
        w.step();
    }
}

fn model(slot: &str, live: bool, bytes: &[u8]) -> serde_json::Value {
    serde_json::json!({
        "type": "model", "slot": slot, "name": "My: crate", "live": live, "bytes": bytes.len(),
    })
}

/// The same model, a bit wider, with the same points in the same order.
fn wider(bytes: &[u8]) -> Vec<u8> {
    let size = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let json: serde_json::Value = serde_json::from_slice(&bytes[20..20 + size(12)]).unwrap();
    let start = 20 + size(12) + 8;
    let mut out = bytes.to_vec();
    for mesh in json["meshes"].as_array().unwrap() {
        for part in mesh["primitives"].as_array().unwrap() {
            let accessor =
                &json["accessors"][part["attributes"]["POSITION"].as_u64().unwrap() as usize];
            let view = &json["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
            let offset = |v: &serde_json::Value| v["byteOffset"].as_u64().unwrap_or(0) as usize;
            let from = start + offset(view) + offset(accessor);
            let step = view["byteStride"].as_u64().unwrap_or(12) as usize;
            for i in 0..accessor["count"].as_u64().unwrap() as usize {
                let at = from + i * step;
                let x = f32::from_le_bytes(out[at..at + 4].try_into().unwrap());
                out[at..at + 4].copy_from_slice(&(x * 1.25).to_le_bytes());
            }
        }
    }
    out
}

fn width(w: &Win, slot: Slot) -> f32 {
    let scene = &w.state().asset.model(slot).unwrap().scene;
    let points = scene.parts.iter().flat_map(|p| &p.points);
    let ends = points.fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
    ends.1 - ends.0
}

#[test]
fn a_model_of_blender_changes_and_keeps_its_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = linked(dir.path());
    let client = join(&mut w, dir.path());
    let bytes = std::fs::read(model_file(dir.path(), "model.glb", "x.glb")).unwrap();

    let (client, said) = told(
        &mut w,
        client,
        model("low", false, &bytes),
        vec![bytes.clone()],
    );
    assert!(said.contains("taken"), "{said}");
    let source = w.state().asset.history.now().source(Slot::Low).unwrap();
    assert!(
        source.path.starts_with(dir.path()),
        "{}",
        source.path.display()
    );
    assert!(source.path.ends_with("My_ crate_low.glb"));

    // A new UV by the user, then the model changes in Blender.
    w.state_mut().asset.start_uv(peltit_uv::Cut::default());
    w.step();
    wait(&mut w);
    assert!(w.state().asset.unwrapped().is_some());
    let project = w.state().asset.history.now().clone();
    let old = width(&w, Slot::Low);
    let new = wider(&bytes);
    let (client, said) = told(&mut w, client, model("low", true, &new), vec![new.clone()]);
    assert!(said.contains("taken"), "{said}");
    assert!(width(&w, Slot::Low) / old > 1.05);
    assert_eq!(w.state().asset.history.now(), &project);
    assert!(w.state().asset.unwrapped().is_some());

    // What is no model leaves the one that is there in its place.
    let (client, said) = told(
        &mut w,
        client,
        model("low", true, b"junk"),
        vec![b"junk".to_vec()],
    );
    assert!(said.contains("damaged"), "{said}");
    assert!(w.state().asset.model(Slot::Low).is_some());
    let (client, said) = told(&mut w, client, model("low", true, &new), vec![new.clone()]);
    assert!(said.contains("taken"), "{said}");
    assert!(w.state().asset.troubles[Slot::Low as usize].is_none());

    // A tour has a model of its own, which Blender must not touch.
    w.state_mut().start_tour(tour::Course::Import);
    w.run_steps(4);
    let (client, said) = told(&mut w, client, model("low", true, &new), vec![new.clone()]);
    assert!(said.contains("busy"), "{said}");
    w.state_mut().end_tour();
    w.run_steps(4);
    let (client, said) = told(
        &mut w,
        client,
        model("low", true, &bytes),
        vec![bytes.clone()],
    );
    assert!(said.contains("taken"), "{said}");
    assert!((width(&w, Slot::Low) - old).abs() < 0.001);

    // Another project was opened: only what is sent on purpose comes in.
    let ctx = w.ctx.clone();
    w.state_mut()
        .asset
        .replace(&ctx, peltit_project::History::default(), None);
    w.run_steps(3);
    let (client, said) = told(&mut w, client, model("low", true, &new), vec![new.clone()]);
    assert!(said.contains("not_linked"), "{said}");
    assert!(w.state().asset.history.now().is_empty());
    let (client, said) = told(&mut w, client, model("high", false, &new), vec![new]);
    assert!(said.contains("taken"), "{said}");
    assert!(w.state().asset.model(Slot::High).is_some());

    drop(client);
    until(&mut w, |a| a.asset.link == State::Waits);
    w.state_mut().settings.link.on = false;
    w.run_steps(3);
    assert_eq!(w.state().asset.link, State::Off);
    assert!(!dir.path().join("link.json").exists());
}

#[test]
fn maps_are_baked_again_after_a_change() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = linked(dir.path());
    let client = join(&mut w, dir.path());
    let bytes = std::fs::read(model_file(dir.path(), "model.glb", "x.glb")).unwrap();
    let (client, _) = told(
        &mut w,
        client,
        model("high", false, &bytes),
        vec![bytes.clone()],
    );
    let (client, _) = told(
        &mut w,
        client,
        model("low", false, &bytes),
        vec![bytes.clone()],
    );
    w.state_mut().asset.start_uv(peltit_uv::Cut::default());
    w.step();
    wait(&mut w);
    w.state_mut().asset.start_bake(true);
    w.step();
    wait(&mut w);
    let stamp = |w: &Win| w.state().asset.fitting().map(|b| b.stamp);
    let first = stamp(&w);
    assert!(first.is_some());
    let new = wider(&bytes);
    let (client, _) = told(&mut w, client, model("low", true, &new), vec![new.clone()]);
    until(&mut w, |a| a.asset.fitting().is_some());
    assert_ne!(stamp(&w), first);
    // Only if the user wants it.
    w.state_mut().settings.link.rebake = false;
    let (_client, _) = told(&mut w, client, model("low", true, &bytes), vec![bytes]);
    w.run_steps(10);
    assert!(w.state().asset.fitting().is_none());
}

#[test]
fn a_material_of_blender_gets_into_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = linked(dir.path());
    let client = join(&mut w, dir.path());
    let mut image = Image::new(8, 8, 3);
    image.data.fill(30000);
    let png = image.to_png().unwrap();
    let header = serde_json::json!({
        "type": "material", "name": "Old/paint",
        "maps": [{ "channel": "base_color", "bytes": png.len() }],
    });
    let (client, said) = told(&mut w, client, header.clone(), vec![png.clone()]);
    assert!(said.contains("taken"), "{said}");
    until(&mut w, |a| {
        let library = a.shelf.library.as_ref();
        library.is_some_and(|l| l.list().iter().any(|e| e.material.name == "Old/paint"))
    });
    let bad = vec![0; png.len()];
    let (_client, said) = told(&mut w, client, header, vec![bad]);
    assert!(said.contains("damaged"), "{said}");
}

/// A program that takes a file and ends at once.
fn stand_in() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\where.exe")
    } else {
        "/usr/bin/true".into()
    }
}

fn settled(w: &mut Win) {
    for _ in 0..4 {
        w.run_steps(3);
        until(w, |a| {
            !a.asset.dress.working() && a.asset.dress.behind() == 0
        });
    }
}

fn save(to: &Path, value: u16) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    let mut image = Image::new(16, 16, 3);
    image.data.fill(value);
    image.write_png(to, true).unwrap();
}

#[test]
fn a_map_goes_to_pixelit_and_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    open(
        &mut w,
        vec![model_file(dir.path(), "model.glb", "crate_low.glb")],
    );
    let mine = dir.path().join("paint.png");
    save(&mine, 10000);
    let before = std::fs::read(&mine).unwrap();
    let graph = peltit_graph::Graph::default();
    let area = peltit_project::Area::All;
    w.state_mut().asset.put_on("One".into(), graph, area);
    w.state_mut()
        .asset
        .channel_image(Channel::BaseColor, mine.clone());
    settled(&mut w);

    // Where PixelIt is not found, the user is asked where it is.
    w.state_mut().settings.pixelit = None;
    if peltit_system::find_pixelit(None).is_none() {
        w.state_mut().asset.touch = Some(Wish::Image(Channel::BaseColor));
        w.run_steps(3);
        w.get_by_label("PixelIt was not found");
        w.state_mut().pixelit_picked(Some(stand_in()));
    } else {
        w.state_mut().settings.pixelit = Some(stand_in());
        w.state_mut().asset.touch = Some(Wish::Image(Channel::BaseColor));
    }
    let image = |a: &PeltItApp| {
        let layer = a.asset.worn().last()?;
        match crate::material_card::source(&layer.graph, Channel::BaseColor)?.1 {
            peltit_graph::Op::Image { path, .. } => Some(path.clone()),
            _ => None,
        }
    };
    until(&mut w, |a| image(a).is_some_and(|p| p != mine));
    settled(&mut w);
    let copy = image(w.state()).unwrap();
    assert!(peltit_work::touch::is_copy(&copy) && copy.starts_with(dir.path()));
    let skin = w.state().asset.dress.skin().cloned().unwrap();
    // PixelIt saves beside the original.
    save(&copy.with_file_name("PixelIt").join("paint.png"), 50000);
    until(&mut w, |a| a.asset.dress.files == 1);
    settled(&mut w);
    let new = w.state().asset.dress.skin().cloned().unwrap();
    assert!(!Arc::ptr_eq(&skin, &new));
    assert_eq!(Image::read(&copy).unwrap().data[0], 50000);
    assert_eq!(std::fs::read(&mine).unwrap(), before);

    // A map of all layers comes back as a layer on top, one step to undo.
    w.state_mut().asset.touch = Some(Wish::Whole(Channel::Roughness));
    until(&mut w, |a| a.asset.worn().len() == 2);
    settled(&mut w);
    assert_eq!(w.state().asset.dress.picked, 1);
    assert_eq!(w.state().asset.worn()[1].name, "Roughness from PixelIt");
    // Another project hears nothing of these files any more.
    let ctx = w.ctx.clone();
    w.state_mut()
        .asset
        .replace(&ctx, peltit_project::History::default(), None);
    w.run_steps(3);
    let files = w.state().asset.dress.files;
    save(&copy, 20000);
    std::thread::sleep(std::time::Duration::from_millis(700));
    w.run_steps(5);
    assert_eq!(w.state().asset.dress.files, files);
}

/// What Blender installs is a whole extension.
#[test]
fn the_addon_is_written_as_blender_wants_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    let bytes = crate::link::addon().unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    assert!(zip.by_name("blender_manifest.toml").is_ok());
    assert!(zip.by_name("__init__.py").is_ok());
    // Every file of the folder is in it.
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blender/peltit_link");
    let files = std::fs::read_dir(folder).unwrap().flatten();
    let files = files.filter(|f| f.path().is_file()).count();
    assert_eq!(zip.len(), files);
    w.run();
}

/// Ends with the test, whatever becomes of it.
struct Program(std::process::Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "needs Blender in PELTIT_BLENDER"]
fn a_real_blender_is_linked() {
    let program = std::env::var_os("PELTIT_BLENDER").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let addon = dir.path().join(crate::link::ADDON_FILE);
    std::fs::write(&addon, crate::link::addon().unwrap()).unwrap();
    // Nothing of the user's own Blender is touched.
    let blender = || {
        let mut c = std::process::Command::new(&program);
        c.env("BLENDER_USER_RESOURCES", dir.path().join("blender"));
        c.env("PELTIT_LINK", dir.path().join("link.json"));
        c
    };
    let check = blender()
        .args(["--command", "extension", "validate"])
        .arg(&addon)
        .output()
        .unwrap();
    println!("{}", String::from_utf8_lossy(&check.stdout));
    assert!(check.status.success());
    let install = blender()
        .args([
            "--command",
            "extension",
            "install-file",
            "-r",
            "user_default",
            "--enable",
        ])
        .arg(&addon)
        .output()
        .unwrap();
    println!("{}", String::from_utf8_lossy(&install.stdout));
    assert!(install.status.success());

    let mut w = linked(dir.path());
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blender/check.py");
    let _blender = Program(
        blender()
            .args(["--background", "--factory-startup", "--python"])
            .arg(script)
            .arg("--")
            .arg(dir.path())
            .spawn()
            .unwrap(),
    );
    let log = dir.path().join("log.txt");
    let read = || std::fs::read_to_string(&log).unwrap_or_default();
    let said = |what: &str| {
        let log = read();
        assert!(!log.contains("FAILED"), "{log}");
        log.contains(what)
    };
    until(&mut w, |_| said("wait bake"));
    println!("{}", read());
    let app = w.state();
    assert_eq!(
        app.asset.model(Slot::High).unwrap().scene.triangles(),
        65024
    );
    assert!(app.asset.model(Slot::Low).is_some());
    until(&mut w, |a| {
        let library = a.shelf.library.as_ref();
        library.is_some_and(|l| l.list().iter().any(|e| e.material.name == "Red paint"))
    });
    w.state_mut().asset.start_bake(true);
    until(&mut w, |a| a.asset.fitting().is_some());
    let project = w.state().asset.history.now().clone();
    let old = width(&w, Slot::Low);

    std::fs::write(dir.path().join("edit"), "").unwrap();
    until(&mut w, |_| said("wait again"));
    until(&mut w, |a| a.asset.fitting().is_some());
    assert!((width(&w, Slot::Low) / old - 1.5).abs() < 0.01);
    w.state_mut().settings.link.on = false;
    until(&mut w, |_| said("lost"));
    w.state_mut().settings.link.on = true;
    until(&mut w, |_| said("done"));
    until(&mut w, |a| a.asset.fitting().is_some());
    assert!((width(&w, Slot::Low) / old - 0.75).abs() < 0.01);
    assert_eq!(w.state().asset.history.now(), &project);
    println!("{}", read());
}

#[test]
#[ignore = "needs an installed PixelIt"]
fn a_real_pixelit_writes_a_map() {
    let program = peltit_system::find_pixelit(None).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mine = dir.path().join("карта.png");
    save(&mine, 40000);
    let copy = peltit_work::touch::copy(&mine, &dir.path().join("maps")).unwrap();
    let (tell, news) = channel();
    let quiet = std::time::Duration::from_millis(300);
    let changed = move |r| drop(tell.send(r));
    let _touch = peltit_work::touch::Touch::start(&copy, quiet, changed).unwrap();
    // Beside the original, as its editor does it, and over it.
    for (width, over) in [("8", false), ("4", true)] {
        let mut c = std::process::Command::new(&program);
        c.arg("convert").arg(&copy).args(["--max-width", width]);
        if over {
            c.arg("--overwrite").arg("-o").arg(copy.parent().unwrap());
        }
        assert!(c.status().unwrap().success());
        let long = std::time::Duration::from_secs(20);
        assert_eq!(news.recv_timeout(long).unwrap(), Ok(()));
        assert_eq!(Image::read(&copy).unwrap().width.to_string(), width);
    }
    assert_eq!(Image::read(&mine).unwrap().width, 16);
}

#[test]
#[ignore = "draws pictures for a person to look at"]
fn linking_pictures() {
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    for (name, language, theme) in [
        ("link-empty-dark", "ru", "dark"),
        ("link-dialog-light", "en", "light"),
        ("link-dialog-dark", "ru", "dark"),
        ("link-pixelit-light", "ru", "light"),
        ("link-tour-dark", "ru", "dark"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut w = window_in(dir.path());
        let app = w.state_mut();
        app.settings.language = language.into();
        app.settings.theme = theme.into();
        app.link.card = Some(dir.path().join("link.json"));
        w.run_steps(4);
        if name == "link-empty-dark" {
            w.state_mut().settings.link.on = true;
        } else if name == "link-tour-dark" {
            w.state_mut()
                .settings
                .tours
                .entry("import".into())
                .or_default()
                .step = 5;
            w.state_mut().start_tour(tour::Course::Import);
        } else if name.starts_with("link-dialog") {
            open(
                &mut w,
                vec![model_file(dir.path(), "model.glb", "crate_low.glb")],
            );
            w.state_mut().settings.link.on = true;
            w.run_steps(3);
            let client = join(&mut w, dir.path());
            let bytes = std::fs::read(model_file(dir.path(), "model.glb", "x.glb")).unwrap();
            let header = model("low", false, &bytes);
            let (client, _) = told(&mut w, client, header, vec![bytes]);
            w.state_mut().link.open = true;
            w.run_steps(60);
            w.render()
                .unwrap()
                .save(out.join(format!("{name}.png")))
                .unwrap();
            drop(client);
            continue;
        } else {
            open(
                &mut w,
                vec![model_file(dir.path(), "model.glb", "crate_low.glb")],
            );
            let mine = dir.path().join("paint.png");
            save(&mine, 30000);
            let app = w.state_mut();
            let graph = peltit_graph::Graph::default();
            let area = peltit_project::Area::All;
            app.asset.put_on("One".into(), graph, area);
            app.asset.channel_image(Channel::BaseColor, mine);
            settled(&mut w);
            for label in ["Размер и упаковка каналов", "Цвет"] {
                w.get_all_by_label(label).last().unwrap().scroll_to_me();
                w.run_steps(20);
                w.get_all_by_label(label).last().unwrap().click();
                w.run_steps(20);
            }
            w.get_by_label("Дорисовать в PixelIt").scroll_to_me();
        }
        w.run_steps(60);
        w.render()
            .unwrap()
            .save(out.join(format!("{name}.png")))
            .unwrap();
    }
}
