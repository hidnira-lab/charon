//! These tests open a real named pipe and talk to it from a real file handle,
//! the way the UI does.

use super::*;
use crate::pipe::{Handler, HelloInfo, Options, Rings};
use charon_core::ipc;
use charon_core::proto::{
    Command, Empty, Envelope, Hello, Notice, Response, Status, command::Kind as Cmd,
    envelope::Payload, event, response,
};
use std::fs::{File, OpenOptions};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

struct Echo;

impl Handler for Echo {
    fn hello(&self) -> HelloInfo {
        HelloInfo {
            service_version: "t".into(),
            xray_version: "x".into(),
            config_version: 1,
            status: Status::default(),
        }
    }
    fn command(&self, _: Command) -> Response {
        Response {
            kind: Some(response::Kind::Ack(Empty {})),
        }
    }
}

struct Rig {
    name: String,
    server: Server,
    stopper: Stopper,
    accept: Option<JoinHandle<io::Result<()>>>,
    refused: Arc<Mutex<Vec<String>>>,
}

fn unique_name() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!(
        r"\\.\pipe\charon-v3-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    )
}

impl Rig {
    fn new(allowed_sid: &str) -> Self {
        Self::with_acl(allowed_sid, allowed_sid)
    }

    /// `acl_sid` is who the pipe lets in (SDDL), `allowed_sid` who `serve` accepts.
    fn with_acl(acl_sid: &str, allowed_sid: &str) -> Self {
        let name = unique_name();
        let listener = Listener::bind(&name, acl_sid).unwrap();
        let stopper = listener.stopper();
        let server = Server::new(
            Arc::new(Echo),
            Rings::default(),
            Options {
                ping_every: Duration::from_secs(60),
                ..Default::default()
            },
        );
        let refused = Arc::new(Mutex::new(vec![]));
        let accept = {
            let (server, refused, sid) = (server.clone(), refused.clone(), allowed_sid.to_string());
            thread::spawn(move || {
                serve(listener, &server, &sid, |why| {
                    refused.lock().unwrap().push(why.to_string())
                })
            })
        };
        Self {
            name,
            server,
            stopper,
            accept: Some(accept),
            refused,
        }
    }

    fn open(&self) -> File {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.name)
            .unwrap()
    }

    fn stop(&mut self) {
        self.stopper.stop();
        self.accept.take().unwrap().join().unwrap().unwrap();
    }
}

fn hello(f: &mut File) -> Envelope {
    let env = Envelope {
        protocol_version: 1,
        request_id: 1,
        payload: Some(Payload::Hello(Hello {
            min_protocol_version: 1,
            max_protocol_version: 1,
            ..Default::default()
        })),
    };
    ipc::write(f, &env).unwrap();
    ipc::read(f).unwrap()
}

fn command(f: &mut File, id: u64, kind: Cmd) -> Envelope {
    let env = Envelope {
        protocol_version: 1,
        request_id: id,
        payload: Some(Payload::Command(Command { kind: Some(kind) })),
    };
    ipc::write(f, &env).unwrap();
    ipc::read(f).unwrap()
}

#[test]
fn the_sddl_grants_system_and_admins_and_only_the_named_user_besides() {
    assert_eq!(pipe_sddl("").unwrap(), "D:P(A;;GA;;;SY)(A;;GA;;;BA)");
    assert_eq!(
        pipe_sddl(" S-1-5-21-1-2-3-1001 ").unwrap(),
        "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;S-1-5-21-1-2-3-1001)"
    );
    for bad in [
        "S-1-5",
        "S-1-",
        "S-1-5-x",
        "S-2-5-21-1",
        "BA",
        "S-1-5-21-1)(A;;GA;;;WD",
    ] {
        assert!(pipe_sddl(bad).is_err(), "{bad} was accepted");
    }
}

#[test]
fn a_real_client_says_hello_sends_a_command_and_gets_an_event_while_a_read_is_pending() {
    let sid = current_user_sid().unwrap();
    let mut rig = Rig::new(&sid);
    let mut ui = rig.open();

    let ack = hello(&mut ui);
    assert!(matches!(ack.payload, Some(Payload::HelloAck(ref a)) if a.service_version == "t"));
    let reply = command(&mut ui, 7, Cmd::Connect(Empty {}));
    assert_eq!(reply.request_id, 7);
    assert!(matches!(reply.payload, Some(Payload::Response(_))));

    // The server's reader is blocked in a read on this pipe right now, and its
    // writer still gets the event through: that is what overlapped I/O is for.
    rig.server.notice(&Notice::default());
    let ev = ipc::read(&mut ui).unwrap();
    assert!(matches!(
        ev.payload,
        Some(Payload::Event(charon_core::proto::Event {
            kind: Some(event::Kind::Notice(_))
        }))
    ));
    rig.stop();
}

#[test]
fn frames_far_bigger_than_the_pipe_buffer_cross_in_both_directions() {
    let sid = current_user_sid().unwrap();
    let mut rig = Rig::new(&sid);
    let mut ui = rig.open();
    hello(&mut ui);

    // Server to client: about 900 KB in one frame.
    let big = "x".repeat(900_000);
    rig.server.status(&Status {
        active_server_id: big.clone(),
        ..Default::default()
    });
    let Some(Payload::Event(charon_core::proto::Event {
        kind: Some(event::Kind::StatusChanged(s)),
    })) = ipc::read(&mut ui).unwrap().payload
    else {
        panic!("want the status")
    };
    assert_eq!(s.active_server_id, big);

    // Client to server.
    let cfg = charon_core::proto::Config {
        servers: vec![charon_core::proto::Server {
            display_name: big,
            ..Default::default()
        }],
        ..Default::default()
    };
    let reply = command(&mut ui, 2, Cmd::SetConfig(cfg));
    assert!(matches!(reply.payload, Some(Payload::Response(_))));
    rig.stop();
}

#[test]
fn the_pipe_itself_refuses_a_user_that_is_not_listed() {
    // The ACL lists a SID that is not ours; Windows refuses the open.
    let mut rig = Rig::with_acl("S-1-5-21-1-2-3-4", "S-1-5-21-1-2-3-4");
    match OpenOptions::new().read(true).write(true).open(&rig.name) {
        Err(e) => assert_eq!(e.kind(), io::ErrorKind::PermissionDenied),
        // An elevated run is in Administrators, which the ACL lets in.
        Ok(_) => eprintln!("skipped: running elevated"),
    }
    rig.stop();
}

#[test]
fn a_client_the_acl_lets_in_but_serve_does_not_know_is_dropped_before_any_hello() {
    let mut rig = Rig::with_acl(&current_user_sid().unwrap(), "S-1-5-21-1-2-3-4");
    let mut ui = rig.open();
    let env = Envelope {
        protocol_version: 1,
        request_id: 1,
        payload: Some(Payload::Hello(Hello {
            min_protocol_version: 1,
            max_protocol_version: 1,
            ..Default::default()
        })),
    };
    // The write may already fail; either way no ack comes back.
    let _ = ipc::write(&mut ui, &env);
    assert!(
        ipc::read(&mut ui).is_err(),
        "an unauthorized client got an answer"
    );

    for _ in 0..200 {
        if !rig.refused.lock().unwrap().is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let why = rig.refused.lock().unwrap().clone();
    assert_eq!(why.len(), 1);
    assert!(
        why[0].contains("unauthorized pipe client SID"),
        "{}",
        why[0]
    );
    rig.stop();
}

#[test]
fn the_pipe_name_cannot_be_taken_by_a_second_listener() {
    let name = unique_name();
    let _first = Listener::bind(&name, "").unwrap();
    assert!(Listener::bind(&name, "").is_err());
}

#[test]
fn stopping_the_listener_ends_accept_and_removes_the_pipe() {
    let mut rig = Rig::new("");
    let name = rig.name.clone();
    rig.stop();
    // The listener is gone with the accept thread, and so is the name.
    assert!(
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
            .is_err()
    );
}

#[test]
fn close_frees_a_server_reader_that_is_blocked_and_the_client_sees_the_end() {
    let sid = current_user_sid().unwrap();
    let mut rig = Rig::new(&sid);
    let mut ui = rig.open();
    hello(&mut ui);

    rig.server.close();
    assert!(
        ipc::read(&mut ui).is_err(),
        "the client should see the pipe end"
    );
    for _ in 0..300 {
        if rig.server.client_count() == 0 {
            rig.stop();
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("the server's reader stayed blocked after close");
}

#[test]
fn a_client_that_vanishes_frees_its_slot() {
    let sid = current_user_sid().unwrap();
    let mut rig = Rig::new(&sid);
    for _ in 0..4 {
        let mut ui = rig.open();
        hello(&mut ui);
        drop(ui);
    }
    for _ in 0..300 {
        if rig.server.client_count() == 0 {
            rig.stop();
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("clients stayed registered: {}", rig.server.client_count());
}
