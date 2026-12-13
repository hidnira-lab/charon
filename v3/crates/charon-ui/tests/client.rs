//! The window's client against the fake core, and against a service it cannot
//! talk to, over real named pipes.
#![cfg(windows)]

use charon_core::ipc;
use charon_core::proto::{
    Empty, Envelope, ErrorCode, HelloAck, NoticeKind, Phase, command::Kind as Cmd,
    envelope::Payload,
};
use charon_core::scenario;
use charon_service::pipe::{Conn, win};
use charon_ui::client::{Client, Link, Snapshot};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn pipe(tag: &str) -> String {
    format!(r"\\.\pipe\charon-ui-test-{}-{tag}", std::process::id())
}

fn client(name: String) -> Client {
    Client::start(
        move || win::connect(&name).map(|c| Arc::new(c) as Arc<dyn Conn>),
        || {},
    )
}

fn serve(name: &str, file: &str, speed: f64, auto: bool) {
    let path = format!("{}/../../scenarios/{file}", env!("CARGO_MANIFEST_DIR"));
    let sc = scenario::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
    let server = charon_fake::server(sc, speed, auto);
    let sid = win::current_user_sid().unwrap();
    let listener = win::Listener::bind(name, &sid).unwrap();
    std::thread::spawn(move || win::serve(listener, &server, &sid, |why| panic!("{why}")));
}

fn wait(client: &Client, what: &str, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let s = client.snapshot();
        if done(&s) {
            return s;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn connects_when_the_user_asks_and_reads_the_config() {
    let name = pipe("connect");
    // The window may start before the service: it keeps trying.
    let c = client(name.clone());
    assert!(
        !c.send(Cmd::Connect(Empty {})),
        "there is nobody to send to"
    );
    serve(&name, "successful_connect.json", 1000.0, false);
    let s = wait(&c, "the config", |s| !s.config.servers.is_empty());
    assert_eq!(s.link, Link::Ready);
    assert_eq!(s.service_version, "fakecore");
    assert_eq!(s.status.phase(), Phase::Idle);

    assert!(c.send(Cmd::Disconnect(Empty {})));
    let s = wait(&c, "the refusal", |s| s.error.is_some());
    assert_eq!(s.error.unwrap().code(), ErrorCode::ErrorNotAllowedInState);
    assert_eq!(s.status.phase(), Phase::Idle);

    c.send(Cmd::Connect(Empty {}));
    let s = wait(&c, "Up", |s| s.status.phase() == Phase::Up);
    assert_eq!(s.status.egress_address, "192.0.2.10");
}

#[test]
fn keeps_notices_until_they_are_taken() {
    let name = pipe("notice");
    serve(&name, "xray_crash_and_recovery.json", 100_000.0, true);
    let c = client(name);
    wait(&c, "a notice", |s| !s.notices.is_empty());
    assert_eq!(c.take_notices()[0].kind(), NoticeKind::NoticeTrafficHeld);
}

#[test]
fn says_when_the_service_speaks_another_protocol() {
    let name = pipe("mismatch");
    let sid = win::current_user_sid().unwrap();
    let mut listener = win::Listener::bind(&name, &sid).unwrap();
    std::thread::spawn(move || {
        let conn = listener.accept().unwrap().unwrap();
        let mut frame = Vec::new();
        ipc::write(
            &mut frame,
            &Envelope {
                request_id: 1,
                payload: Some(Payload::HelloAck(HelloAck {
                    protocol_version: 7,
                    error: Some(Default::default()),
                    ..Default::default()
                })),
                ..Default::default()
            },
        )
        .unwrap();
        conn.write_all(&frame).unwrap();
        std::thread::sleep(Duration::from_secs(20));
    });
    let c = client(name);
    wait(&c, "the mismatch", |s| {
        s.link
            == Link::NeedsUpdate {
                service_protocol: 7,
            }
    });
}
