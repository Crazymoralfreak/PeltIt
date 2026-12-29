// SPDX-License-Identifier: Apache-2.0

use std::sync::mpsc::RecvTimeoutError;

use super::*;

const LONG: Duration = Duration::from_secs(20);

fn start(file: &Path) -> (Link, Receiver<Event>) {
    let (send, events) = channel();
    let send = Mutex::new(send);
    let tell = move |e| drop(lock(&send).send(e));
    (Link::start(file.to_owned(), tell).unwrap(), events)
}

type Client = WebSocket<TcpStream>;

fn dial(port: u16) -> Client {
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.set_read_timeout(Some(LONG)).unwrap();
    let url = format!("ws://127.0.0.1:{port}/");
    tungstenite::client(url, stream).unwrap().0
}

fn hello(key: &str, protocol: u32) -> Message {
    let hello = serde_json::json!({
        "protocol": protocol, "key": key, "program": "Blender\n 5.3",
    });
    Message::text(hello.to_string())
}

fn join(file: &Path) -> Client {
    let card = read_card(file).unwrap();
    let mut client = dial(card.port);
    client.send(hello(&card.key, PROTOCOL)).unwrap();
    assert!(heard(&mut client).contains("welcome"));
    client
}

fn heard(client: &mut Client) -> String {
    client.read().unwrap().into_text().unwrap().to_string()
}

fn send_model(client: &mut Client, bytes: &[u8]) {
    let header = serde_json::json!({
        "type": "model", "slot": "low", "name": "Crate", "live": true, "bytes": bytes.len(),
    });
    client.send(Message::text(header.to_string())).unwrap();
    client.send(Message::binary(bytes.to_vec())).unwrap();
}

#[test]
fn a_model_comes_through_and_is_answered() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("new").join("link.json");
    let (link, events) = start(&file);
    let mut client = join(&file);
    let Event::Joined { program, .. } = events.recv_timeout(LONG).unwrap() else {
        panic!("no guest");
    };
    assert_eq!(program, "Blender 5.3");
    for answer in [Ok(()), Err(Refusal::NotLinked)] {
        // Larger than what a stranger may send.
        let bytes = vec![7u8; 3 << 20];
        send_model(&mut client, &bytes);
        let Event::Model(model, ticket) = events.recv_timeout(LONG).unwrap() else {
            panic!("no model");
        };
        assert_eq!((model.place, model.live), (Place::Low, true));
        assert_eq!((model.name.as_str(), model.bytes == bytes), ("Crate", true));
        ticket.answer(answer);
        let said = heard(&mut client);
        let wanted = if answer.is_ok() {
            "taken"
        } else {
            "not_linked"
        };
        assert!(said.contains(wanted), "{said}");
    }
    // A window that forgets to answer must not leave Blender waiting.
    send_model(&mut client, b"x");
    drop(events.recv_timeout(LONG).unwrap());
    assert!(heard(&mut client).contains("internal"));
    drop(link);
    assert!(client.read().is_err() || client.read().is_err());
    assert!(!file.exists());
}

#[test]
fn a_material_comes_with_all_its_maps() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("link.json");
    let (_link, events) = start(&file);
    let mut client = join(&file);
    let header = r#"{"type":"material","name":"Rust","maps":[
        {"channel":"base_color","bytes":3},{"channel":"normal","bytes":2}]}"#;
    client.send(Message::text(header)).unwrap();
    client.send(Message::binary(vec![1, 2, 3])).unwrap();
    client.send(Message::binary(vec![4, 5])).unwrap();
    let _ = events.recv_timeout(LONG).unwrap();
    let Event::Material(material, ticket) = events.recv_timeout(LONG).unwrap() else {
        panic!("no material");
    };
    assert_eq!(material.maps[1], (Channel::Normal, vec![4, 5]));
    ticket.answer(Ok(()));
    assert!(heard(&mut client).contains("taken"));
}

#[test]
fn a_key_works_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("link.json");
    let (_link, events) = start(&file);
    let old = read_card(&file).unwrap();
    let client = join(&file);
    assert_ne!(read_card(&file).unwrap().key, old.key);
    let mut second = dial(old.port);
    second.send(hello(&old.key, PROTOCOL)).unwrap();
    assert!(second.read().is_err());
    // One that lost the link comes back with the next key.
    drop(client);
    let _again = join(&file);
    let mut left = 0;
    for _ in 0..3 {
        left += usize::from(matches!(
            events.recv_timeout(LONG).unwrap(),
            Event::Left { .. }
        ));
    }
    assert_eq!(left, 1);
}

#[test]
fn strangers_stay_out() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("link.json");
    let (_link, events) = start(&file);
    let card = read_card(&file).unwrap();
    // A page in a browser.
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, card.port)).unwrap();
    let mut request = tungstenite::client::IntoClientRequest::into_client_request(format!(
        "ws://127.0.0.1:{}/",
        card.port
    ))
    .unwrap();
    let origin = tungstenite::http::HeaderValue::from_static("https://example.com");
    request.headers_mut().insert("origin", origin);
    assert!(tungstenite::client(request, stream).is_err());
    // Wrong keys, an empty one, and a flood before the key.
    for first in [
        hello("", PROTOCOL),
        hello(&"0".repeat(64), PROTOCOL),
        Message::binary(vec![0; 100]),
        Message::text("{"),
        Message::text(" ".repeat(HELLO * 2)),
    ] {
        let mut client = dial(card.port);
        let _ = client.send(first);
        assert!(client.read().is_err());
    }
    // Another version is told so.
    let mut client = dial(card.port);
    client.send(hello(&card.key, PROTOCOL + 1)).unwrap();
    assert!(heard(&mut client).contains("version"));
    let none = events.recv_timeout(Duration::from_millis(200));
    assert!(matches!(none, Err(RecvTimeoutError::Timeout)));
}

#[test]
fn nonsense_ends_the_talk_and_not_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("link.json");
    let (_link, events) = start(&file);
    let model = |bytes: u64| format!(r#"{{"type":"model","slot":"low","bytes":{bytes}}}"#);
    let maps = r#"{"channel":"normal","bytes":18446744073709551615},"#.repeat(2);
    for bad in [
        "null".to_owned(),
        r#"{"type":"other"}"#.to_owned(),
        r#"{"type":"model","slot":"../x","bytes":1}"#.to_owned(),
        model(0),
        model(u64::MAX),
        // Another size than was told follows.
        model(5),
        r#"{"type":"material","maps":[]}"#.to_owned(),
        format!(
            r#"{{"type":"material","maps":[{}]}}"#,
            maps.trim_end_matches(',')
        ),
        " ".repeat(HEADER * 2),
    ] {
        let mut client = join(&file);
        let _ = client.send(Message::text(bad.clone()));
        let _ = client.send(Message::binary(vec![1; 9]));
        assert!(client.read().is_err() || client.read().is_err(), "{bad}");
    }
    let mut client = join(&file);
    send_model(&mut client, b"glTF");
    let mut models = events.iter().filter(|e| matches!(e, Event::Model(..)));
    assert!(models.next().is_some());
}

#[test]
fn the_card_of_another_window_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("link.json");
    let (first, _a) = start(&file);
    let (second, _b) = start(&file);
    drop(first);
    assert_eq!(read_card(&file).unwrap().port, second.port());
    drop(second);
    assert!(!file.exists());
}
