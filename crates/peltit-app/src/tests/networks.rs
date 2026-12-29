// SPDX-License-Identifier: Apache-2.0

//! The page of the neural networks, the tool that enlarges, and what uses
//! them. Nothing is downloaded here.

use peltit_ai::{Ai, Fault, catalog};
use peltit_texture::Image;

use super::*;

/// The page offers each network with its size, licence and source, and
/// nothing is there at first.
#[test]
fn the_networks_are_offered_with_size_and_licence() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    w.state_mut().page = Page::Ai;
    w.run();
    assert!(w.query_by_label("Installed").is_none());
    for item in catalog::ITEMS.iter().filter(|i| i.is_offered()) {
        assert!(w.query_all_by_label(item.name).next().is_some());
        w.get_by_label(&format!("Source: {}", item.name));
        let size = ai_page::megabytes(w.state().networks.ai.store.bytes(item), &w.state().tr);
        w.get_by_label(&format!("Download, {size}: {}", item.name));
    }
    // The tool says what it lacks, and the button does nothing.
    w.get_by_label("Enlarge a texture…").click();
    w.run();
    assert!(w.state().asset.ask.is_none());
}

#[test]
fn a_failed_download_tells_why_and_can_be_repeated() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    w.state_mut().page = Page::Ai;
    let fault = Fault::Network("no route".into());
    // Not every network is there for every system.
    let item = catalog::ITEMS.iter().find(|i| i.is_offered()).unwrap();
    w.state_mut().installed(item.id, Err(fault));
    w.run();
    assert!(w.query_all_by_label_contains("no route").next().is_some());
    let entry = w.state().journal.last().unwrap();
    assert_eq!(entry.event.level(), journal::Level::Error);
    let label = format!(": {}", item.name);
    let again = w.query_all_by_label_contains(&label);
    assert!(again.count() >= 2);
}

/// Without the network the bake says so before it starts, with the way to
/// the page.
#[test]
fn a_bake_without_the_network_leads_to_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = window_in(dir.path());
    open(
        &mut w,
        vec![model_file(dir.path(), "model.glb", "a_low.glb")],
    );
    small_maps(&mut w);
    let app = w.state_mut();
    app.asset.change_bake(|s| {
        s.maps = vec![peltit_bake::Map::Ao];
        s.denoise = true;
    });
    app.asset.start_bake(false);
    wait(&mut w);
    let bake = &w.state().asset.bake;
    assert!(bake.done.is_none());
    assert!(matches!(
        bake.trouble,
        Some(bake::Trouble::Bake(peltit_bake::Error::NoCleaner))
    ));
    w.state_mut().asset.to_ai = true;
    w.run();
    assert_eq!(w.state().page, Page::Ai);
}

#[test]
fn a_texture_that_cannot_be_read_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("broken.png");
    std::fs::write(&file, b"not a picture").unwrap();
    let mut w = window_in(dir.path());
    let ctx = w.ctx.clone();
    w.state_mut().enlarge_picked(&ctx, file);
    until(&mut w, |a| {
        a.enlarge.as_ref().is_some_and(|t| t.is_settled())
    });
    w.run();
    w.get_by_label("Enlarge a texture");
    w.key_press(egui::Key::Escape);
    w.run();
    assert!(w.state().enlarge.is_none());
}

/// Uses the real networks: `PELTIT_NETWORKS` is a folder with them, and the
/// program must be built. See `target/pictures` afterwards.
#[test]
#[ignore = "needs the downloaded networks"]
fn the_real_networks_work_in_the_window() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = root.join("target/pictures");
    std::fs::create_dir_all(&out).unwrap();
    let networks = std::path::PathBuf::from(std::env::var("PELTIT_NETWORKS").unwrap());
    let program = root.join(format!(
        "target/debug/peltit{}",
        std::env::consts::EXE_SUFFIX
    ));
    let dir = tempfile::tempdir().unwrap();
    let mut image = Image::new(256, 256, 3);
    for (i, p) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = ((i % 256) as f32, (i / 256) as f32);
        let brick = (y as u32 % 32 > 3) && ((x as u32 + (y as u32 / 32) * 32) % 64 > 3);
        let v = 0.5 + 0.1 * (x * 0.7).sin() * (y * 0.9).cos();
        let v = if brick { v } else { 0.25 };
        *p = [v, v * 0.6, v * 0.45].map(|v| (v * 65535.0) as u16);
    }
    let file = dir.path().join("bricks.png");
    image.write_png(&file, false).unwrap();
    for (language, theme) in [("ru", "dark"), ("en", "light")] {
        let mut w = Harness::builder()
            .with_size([1440.0, 900.0])
            .with_max_steps(40)
            .wgpu()
            .build_ui_state(
                |ui, app: &mut PeltItApp| app.draw(ui),
                PeltItApp::new(None, settings(language, theme), None),
            );
        let ai = Arc::new(Ai::with(networks.clone(), program.clone()));
        let app = w.state_mut();
        app.asset.bake.use_networks(&ai);
        app.networks = ai_page::Networks::new(Arc::clone(&ai), true);
        app.asset.bake.can_clean = app.networks.ready(catalog::OIDN);
        assert!(app.asset.bake.can_clean);
        app.page = Page::Ai;
        w.run();
        let save = |w: &mut Harness<'_, PeltItApp>, name: &str| {
            let file = out.join(format!("{name}-{theme}.png"));
            w.render().unwrap().save(file).unwrap();
        };
        save(&mut w, "ai");
        let ctx = w.ctx.clone();
        w.state_mut().enlarge_picked(&ctx, file.clone());
        until(&mut w, |a| {
            a.enlarge.as_ref().is_some_and(|t| t.is_settled())
        });
        w.run();
        let go = w.state().tr.tr("enlarge-go");
        w.get_by_label(&go).click();
        w.step();
        until(&mut w, |a| {
            a.enlarge.as_ref().is_some_and(|t| t.is_settled())
        });
        w.run();
        save(&mut w, "enlarge");
        assert!(w.state().enlarge.as_ref().unwrap().is_done());
        let to = dir.path().join(format!("large-{theme}.png"));
        w.state_mut().enlarge_save(&ctx, to.clone());
        until(&mut w, |_| Image::read(&to).is_ok());
        assert_eq!(Image::read(&to).unwrap().width, 512);
    }
}
