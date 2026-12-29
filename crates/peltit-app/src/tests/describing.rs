// SPDX-License-Identifier: Apache-2.0

//! Textures by a description, with a server that only looks like ComfyUI.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use peltit_paint::What;
use peltit_texture::Image;
use serde_json::{Value, json};

use super::*;

type Win = Harness<'static, PeltItApp>;

struct Fake {
    url: String,
    /// Pictures that were asked for.
    asked: Arc<AtomicU32>,
}

/// Answers as ComfyUI does. Each picture is of one colour, another each time.
/// `breaks`: each one fails.
fn fake(breaks: bool) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&asked);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let (mut first, mut length) = (String::new(), 0);
            if reader.read_line(&mut first).is_err() || first.is_empty() {
                continue;
            }
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let path = first.split(' ').nth(1).unwrap();
            let files = |step: &str, input: &str, name: &str| json!({ step: { "input": { "required": { input: [[name], {}] } } } });
            let answer: Value = match path {
                "/system_stats" => json!({
                    "system": { "comfyui_version": "0.0.1" },
                    "devices": [{ "name": "cuda:0 Test card : native", "vram_total": 1 }],
                }),
                "/object_info/CheckpointLoaderSimple" => {
                    files("CheckpointLoaderSimple", "ckpt_name", "v1-5.safetensors")
                }
                "/object_info/ControlNetLoader" => {
                    let name = "control_v11f1p_sd15_depth.safetensors";
                    files("ControlNetLoader", "control_net_name", name)
                }
                "/upload/image" => json!({ "name": "a.png" }),
                "/prompt" => {
                    count.fetch_add(1, Ordering::Relaxed);
                    json!({ "prompt_id": "a1" })
                }
                "/history/a1" if breaks => json!({ "a1": { "status": {
                    "status_str": "error",
                    "messages": [["execution_error", {
                        "node_type": "KSampler",
                        "exception_type": "torch.OutOfMemoryError",
                        "exception_message": "x",
                    }]],
                } } }),
                "/history/a1" => json!({ "a1": {
                    "status": { "status_str": "success" },
                    "outputs": { "show": { "images": [
                        { "filename": "p.png", "subfolder": "", "type": "temp" }
                    ] } },
                } }),
                _ => json!({}),
            };
            let mut bytes = answer.to_string().into_bytes();
            if path.starts_with("/view") {
                let mut image = Image::new(64, 64, 3);
                let v = 9000 * (count.load(Ordering::Relaxed) as u16 + 1);
                image.data.chunks_mut(3).for_each(|p| p[0] = v);
                bytes = image.to_png().unwrap();
            }
            let status = if path.starts_with("/ws") { 404 } else { 200 };
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            let _ = reader.get_mut().write_all(head.as_bytes());
            let _ = reader.get_mut().write_all(&bytes);
        }
    });
    Fake { url, asked }
}

fn settled(w: &mut Win) {
    // What is done may start the next: the layer, its blocks, the window.
    for _ in 0..4 {
        w.run_steps(3);
        until(w, |a| {
            a.describe.is_settled() && !a.asset.dress.working() && a.asset.dress.behind() == 0
        });
    }
}

/// The model is painted, and the card is open and has found the server.
fn started(dir: &std::path::Path, fake: &Fake) -> Win {
    let mut w = window_in(dir);
    w.state_mut().settings.comfy.url.clone_from(&fake.url);
    open(&mut w, vec![model_file(dir, "model.glb", "crate_low.glb")]);
    w.get_by_label("Paint on the model").click();
    w.run_steps(3);
    until(&mut w, |a| a.asset.dress.painter.is_some());
    w.state_mut().describe.open = true;
    w.state_mut().describe.act = Some(crate::describe_card::Act::Look);
    settled(&mut w);
    w
}

fn press(w: &mut Win, label: &str) {
    w.get_by_label(label).scroll_to_me();
    w.run_steps(4);
    w.get_by_label(label).click();
    w.run_steps(3);
}

fn pictures(w: &Win) -> usize {
    let asset = &w.state().asset;
    let marks = &asset.worn()[asset.dress.picked].look.marks;
    match marks.0.first().map(|m| &m.what) {
        Some(What::Shots(shots)) => shots.list.len(),
        _ => 0,
    }
}

fn skin(w: &Win) -> Vec<[u8; 4]> {
    let skin = w.state().asset.dress.skin().unwrap();
    let at = |i: usize| skin.at(0, (i % 90) as f32 / 90.0, (i / 90) as f32 / 90.0);
    (0..90 * 90).filter_map(at).collect()
}

#[test]
fn a_description_becomes_a_layer_that_can_be_undone() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake(false);
    let mut w = started(dir.path(), &fake);
    let layers = w.state().asset.worn().len();
    let clean = skin(&w);
    // Nothing is drawn without words.
    press(&mut w, "Draw from all sides");
    assert_eq!(fake.asked.load(Ordering::Relaxed), 0);
    w.state_mut().describe.words = "rusty iron".to_owned();
    w.run_steps(2);
    press(&mut w, "Draw from all sides");
    settled(&mut w);
    assert_eq!(w.state().asset.worn().len(), layers + 1);
    assert!(pictures(&w) >= 5, "{}", pictures(&w));
    let drawn = skin(&w);
    assert!(drawn != clean, "the pictures are not on the model");

    // Where they do not fit shows, and goes away again.
    press(&mut w, "Show where the views disagree");
    settled(&mut w);
    assert!(skin(&w) != drawn);
    press(&mut w, "Show where the views disagree");
    settled(&mut w);
    let far = |(a, b): (&[u8; 4], &[u8; 4])| (0..3).any(|i| a[i].abs_diff(b[i]) > 1);
    let now = skin(&w);
    let left = now.iter().zip(&drawn).filter(|p| far(*p)).count();
    assert_eq!(left, 0, "the colours have not come back");

    let count = pictures(&w);
    press(&mut w, "Redraw what is there too");
    press(&mut w, "Draw from here");
    settled(&mut w);
    assert_eq!(pictures(&w), count + 1);
    assert_eq!(w.state().asset.worn().len(), layers + 1);
    let ctx = w.ctx.clone();
    w.state_mut().asset.undo(&ctx);
    settled(&mut w);
    assert_eq!(pictures(&w), count);
    w.state_mut().asset.undo(&ctx);
    settled(&mut w);
    assert_eq!(w.state().asset.worn().len(), layers);
}

#[test]
fn a_full_card_is_told_and_nothing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake(true);
    let mut w = started(dir.path(), &fake);
    let before = w.state().asset.worn().to_vec();
    w.state_mut().describe.words = "rusty iron".to_owned();
    w.run_steps(2);
    press(&mut w, "Draw from all sides");
    settled(&mut w);
    let said = w.query_all_by_label_contains("ran out of memory");
    assert!(said.count() >= 1);
    assert!(w.state().asset.worn() == before);
}

#[test]
fn a_server_elsewhere_needs_permission() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    w.state_mut().settings.comfy.url = "http://203.0.113.1:8188".to_owned();
    w.state_mut().page = Page::Ai;
    w.run_steps(3);
    w.state_mut().describe.act = Some(crate::describe_card::Act::Look);
    settled(&mut w);
    let said = w.query_all_by_label_contains("203.0.113.1 is not on this computer");
    assert!(said.count() >= 1);
}

#[test]
fn the_pictures_are_kept_in_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake(false);
    let mut w = started(dir.path(), &fake);
    w.state_mut().describe.words = "rusty iron".to_owned();
    w.run_steps(2);
    press(&mut w, "Draw from all sides");
    settled(&mut w);
    let drawn = w.state().asset.worn().to_vec();
    w.state_mut().save_as(Some(dir.path().join("box")));
    until(&mut w, |a| a.asset.history.is_saved());

    let mut w = window_in(dir.path());
    let ctx = w.ctx.clone();
    let file = dir.path().join("box.peltit");
    w.state_mut().leave_for(&ctx, project::Next::Open(file));
    until(&mut w, |a| a.asset.visible().is_some());
    wait(&mut w);
    assert!(w.state().asset.worn() == drawn);
}

/// Everything for real, with pictures to look at: `PELTIT_MODELS` is the
/// folder of the networks, and a ComfyUI must be on this computer.
#[test]
#[ignore = "needs ComfyUI and the networks, and draws for a minute"]
fn a_real_one_draws_in_the_window() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut w: Win = Harness::builder()
        .with_size([1600.0, 1000.0])
        .with_max_steps(20)
        .wgpu()
        .build_eframe(|cc| {
            let mut settings = settings("en", "dark");
            settings.models = std::env::var_os("PELTIT_MODELS").map(Into::into);
            let mut app = PeltItApp::new(None, settings, None);
            app.asset.view.render = cc.wgpu_render_state.clone();
            app
        });
    let app = w.state_mut();
    app.paths = Some(Paths::portable_in(home.path()));
    app.networks.can = true;
    app.asset = sample::baked(app.asset.view.render.clone(), 6);
    app.layouts.choose(layout::Preset::Painting.id());
    app.asset.start_painting();
    app.describe.open = true;
    app.describe.act = Some(crate::describe_card::Act::Look);
    settled(&mut w);
    let shot = |w: &mut Win, name: &str| {
        w.run_steps(5);
        let image = w.render().unwrap();
        image.save(out.join(format!("{name}.png"))).unwrap();
    };
    press(&mut w, "Start ComfyUI");
    settled(&mut w);
    assert!(w.query_by_label("Start ComfyUI").is_none());
    w.state_mut().describe.words = "old wooden crate with iron corners".to_owned();
    w.run_steps(3);
    shot(&mut w, "describe-ready");
    press(&mut w, "Draw from all sides");
    settled(&mut w);
    assert!(pictures(&w) >= 5);
    shot(&mut w, "describe-done");
    press(&mut w, "Show where the views disagree");
    settled(&mut w);
    shot(&mut w, "describe-doubt");
    press(&mut w, "Show where the views disagree");
    settled(&mut w);
    w.state_mut().asset.view.camera.pitch = 1.4;
    shot(&mut w, "describe-above");
    w.state_mut().page = Page::Ai;
    shot(&mut w, "describe-page");
}
