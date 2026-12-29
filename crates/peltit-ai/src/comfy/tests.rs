// SPDX-License-Identifier: Apache-2.0

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use super::*;

type Said = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// A server that answers each path by `answer`, and keeps what it was asked.
fn server(answer: impl Fn(&str, usize) -> (u16, Vec<u8>) + Send + 'static) -> (Comfy, Said) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let comfy = Comfy::at_port(listener.local_addr().unwrap().port());
    let said = Said::default();
    let kept = Arc::clone(&said);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let (mut first, mut length) = (String::new(), 0);
            if reader.read_line(&mut first).is_err() || first.is_empty() {
                continue;
            }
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
            let path = first.split(' ').nth(1).unwrap().to_owned();
            let mut said = kept.lock().unwrap();
            let before = said.iter().filter(|s| s.0 == path).count();
            said.push((path.clone(), body));
            drop(said);
            let (status, bytes) = answer(&path, before);
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            let _ = reader.get_mut().write_all(head.as_bytes());
            let _ = reader.get_mut().write_all(&bytes);
        }
    });
    (comfy, said)
}

fn text(value: Value) -> (u16, Vec<u8>) {
    (200, value.to_string().into_bytes())
}

const GO: &(dyn Fn() -> bool + Sync) = &|| true;
const DEAF: &(dyn Fn(Step) + Sync) = &|_| {};

fn drawing() -> Drawing {
    Drawing {
        checkpoint: "sd_xl_base_1.0.safetensors".to_owned(),
        controls: Vec::new(),
        wanted: "rusty iron".to_owned(),
        unwanted: String::new(),
        side: 1024,
        steps: 20,
        words: 6.0,
        seed: 7,
        init: None,
    }
}

#[test]
fn a_picture_is_drawn_and_fetched() {
    let (comfy, said) = server(|path, before| match path {
        "/prompt" => text(json!({ "prompt_id": "a1" })),
        "/history/a1" if before == 0 => text(json!({})),
        "/history/a1" => text(json!({ "a1": {
            "status": { "status_str": "success" },
            "outputs": { "show": { "images": [
                { "filename": "a b.png", "subfolder": "", "type": "temp" }
            ] } },
        } })),
        "/view?filename=a%20b.png&subfolder=&type=temp" => (200, b"picture".to_vec()),
        _ => (404, Vec::new()),
    });
    let done = comfy.draw(&graph(&drawing()), GO, DEAF).unwrap();
    assert_eq!(done, [b"picture".to_vec()]);
    let said = said.lock().unwrap();
    let asked = said.iter().find(|s| s.0 == "/prompt").unwrap();
    let asked: Value = serde_json::from_slice(&asked.1).unwrap();
    assert_eq!(asked["prompt"]["draw"]["inputs"]["seed"], 7);
}

#[test]
fn what_goes_wrong_is_said_shortly() {
    let (comfy, _) = server(|_, _| {
        let error = json!({
            "error": { "message": "Prompt outputs failed validation" },
            "node_errors": { "model": { "class_type": "CheckpointLoaderSimple", "errors": [
                { "message": "Value not in list", "details": "ckpt_name: 'x'" }
            ] } },
        });
        (400, error.to_string().into_bytes())
    });
    let e = comfy.draw(&json!({}), GO, DEAF).unwrap_err();
    let said = "Value not in list ckpt_name: 'x'".to_owned();
    assert_eq!(e, Fault::Step("CheckpointLoaderSimple".to_owned(), said));
    let error = |kind: &str| {
        broken(&json!([["execution_start", {}], ["execution_error", {
            "node_type": "KSampler",
            "exception_type": kind,
            "exception_message": "\nno luck\nat all",
        }]]))
    };
    assert_eq!(error("torch.OutOfMemoryError"), Fault::Memory);
    let step = Fault::Step("KSampler".to_owned(), "no luck".to_owned());
    assert_eq!(error("ValueError"), step);
}

#[test]
fn a_cancelled_picture_leaves_the_queue_and_others_go_on() {
    for (runs, stopped) in [("a1", true), ("other", false)] {
        let (comfy, said) = server(move |path, _| match path {
            "/prompt" => text(json!({ "prompt_id": "a1" })),
            "/queue" => text(json!({ "queue_running": [[0, runs, {}]] })),
            _ => text(json!({})),
        });
        let start = std::time::Instant::now();
        let go = move || start.elapsed() < Duration::from_millis(200);
        let done = comfy.draw(&json!({}), &go, DEAF);
        assert_eq!(done, Err(Fault::Cancelled));
        assert!(start.elapsed() < Duration::from_secs(5));
        let said = said.lock().unwrap();
        assert!(said.iter().any(|s| s.0 == "/queue" && !s.1.is_empty()));
        assert_eq!(said.iter().any(|s| s.0 == "/interrupt"), stopped);
    }
}

#[test]
fn only_what_is_comfyui_and_allowed_is_asked() {
    let refused = |url| Comfy::new(url, false).map(|c| c.url).unwrap_err();
    assert_eq!(refused("nonsense"), Fault::BadAddress);
    let outside = Fault::Outside("example.org".to_owned());
    assert_eq!(refused("http://example.org:8188"), outside);
    assert!(Comfy::new("http://example.org:8188/", true).is_ok());
    let (comfy, _) = server(|_, _| (200, b"<html>".to_vec()));
    assert_eq!(comfy.about(GO), Err(Fault::Stranger));
    let (comfy, _) = server(|_, _| {
        text(json!({
            "system": { "comfyui_version": "0.50.0" },
            "devices": [{ "name": "cuda:0 NVIDIA RTX : native", "vram_total": 16 }],
        }))
    });
    let about = comfy.about(GO).unwrap();
    assert_eq!((&*about.card, about.memory), ("NVIDIA RTX", 16));
}

#[test]
fn both_ways_of_listing_files_are_read() {
    let old = |v: &str| json!({ "S": { "input": { "required": { "f": [[v], {}] } } } });
    let new = json!({ "S": { "input": { "required":
        { "f": ["COMBO", { "options": ["b"] }] } } } });
    let (comfy, _) =
        server(move |_, before| text(if before == 0 { old("a") } else { new.clone() }));
    assert_eq!(comfy.choices("S", "f", GO).unwrap(), ["a"]);
    assert_eq!(comfy.choices("S", "f", GO).unwrap(), ["b"]);
}

#[test]
fn files_are_known_by_their_names() {
    let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let mut models = Models {
        checkpoints: names(&[
            "DasiwaWAN22I2V14B.gguf",
            "v1-5-pruned-emaonly-fp16.safetensors",
            "sub\\sd_xl_base_1.0.safetensors",
            "sd_xl_refiner_1.0.safetensors",
        ]),
        controls: names(&["control_v11p_sd15_normalbae_fp16.safetensors"]),
    };
    assert_eq!(families(&models), []);
    models.controls = names(&[
        "control_v11p_sd15_normalbae_fp16.safetensors",
        "control_v11f1p_sd15_depth_fp16.safetensors",
        "controlnet-union-sdxl-1.0.safetensors",
    ]);
    assert_eq!(families(&models), Family::ALL);
    assert_eq!(models.of(Family::Sdxl), ["sub\\sd_xl_base_1.0.safetensors"]);
    let leads = models.leads(Family::Sdxl, "d", "n");
    let kinds: Vec<_> = leads.iter().map(|l| (l.kind, &*l.image)).collect();
    assert_eq!(kinds, [(Some("depth"), "d"), (Some("normal"), "n")]);
    let leads = models.leads(Family::Sd15, "d", "n");
    assert!(leads[0].file.contains("depth") && leads[1].file.contains("normal"));
    assert!(leads.iter().all(|l| l.kind.is_none()));
}

/// Every wire of a graph leads to a step that is there.
#[test]
fn graphs_hang_together() {
    let lead = |kind| Control {
        file: "f".to_owned(),
        kind,
        image: "i".to_owned(),
        strength: 0.8,
    };
    let mut of = drawing();
    of.controls = vec![lead(Some("depth")), lead(None)];
    for init in [None, Some(None), Some(Some("m".to_owned()))] {
        of.init = init.map(|mask| Init {
            image: "b".to_owned(),
            mask,
            change: 0.4,
        });
        let graph = graph(&of);
        for (name, step) in graph.as_object().unwrap() {
            for (input, value) in step["inputs"].as_object().unwrap() {
                if let Some(wire) = value.as_array() {
                    let from = wire[0].as_str().unwrap();
                    assert!(!graph[from].is_null(), "{name}.{input} -> {from}");
                }
            }
        }
        let change = graph["draw"]["inputs"]["denoise"].as_f64().unwrap();
        assert_eq!(change > 0.9, of.init.is_none());
    }
}

#[test]
#[ignore = "needs a ComfyUI on this computer, and starts it"]
fn a_real_one_draws() {
    let folder = tempfile::tempdir().unwrap();
    let all = places(&[]);
    println!("{all:#?}");
    let start = std::time::Instant::now();
    let port = free_port().unwrap();
    let mut running = Running::start(&all[0].1, port, &[], folder.path()).unwrap();
    let about = running.wait(&|| true);
    if about.is_err() {
        println!(
            "{}",
            std::fs::read_to_string(folder.path().join("comfyui.log")).unwrap()
        );
    }
    println!("{:?} after {:?}", about.unwrap(), start.elapsed());
    let comfy = running.comfy.clone();
    let models = comfy.models(GO).unwrap();
    println!("{models:#?}");
    let mut of = drawing();
    of.checkpoint = models.of(Family::Sd15)[0].to_owned();
    of.side = 512;
    let start = std::time::Instant::now();
    let steps = Mutex::new(Vec::new());
    let heard = |s: Step| steps.lock().unwrap().push(s.done);
    let done = comfy.draw(&graph(&of), GO, &heard).unwrap();
    println!(
        "drawn in {:?}, steps {:?}",
        start.elapsed(),
        steps.lock().unwrap()
    );
    // The picture goes back, and only its middle is drawn anew.
    let name = comfy.upload(&done[0], GO).unwrap();
    of.init = Some(Init {
        image: name.clone(),
        mask: Some(name),
        change: 0.6,
    });
    let start = std::time::Instant::now();
    let again = comfy.draw(&graph(&of), GO, DEAF).unwrap();
    println!("again in {:?}", start.elapsed());
    std::fs::write(std::env::temp_dir().join("peltit-comfy.png"), &again[0]).unwrap();
    let start = std::time::Instant::now();
    let go = move || start.elapsed() < Duration::from_millis(700);
    of.seed = 9;
    assert_eq!(comfy.draw(&graph(&of), &go, DEAF), Err(Fault::Cancelled));
    println!("cancelled in {:?}", start.elapsed());
    drop(running);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(comfy.about(GO), Err(Fault::Silent));
}
