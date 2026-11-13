//! End-to-end tests: a real server on a loopback port, a TLS WebSocket client
//! that trusts the server's own certificate authority, and an input engine
//! that records the events it would post.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::rustls::{self, pki_types};
use tokio_tungstenite::tungstenite::Message;

use crate::api::{HostConfig, HostDelegate, HostEvent, LinkHost};
use crate::host::{CoreHost, Shared};
use crate::input::{EventSink, InputEngine, SharedRecorder, Synth};
use crate::keycodes::{KEY_COMMAND, KEY_Q, KEY_RIGHT_COMMAND, flags};

#[derive(Default)]
struct MockDelegate {
    events: Mutex<Vec<HostEvent>>,
    volumes: Mutex<Vec<(Option<f32>, Option<bool>)>>,
}

impl HostDelegate for MockDelegate {
    fn on_event(&self, event: HostEvent) {
        self.events.lock().unwrap().push(event);
    }
    fn set_volume(&self, value: Option<f32>, muted: Option<bool>) {
        self.volumes.lock().unwrap().push((value, muted));
    }
}

struct Fixture {
    host: CoreHost,
    delegate: Arc<MockDelegate>,
    recorder: SharedRecorder,
    port: u16,
    tls: tokio_rustls::TlsConnector,
    _dir: tempfile::TempDir,
    rt: tokio::runtime::Runtime,
}

/// Sleeps through pauses like the Mac does, so typing takes real time.
struct Paced(SharedRecorder);

impl EventSink for Paced {
    fn post(&mut self, event: Synth) {
        if let Synth::Pause(duration) = event {
            std::thread::sleep(duration);
        }
        self.0.post(event);
    }
    fn cursor(&mut self) -> (f64, f64) {
        self.0.cursor()
    }
}

fn fixture() -> Fixture {
    fixture_with(false)
}

fn fixture_with(paced: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let web = dir.path().join("web");
    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(web.join("index.html"), "<!doctype html><title>PalmLite</title>").unwrap();
    std::fs::write(web.join("assets/app-1234.js"), "console.log(1)").unwrap();
    let config = HostConfig {
        port: 0,
        data_dir: dir.path().join("data").to_string_lossy().into(),
        web_root: web.to_string_lossy().into(),
        host_name: "Test.local".into(),
        computer_name: "Test Mac".into(),
        app_version: "1.0.0".into(),
        link_host: LinkHost::HostName,
    };
    let recorder = SharedRecorder::default();
    let sink = recorder.clone();
    let engine = if paced {
        InputEngine::spawn(move || Paced(sink), Box::new(|_| {}))
    } else {
        InputEngine::spawn(move || sink, Box::new(|_| {}))
    };
    let delegate = Arc::new(MockDelegate::default());
    let shared = Arc::new(Shared::new(config, delegate.clone(), &engine, Box::new(|| true)));
    let host = CoreHost::with_shared(shared, Some(engine));
    let port = host.start().unwrap();
    let tls = trusting(host.ca_certificate());
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    Fixture { host, delegate, recorder, port, tls, _dir: dir, rt }
}

/// A TLS client that trusts only the server's own authority, like a phone
/// that installed the certificate.
fn trusting(ca_der: Vec<u8>) -> tokio_rustls::TlsConnector {
    assert!(!ca_der.is_empty(), "the server made its certificate authority");
    let mut roots = rustls::RootCertStore::empty();
    roots.add(pki_types::CertificateDer::from(ca_der)).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    tokio_rustls::TlsConnector::from(Arc::new(config))
}

type Tls = tokio_rustls::client::TlsStream<TcpStream>;
type Client = tokio_tungstenite::WebSocketStream<Tls>;

async fn tls_stream(f: &Fixture) -> Tls {
    let tcp = TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
    let name = pki_types::ServerName::try_from("localhost").unwrap();
    f.tls.connect(name, tcp).await.expect("the certificate is valid for localhost")
}

async fn connect(f: &Fixture) -> Client {
    let tls = tls_stream(f).await;
    let (ws, _) = tokio_tungstenite::client_async(format!("wss://localhost:{}/ws", f.port), tls).await.unwrap();
    ws
}

async fn send(ws: &mut Client, value: Value) {
    ws.send(Message::text(value.to_string())).await.unwrap();
}

async fn recv(ws: &mut Client) -> Value {
    loop {
        let message =
            tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("timed out").unwrap().unwrap();
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

async fn recv_kind(ws: &mut Client, kind: &str) -> Value {
    loop {
        let value = recv(ws).await;
        if value["t"] == kind {
            return value;
        }
    }
}

fn hello(device: &str, auth: Value) -> Value {
    json!({"t": "hello", "v": 2, "device": {"id": device, "name": "Test Phone", "model": "iPhone"}, "auth": auth})
}

fn code(f: &Fixture) -> String {
    f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string()
}

/// Pair with the QR code and return the open connection.
async fn paired(f: &Fixture, device: &str) -> (Client, Value) {
    let mut ws = connect(f).await;
    send(&mut ws, hello(device, json!({"method": "pair", "code": code(f)}))).await;
    let welcome = recv(&mut ws).await;
    assert_eq!(welcome["t"], "welcome", "{welcome}");
    (ws, welcome)
}

/// Write a raw request and read whatever comes back, tolerating a TLS peer
/// that closes without `close_notify`.
async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(mut stream: S, request: &str) -> String {
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&chunk[..n]),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn get(path: &str, host: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n")
}

async fn https_get(f: &Fixture, path: &str) -> String {
    exchange(tls_stream(f).await, &get(path, &format!("localhost:{}", f.port))).await
}

async fn http_get(f: &Fixture, path: &str) -> String {
    let tcp = TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
    exchange(tcp, &get(path, &format!("127.0.0.1:{}", f.port))).await
}

#[test]
fn qr_pairing_then_token_reconnect() {
    let f = fixture();
    let first = code(&f);
    let token = f.rt.block_on(async {
        let mut ws = connect(&f).await;
        send(&mut ws, hello("phone-1", json!({"method": "pair", "code": "wrong"}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "expiredCode");

        let mut ws = connect(&f).await;
        send(&mut ws, hello("phone-1", json!({"method": "pair", "code": first}))).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["t"], "welcome");
        assert_eq!(welcome["host"]["name"], "Test Mac");
        assert_eq!(welcome["features"]["secure"], true);
        assert!(welcome.get("deck").is_none() && welcome.get("sessionKey").is_none());
        welcome["token"].as_str().unwrap().to_string()
    });
    assert_ne!(code(&f), first, "the QR code is single use");
    assert_eq!(f.host.trusted_devices().len(), 1);

    f.rt.block_on(async {
        let mut ws = connect(&f).await;
        send(&mut ws, hello("phone-2", json!({"method": "pair", "code": first}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "expiredCode", "a used code can't pair another device");

        let mut ws = connect(&f).await;
        send(&mut ws, hello("phone-1", json!({"method": "token", "token": token}))).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["t"], "welcome");
        assert!(welcome.get("token").is_none(), "no new token on reconnect");
        send(&mut ws, json!({"t": "ping", "id": 7})).await;
        assert_eq!(recv_kind(&mut ws, "pong").await["id"], 7);

        let mut ws = connect(&f).await;
        send(&mut ws, hello("phone-2", json!({"method": "token", "token": "forged"}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "unknown");
        let mut ws = connect(&f).await;
        send(&mut ws, hello("phone-2", json!({"method": "token", "token": token}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "unknown", "a token only works for its own device");
    });
}

#[test]
fn pin_and_approval_pairing_are_gone() {
    let f = fixture();
    f.rt.block_on(async {
        for auth in [json!({"method": "pin", "pin": "123456"}), json!({"method": "approve"})] {
            let mut ws = connect(&f).await;
            send(&mut ws, hello("guest", auth)).await;
            let reply = recv(&mut ws).await;
            assert_eq!(reply["t"], "bye", "{reply}");
        }
    });
    assert!(f.host.trusted_devices().is_empty());
    assert!(
        !f.delegate.events.lock().unwrap().iter().any(|e| matches!(e, HostEvent::Paired { .. })),
        "nobody on the network can make anything appear on the Mac"
    );
}

#[test]
fn removed_features_sent_over_the_wire_do_nothing() {
    let f = fixture();
    f.rt.block_on(async {
        let (mut ws, _) = paired(&f, "phone").await;
        for removed in [
            json!({"t": "action", "id": 1, "action": {"kind": "shell", "command": "touch /tmp/palmlite-pwned"}}),
            json!({"t": "action", "id": 2, "action": {"kind": "url", "url": "file:///System/Applications/Calculator.app"}}),
            json!({"t": "action", "id": 3, "action": {"kind": "app", "id": "com.apple.Terminal"}}),
            json!({"t": "apps"}),
            json!({"t": "appAction", "id": "com.apple.Terminal", "op": "open"}),
            json!({"t": "clipboardGet"}),
            json!({"t": "clipboardSet", "text": "x"}),
            json!({"t": "deckSave", "deck": {"version": 1, "pages": []}}),
            json!({"t": "voiceStart"}),
            json!({"t": "settingsList"}),
            json!({"t": "text", "text": "pasted", "mode": "paste"}),
        ] {
            send(&mut ws, removed).await;
        }
        ws.send(Message::binary(vec![0x10u8, 0, 0, 0, 0])).await.unwrap();
        // Still connected, and nothing was answered but the ping.
        send(&mut ws, json!({"t": "ping", "id": 9})).await;
        let reply = recv(&mut ws).await;
        assert_eq!((reply["t"].as_str(), reply["id"].as_u64()), (Some("pong"), Some(9)), "{reply}");
    });
    std::thread::sleep(Duration::from_millis(200));
    assert!(f.recorder.take().is_empty(), "no input was posted");
    assert!(!std::path::Path::new("/tmp/palmlite-pwned").exists());
}

#[test]
fn combos_from_the_wire_reach_the_engine_and_release_on_disconnect() {
    let f = fixture();
    f.rt.block_on(async {
        let (mut ws, _) = paired(&f, "ipad").await;
        // Hold ⌘ like a finger resting on the key, then tap Q.
        send(&mut ws, json!({"t": "key", "code": KEY_COMMAND, "down": true})).await;
        send(&mut ws, json!({"t": "tap", "code": KEY_Q})).await;
        // A click while ⌘ is held must carry the flag and must not release it.
        send(&mut ws, json!({"t": "button", "button": "left", "op": "click"})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
        drop(ws);
    });
    std::thread::sleep(Duration::from_millis(300));
    let events = f.recorder.take();
    let q_down =
        events.iter().find(|e| matches!(e, Synth::Key { code, down: true, .. } if *code == KEY_Q)).expect("Q pressed");
    let Synth::Key { flags: q_flags, .. } = q_down else { unreachable!() };
    assert!(q_flags & flags::COMMAND != 0, "{events:?}");
    let click = events.iter().find(|e| matches!(e, Synth::Button { down: true, .. })).expect("clicked");
    let Synth::Button { flags: click_flags, .. } = click else { unreachable!() };
    assert!(click_flags & flags::COMMAND != 0, "⌘-click");
    let released = events.iter().rposition(
        |e| matches!(e, Synth::Flags { code, flags } if *code == KEY_COMMAND && flags & flags::COMMAND == 0),
    );
    let clicked = events.iter().position(|e| matches!(e, Synth::Button { down: false, .. })).unwrap();
    assert!(released.is_some_and(|r| r > clicked), "⌘ released only after the click, on disconnect: {events:?}");
}

#[test]
fn pointer_frames_move_and_bad_floats_are_ignored() {
    let f = fixture();
    f.rt.block_on(async {
        let (mut ws, _) = paired(&f, "phone").await;
        let mut frame = vec![0x01u8];
        frame.extend_from_slice(&3.0f32.to_le_bytes());
        frame.extend_from_slice(&(-2.0f32).to_le_bytes());
        ws.send(Message::binary(frame)).await.unwrap();
        let mut bad = vec![0x01u8];
        bad.extend_from_slice(&f32::NAN.to_le_bytes());
        bad.extend_from_slice(&1.0f32.to_le_bytes());
        ws.send(Message::binary(bad)).await.unwrap();
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
    });
    std::thread::sleep(Duration::from_millis(200));
    // The engine may smooth one move into several events; they add up to the
    // one finite frame, and the NaN frame adds nothing.
    let (dx, dy) = f.recorder.take().into_iter().fold((0.0, 0.0), |(x, y), e| match e {
        Synth::Move { dx, dy, .. } => (x + dx, y + dy),
        _ => (x, y),
    });
    assert!((dx - 3.0f64).abs() < 1e-6 && (dy + 2.0f64).abs() < 1e-6, "({dx}, {dy})");
}

#[test]
fn serves_the_web_client_over_https() {
    let f = fixture();
    f.rt.block_on(async {
        let rebound = exchange(tls_stream(&f).await, &get("/api/info", "attacker.example")).await;
        assert!(rebound.starts_with("HTTP/1.1 421"), "names that could be DNS-rebound are refused: {rebound}");
        let no_host = exchange(tls_stream(&f).await, "GET /api/info HTTP/1.1\r\nConnection: close\r\n\r\n").await;
        assert!(no_host.starts_with("HTTP/1.1 421"), "requests without a Host header are refused");
        let index = https_get(&f, "/").await;
        assert!(index.starts_with("HTTP/1.1 200"), "{index}");
        assert!(index.contains("Cache-Control: no-cache") && index.contains("<title>PalmLite"));
        assert!(index.contains("connect-src 'self' wss:;"), "only encrypted sockets are allowed");
        assert!(https_get(&f, "/settings").await.contains("<title>PalmLite"), "client routes get the app shell");
        assert!(https_get(&f, "/assets/app-1234.js").await.contains("immutable"));
        assert!(https_get(&f, "/assets/missing.js").await.starts_with("HTTP/1.1 404"));
        assert!(https_get(&f, "/../../etc/passwd").await.starts_with("HTTP/1.1 404"));
        assert!(https_get(&f, "/api/icon?id=com.apple.Safari").await.contains("<title>PalmLite"), "no icon API");
        let info = https_get(&f, "/api/info").await;
        assert!(info.contains("\"name\":\"Test Mac\"") && info.contains("\"protocol\":2"), "{info}");
        assert!(!info.contains("version"), "the app version isn't handed to strangers");
        assert!(https_get(&f, "/palmlite.crt").await.starts_with("HTTP/1.1 200"));
    });
}

/// Plain HTTP is only for installing the certificate; the control channel is
/// refused there, so nothing typed can cross the network unencrypted.
#[test]
fn control_channel_requires_tls() {
    let f = fixture();
    f.rt.block_on(async {
        let tcp = TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
        let result = tokio_tungstenite::client_async(format!("ws://127.0.0.1:{}/ws", f.port), tcp).await;
        assert!(result.is_err(), "plain WebSocket upgrade must be refused");
        let refused = http_get(&f, "/ws").await;
        assert!(refused.starts_with("HTTP/1.1 403") && refused.contains("https://"), "{refused}");
    });
}

#[test]
fn plain_http_serves_only_the_setup_page_and_certificate() {
    let f = fixture();
    f.rt.block_on(async {
        let certificate = http_get(&f, "/palmlite.crt").await;
        assert!(certificate.starts_with("HTTP/1.1 200"), "{certificate}");
        assert!(certificate.contains("application/x-x509-ca-cert"));
        let setup = http_get(&f, "/").await;
        assert!(setup.starts_with("HTTP/1.1 200") && setup.contains("https://"), "{setup}");
        let fingerprint = f.host.pairing_info().ca_fingerprint;
        assert!(!fingerprint.is_empty() && setup.contains(&fingerprint), "the page shows the fingerprint to compare");
        assert!(!setup.contains("<title>PalmLite</title>"), "the app itself is not served over plain HTTP");
        assert!(!setup.to_ascii_lowercase().contains("<script"), "the setup page runs no code");
        assert!(http_get(&f, "/api/info").await.starts_with("HTTP/1.1 404"));
        assert!(http_get(&f, "/assets/app-1234.js").await.starts_with("HTTP/1.1 404"));
        assert!(http_get(&f, "/index.html").await.starts_with("HTTP/1.1 404"));
    });
}

#[test]
fn pairing_links_use_https_and_setup_uses_http() {
    let f = fixture();
    let info = f.host.pairing_info();
    let port = f.port;
    assert!(info.link.starts_with(&format!("https://Test.local:{port}/#pair=")), "{}", info.link);
    assert_eq!(info.setup_link, format!("http://Test.local:{port}/"));
    assert_eq!(info.secure_address, format!("https://Test.local:{port}"));
    assert!(!info.ca_fingerprint.is_empty());
}

#[test]
fn pause_refuses_everything_that_acts_on_the_mac() {
    let f = fixture();
    f.rt.block_on(async {
        let (mut ws, _) = paired(&f, "phone").await;
        f.host.set_paused(true);
        assert_eq!(recv_kind(&mut ws, "paused").await["paused"], true);

        send(&mut ws, json!({"t": "text", "text": "hello", "mode": "unicode"})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "paused");
        send(&mut ws, json!({"t": "tap", "code": KEY_Q})).await;
        send(&mut ws, json!({"t": "volume", "value": 1.0})).await;
        send(&mut ws, json!({"t": "ping", "id": 2})).await;
        recv_kind(&mut ws, "pong").await;

        f.host.set_paused(false);
        recv_kind(&mut ws, "paused").await;
        send(&mut ws, json!({"t": "text", "text": "after", "mode": "unicode"})).await;
        send(&mut ws, json!({"t": "ping", "id": 3})).await;
        recv_kind(&mut ws, "pong").await;
    });
    std::thread::sleep(Duration::from_millis(200));
    let events = f.recorder.take();
    let typed: String =
        events.iter().filter_map(|e| if let Synth::Text { text } = e { Some(text.as_str()) } else { None }).collect();
    assert_eq!(typed, "after", "paused text is never typed: {events:?}");
    assert!(!events.iter().any(|e| matches!(e, Synth::Key { code, .. } if *code == KEY_Q)), "paused keys are dropped");
    assert!(f.delegate.volumes.lock().unwrap().is_empty(), "paused volume changes are dropped");
}

#[test]
fn text_is_capped_at_4k() {
    let f = fixture();
    f.rt.block_on(async {
        let (mut ws, _) = paired(&f, "phone").await;
        send(&mut ws, json!({"t": "text", "text": "x".repeat(4 * 1024 + 1)})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "tooLong");
        send(&mut ws, json!({"t": "edit", "delete": 0, "insert": "y".repeat(4 * 1024 + 1)})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "tooLong");
        send(&mut ws, json!({"t": "edit", "delete": 100_000, "insert": ""})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "tooLong", "a flood of backspaces is refused too");
    });
    std::thread::sleep(Duration::from_millis(100));
    assert!(f.recorder.take().is_empty(), "nothing over the limit is typed");
}

#[test]
fn oversized_messages_close_the_connection() {
    let f = fixture();
    f.rt.block_on(async {
        let (mut ws, _) = paired(&f, "phone").await;
        let huge = json!({"t": "text", "text": "x".repeat(80 * 1024)}).to_string();
        let _ = ws.send(Message::text(huge)).await;
        let closed = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match ws.next().await {
                    None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return true,
                    Some(Ok(_)) => continue,
                }
            }
        })
        .await;
        assert_eq!(closed, Ok(true), "messages over 64 KiB end the connection");
    });
}

#[test]
fn volume_reaches_the_mac_clamped() {
    let f = fixture();
    f.rt.block_on(async {
        let (mut ws, _) = paired(&f, "phone").await;
        send(&mut ws, json!({"t": "volume", "value": 7.5})).await;
        send(&mut ws, json!({"t": "volume", "muted": true})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
    });
    std::thread::sleep(Duration::from_millis(200));
    let volumes = f.delegate.volumes.lock().unwrap().clone();
    assert!(volumes.contains(&(Some(1.0), None)), "{volumes:?}");
    assert!(volumes.contains(&(None, Some(true))), "{volumes:?}");
}

#[test]
fn forgetting_a_device_disconnects_it_and_revokes_its_token() {
    let f = fixture();
    f.rt.block_on(async {
        let (mut ws, welcome) = paired(&f, "phone").await;
        let token = welcome["token"].as_str().unwrap().to_string();
        f.host.forget_device("phone".into());
        let bye = recv_kind(&mut ws, "bye").await;
        assert!(bye.get("reconnect").is_none(), "a removed device must not reconnect on its own");

        let mut ws = connect(&f).await;
        send(&mut ws, hello("phone", json!({"method": "token", "token": token}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "unknown");
    });
    assert!(f.host.trusted_devices().is_empty());
}

#[test]
fn disconnect_and_restart_tell_the_phone_whether_to_come_back() {
    let f = fixture();
    let token = f.rt.block_on(async {
        let mut ws = connect(&f).await;
        send(&mut ws, json!({"t": "hello", "v": 2, "device": {"id": "tab", "name": "Tab", "model": "iPad"}, "auth": {"method": "pair", "code": code(&f)}, "remember": true})).await;
        let welcome = recv(&mut ws).await;
        let session = f.host.connected_devices()[0].session;
        f.host.disconnect(session);
        let bye = recv_kind(&mut ws, "bye").await;
        assert!(bye.get("reconnect").is_none(), "{bye}");
        welcome["token"].as_str().unwrap().to_string()
    });
    let mut ws = f.rt.block_on(async {
        let mut ws = connect(&f).await;
        send(&mut ws, hello("tab", json!({"method": "token", "token": token}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        ws
    });
    f.host.stop();
    f.rt.block_on(async {
        assert_eq!(recv_kind(&mut ws, "bye").await["reconnect"], true);
    });
}

#[test]
fn only_local_host_names_are_served() {
    use crate::server::local_host;
    for ok in [
        "192.168.1.5:8790",
        "127.0.0.1",
        "[::1]:8790",
        "[fd7a:115c:a1e0::1]:8790",
        "localhost:8790",
        "Studio.local:8790",
        "studio.local.",
        "studio:8790",
        "studio.home.arpa",
        "studio.internal:8790",
    ] {
        assert!(local_host(ok), "{ok}");
    }
    for bad in [
        "evil.example:8790",
        "local",
        ".local",
        "studio.local.evil.example",
        "[evil]:80",
        "[::1]evil.example",
        "[::1]:port",
        "localhost.evil.example",
        "studio.ts.net",
        "studio.local.evil.example:8790",
        "home.arpa",
        "internal",
        "studio..local",
        "stu_dio",
        "",
    ] {
        assert!(!local_host(bad), "{bad}");
    }
}

#[test]
fn forwarded_headers_are_never_believed() {
    let f = fixture();
    f.rt.block_on(async {
        let (_ws, _) = paired(&f, "phone").await;
    });
    assert_eq!(f.host.connected_devices()[0].address, "127.0.0.1");
    let request = "GET /api/info HTTP/1.1\r\nHost: mac.example.com\r\nX-Forwarded-Host: localhost\r\nX-Forwarded-For: 10.9.9.9\r\nConnection: close\r\n\r\n";
    let reply = f.rt.block_on(async { exchange(tls_stream(&f).await, request).await });
    assert!(reply.starts_with("HTTP/1.1 421"), "X-Forwarded-Host can't smuggle in a public name: {reply}");
}

#[test]
fn requests_with_a_body_are_refused() {
    let f = fixture();
    f.rt.block_on(async {
        let tcp = TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
        let smuggled = "GET /palmlite.crt HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 48\r\n\r\nGET /palmlite.crt HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        let out = exchange(tcp, smuggled).await;
        assert!(out.starts_with("HTTP/1.1 400"), "{out}");
        assert_eq!(out.matches("HTTP/1.1").count(), 1, "the body is never read as a request: {out}");
    });
}

#[test]
fn device_ids_must_be_plain_text() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(&f).await;
        send(&mut ws, hello(" spaced ", json!({"method": "pair", "code": code(&f)}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "incompatible");
    });
}

#[test]
fn old_clients_are_refused() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(&f).await;
        let mut old = hello("phone", json!({"method": "pair", "code": code(&f)}));
        old["v"] = json!(1);
        send(&mut ws, old).await;
        assert_eq!(recv(&mut ws).await["reason"], "incompatible", "a cached CmdPalm client can't talk to PalmLite");
    });
}

#[test]
fn right_side_modifiers_arrive_from_the_wire_and_unknown_bits_are_refused() {
    let f = fixture();
    f.rt.block_on(async {
        let (mut ws, _) = paired(&f, "phone").await;
        send(&mut ws, json!({"t": "tap", "code": KEY_Q, "mods": 0x100})).await;
        send(&mut ws, json!({"t": "tap", "code": KEY_Q, "mods": 0x1000})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
    });
    std::thread::sleep(Duration::from_millis(200));
    let events = f.recorder.take();
    let right = flags::COMMAND | flags::DEVICE_RIGHT_COMMAND;
    assert_eq!(
        events,
        vec![
            Synth::Flags { code: KEY_RIGHT_COMMAND, flags: right },
            Synth::Key { code: KEY_Q, down: true, flags: right, repeat: false },
            Synth::Key { code: KEY_Q, down: false, flags: right, repeat: false },
            Synth::Flags { code: KEY_RIGHT_COMMAND, flags: 0 },
        ],
        "only the tap with known bits is typed"
    );
}

#[test]
fn typing_stops_when_the_device_disconnects() {
    let f = fixture_with(true);
    f.rt.block_on(async {
        let (mut ws, _) = paired(&f, "phone").await;
        send(&mut ws, json!({"t": "text", "text": "a".repeat(2000), "mode": "keystrokes"})).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(ws);
    });
    std::thread::sleep(Duration::from_millis(600));
    let before = f.recorder.take().len();
    std::thread::sleep(Duration::from_millis(400));
    let after = f.recorder.take().len();
    assert!(before < 2 * 2000, "typing was cut short: {before} events");
    assert_eq!(after, 0, "nothing more is typed once the phone is gone");
}

#[test]
fn a_phone_cannot_queue_more_than_16k_of_untyped_text() {
    let f = fixture_with(true);
    f.rt.block_on(async {
        let (mut ws, _) = paired(&f, "phone").await;
        // Typing key by key is slow, so these pile up faster than they type.
        for _ in 0..4 {
            send(&mut ws, json!({"t": "text", "text": "a".repeat(4000), "mode": "keystrokes"})).await;
        }
        send(&mut ws, json!({"t": "text", "text": "b".repeat(4000), "mode": "keystrokes"})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "busy", "the fifth is refused while the rest type");
        send(&mut ws, json!({"t": "edit", "delete": 0, "insert": "c".repeat(1000)})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "busy", "live typing counts too");
    });
}

#[test]
fn every_start_issues_a_new_pairing_code() {
    let f = fixture();
    let before = code(&f);
    f.host.stop();
    f.host.start().unwrap();
    assert_ne!(code(&f), before, "a code shown before phone control was turned off never works again");
}
