//! Frames between the UI and the core: a 4 byte big endian length, then one
//! protobuf `Envelope`. The same format as the v2 pipe (`core/ipc/frame.go`).

use crate::proto::Envelope;
use prost::Message;
use std::io::{self, Read, Write};

/// The largest frame body accepted, 1 MiB.
pub const MAX_FRAME: usize = 1 << 20;

pub fn write(w: &mut impl Write, env: &Envelope) -> io::Result<()> {
    let body = env.encode_to_vec();
    let mut buf = Vec::with_capacity(4 + body.len());
    buf.extend((body.len() as u32).to_be_bytes());
    buf.extend(body);
    w.write_all(&buf)
}

/// Reads one frame. The length is checked before anything is allocated.
pub fn read(r: &mut impl Read) -> io::Result<Envelope> {
    let mut head = [0; 4];
    r.read_exact(&mut head)?;
    let n = u32::from_be_bytes(head) as usize;
    if n > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame larger than 1 MiB",
        ));
    }
    let mut body = vec![0; n];
    r.read_exact(&mut body)?;
    Envelope::decode(body.as_slice()).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Event, Phase, Status, envelope, event};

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
}
