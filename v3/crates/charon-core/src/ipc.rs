//! Frames between the UI and the core: a 4 byte big endian length, then one
//! protobuf `Envelope`. The same format as the v2 pipe (`core/ipc/frame.go`).

use crate::proto::Envelope;
use prost::Message;
use std::io::{self, Read, Write};

/// The largest frame body accepted, 1 MiB.
pub const MAX_FRAME: usize = 1 << 20;

pub fn write(w: &mut impl Write, env: &Envelope) -> io::Result<()> {
    let body = env.encode_to_vec();
    if body.len() > MAX_FRAME {
        return Err(too_large());
    }
    let mut buf = Vec::with_capacity(4 + body.len());
    buf.extend((body.len() as u32).to_be_bytes());
    buf.extend(body);
    w.write_all(&buf)
}

fn too_large() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "frame larger than 1 MiB")
}

/// Reads one frame. The length is checked before anything is allocated.
pub fn read(r: &mut impl Read) -> io::Result<Envelope> {
    let mut head = [0; 4];
    r.read_exact(&mut head)?;
    let n = u32::from_be_bytes(head) as usize;
    if n > MAX_FRAME {
        return Err(too_large());
    }
    let mut body = vec![0; n];
    r.read_exact(&mut body)?;
    Envelope::decode(body.as_slice()).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Event, LogBatch, LogLine, Phase, Status, envelope, event};

    #[test]
    fn a_frame_round_trips() {
        let env = Envelope {
            protocol_version: 1,
            payload: Some(envelope::Payload::Event(Event {
                kind: Some(event::Kind::StatusChanged(Status {
                    phase: Phase::Up as i32,
                    ..Default::default()
                })),
            })),
            ..Default::default()
        };
        let mut buf = vec![];
        write(&mut buf, &env).unwrap();
        assert_eq!(&buf[..4], &(buf.len() as u32 - 4).to_be_bytes());
        assert_eq!(read(&mut buf.as_slice()).unwrap(), env);
    }

    #[test]
    fn an_oversized_length_is_refused_before_reading_the_body() {
        let head = ((MAX_FRAME + 1) as u32).to_be_bytes();
        let err = read(&mut head.as_slice()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    fn sized(body: usize) -> Envelope {
        // The text of a log line is the easiest way to an envelope of an exact size.
        let env = |n: usize| Envelope {
            payload: Some(envelope::Payload::Event(Event {
                kind: Some(event::Kind::Logs(LogBatch {
                    lines: vec![LogLine {
                        text: "x".repeat(n),
                        ..Default::default()
                    }],
                    ..Default::default()
                })),
            })),
            ..Default::default()
        };
        let overhead = env(body).encoded_len() - body;
        let env = env(body - overhead);
        assert_eq!(env.encoded_len(), body);
        env
    }

    #[test]
    fn a_frame_at_the_limit_passes_and_one_byte_more_is_not_written() {
        let mut buf = vec![];
        write(&mut buf, &sized(MAX_FRAME)).unwrap();
        assert!(read(&mut buf.as_slice()).is_ok());

        let mut buf = vec![];
        let err = write(&mut buf, &sized(MAX_FRAME + 1)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(buf.is_empty(), "nothing of a refused frame is sent");
    }

    #[test]
    fn a_truncated_frame_and_a_garbage_body_fail() {
        let short = read(&mut [0, 0, 0, 5, b'a', b'b'].as_slice()).unwrap_err();
        assert_eq!(short.kind(), io::ErrorKind::UnexpectedEof);
        let garbage = read(&mut [0, 0, 0, 4, 0xff, 0xff, 0xff, 0xff].as_slice()).unwrap_err();
        assert_eq!(garbage.kind(), io::ErrorKind::InvalidData);
    }

    /// Every message the Go core wrote, framed by Rust: the length, then exactly
    /// the bytes Go produced.
    #[test]
    fn golden_messages_frame_byte_for_byte() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../proto/fixtures/v1");
        let mut n = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let body = std::fs::read(entry.unwrap().path()).unwrap();
            let mut framed = (body.len() as u32).to_be_bytes().to_vec();
            framed.extend(&body);

            let env = read(&mut framed.as_slice()).unwrap();
            let mut out = vec![];
            write(&mut out, &env).unwrap();
            assert_eq!(out, framed);
            n += 1;
        }
        assert_eq!(n, 11);
    }
}
