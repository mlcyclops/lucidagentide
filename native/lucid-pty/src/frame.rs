// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The frames lucid-pty and the engine speak (desktop/terminal_host.ts mirrors them): one kind byte, the payload
//! length as a little-endian u32, then the payload.
//!
//! Engine to lucid-pty (stdin):  `I` input bytes for the program; `R` resize, cols then rows as little-endian u16;
//!                               `K` end the program (also what stdin closing means).
//! lucid-pty to engine (stdout): `S` started, the program's pid as a little-endian u32; `O` output bytes;
//!                               `X` exited, the exit code as a little-endian u32; `E` an error, UTF-8 text.

pub const INPUT: u8 = b'I';
pub const RESIZE: u8 = b'R';
pub const KILL: u8 = b'K';
pub const STARTED: u8 = b'S';
pub const OUTPUT: u8 = b'O';
pub const EXIT: u8 = b'X';
pub const ERROR: u8 = b'E';

/// A frame that claims more is a broken or hostile peer: lucid-pty ends the program rather than buffer it.
pub const MAX_FRAME: usize = 1024 * 1024;
/// The smallest and largest terminal the engine may ask for, in cells.
pub const MIN_DIM: u16 = 2;
pub const MAX_DIM: u16 = 1000;

pub fn encode(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(kind);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// A terminal size the engine may ask for, or None.
pub fn dim(n: u16) -> Option<u16> {
    (MIN_DIM..=MAX_DIM).contains(&n).then_some(n)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Msg {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Kill,
}

/// Incremental decoder over the engine's stdin: push what was read, then take every whole frame.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next whole frame, None when more bytes are needed, or an error for a frame no engine sends.
    pub fn next(&mut self) -> Result<Option<Msg>, String> {
        if self.buf.len() < 5 {
            return Ok(None);
        }
        let kind = self.buf[0];
        let len = u32::from_le_bytes([self.buf[1], self.buf[2], self.buf[3], self.buf[4]]) as usize;
        if len > MAX_FRAME {
            return Err(format!("a frame of {len} bytes is over the {MAX_FRAME} byte cap"));
        }
        if self.buf.len() < 5 + len {
            return Ok(None);
        }
        let payload: Vec<u8> = self.buf[5..5 + len].to_vec();
        self.buf.drain(..5 + len);
        match kind {
            INPUT => Ok(Some(Msg::Input(payload))),
            RESIZE => {
                if payload.len() != 4 {
                    return Err("a resize frame carries exactly 4 bytes".into());
                }
                let cols = dim(u16::from_le_bytes([payload[0], payload[1]]));
                let rows = dim(u16::from_le_bytes([payload[2], payload[3]]));
                match (cols, rows) {
                    (Some(cols), Some(rows)) => Ok(Some(Msg::Resize { cols, rows })),
                    _ => Err(format!("a terminal is {MIN_DIM} to {MAX_DIM} cells on each side")),
                }
            }
            KILL => Ok(Some(Msg::Kill)),
            other => Err(format!("unknown frame kind {other:#04x}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resize(cols: u16, rows: u16) -> Vec<u8> {
        let mut p = cols.to_le_bytes().to_vec();
        p.extend_from_slice(&rows.to_le_bytes());
        encode(RESIZE, &p)
    }

    #[test]
    fn frames_round_trip_whole_and_split() {
        let mut wire = encode(INPUT, b"echo hi\r");
        wire.extend(resize(120, 40));
        wire.extend(encode(KILL, &[]));
        // Fed one byte at a time, the decoder yields the same three messages as fed whole.
        let mut d = Decoder::default();
        let mut got = Vec::new();
        for b in &wire {
            d.push(std::slice::from_ref(b));
            while let Some(m) = d.next().unwrap() {
                got.push(m);
            }
        }
        assert_eq!(got, vec![Msg::Input(b"echo hi\r".to_vec()), Msg::Resize { cols: 120, rows: 40 }, Msg::Kill]);
        let mut whole = Decoder::default();
        whole.push(&wire);
        assert_eq!(whole.next().unwrap(), Some(Msg::Input(b"echo hi\r".to_vec())));
        assert_eq!(whole.next().unwrap(), Some(Msg::Resize { cols: 120, rows: 40 }));
        assert_eq!(whole.next().unwrap(), Some(Msg::Kill));
        assert_eq!(whole.next().unwrap(), None);
    }

    #[test]
    fn header_layout_is_kind_then_le_length() {
        assert_eq!(encode(OUTPUT, b"ab"), vec![b'O', 2, 0, 0, 0, b'a', b'b']);
        assert_eq!(encode(EXIT, &7u32.to_le_bytes()), vec![b'X', 4, 0, 0, 0, 7, 0, 0, 0]);
    }

    #[test]
    fn refuses_sizes_out_of_range_and_malformed_resizes() {
        for (c, r) in [(0, 24), (80, 1), (1001, 24), (80, 5000)] {
            let mut d = Decoder::default();
            d.push(&resize(c, r));
            assert!(d.next().is_err(), "{c}x{r} was accepted");
        }
        let mut d = Decoder::default();
        d.push(&encode(RESIZE, &[80, 0]));
        assert!(d.next().is_err());
    }

    #[test]
    fn refuses_unknown_kinds_and_oversize_frames() {
        let mut d = Decoder::default();
        d.push(&encode(b'Z', b""));
        assert!(d.next().is_err());
        let mut big = Decoder::default();
        big.push(&[INPUT]);
        big.push(&((MAX_FRAME as u32) + 1).to_le_bytes());
        assert!(big.next().is_err());
    }

    #[test]
    fn waits_for_the_whole_payload() {
        let mut d = Decoder::default();
        let wire = encode(INPUT, b"abcdef");
        d.push(&wire[..7]);
        assert_eq!(d.next().unwrap(), None);
        d.push(&wire[7..]);
        assert_eq!(d.next().unwrap(), Some(Msg::Input(b"abcdef".to_vec())));
    }
}
