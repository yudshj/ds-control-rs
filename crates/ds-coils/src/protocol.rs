//! stdin/stdout binary protocol between the App and ds-coils.
//!
//! Request frame on stdin (little-endian):
//!
//! ```text
//! [u32 len][u8 tag][payload ...]      len = number of bytes after the length prefix (tag + payload)
//! ```
//!
//! Replies on stdout are deliberately tiny and unframed:
//!
//! ```text
//! Start      -> [u8 status: 0=ok, 1=err][u32 msg_len][UTF-8 message (empty on success)]
//! IsRunning  -> [u8 running: 1 or 0]
//! Play/Stop/Shutdown -> no reply
//! ```
//!
//! Tags:
//!   0x01 Start       (no payload)
//!   0x02 IsRunning   (no payload)
//!   0x03 Play        payload: u32 sample_count, then sample_count f32 left,
//!                    then sample_count f32 right (all little-endian)
//!   0x04 Stop        (no payload) — clears the mixer's clips, leaves the audio unit running
//!   0x05 Shutdown    (no payload) — stop the audio unit and exit; EOF on stdin does the same
//!
//! Play adds a clip to `HapticMixer` (clips may overlap); use Stop to silence everything.

use std::io::{self, ErrorKind, Read, Write};

pub const TAG_START: u8 = 0x01;
pub const TAG_IS_RUNNING: u8 = 0x02;
pub const TAG_PLAY: u8 = 0x03;
pub const TAG_STOP: u8 = 0x04;
pub const TAG_SHUTDOWN: u8 = 0x05;

/// Same ceiling as upstream CoilWire: far larger than any real sound; a larger frame is a broken pipe.
pub const MAX_FRAME_LEN: usize = 256 << 20;

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Start,
    IsRunning,
    Play { left: Vec<f32>, right: Vec<f32> },
    Stop,
    Shutdown,
}

/// Read exactly `buf.len()` bytes. `Ok(false)` means clean EOF before any byte; a partial read
/// followed by EOF is an error (truncated frame).
fn read_exact_or_eof(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<bool> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => {
                if filled == 0 {
                    return Ok(false);
                }
                return Err(io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "stream ended inside a frame",
                ));
            }
            Ok(count) => filled += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

/// Read one request frame. `Ok(None)` is a clean EOF at a frame boundary (the App closed stdin).
pub fn read_request(reader: &mut impl Read) -> Result<Option<Request>, String> {
    let mut header = [0u8; 4];
    match read_exact_or_eof(reader, &mut header) {
        Ok(false) => return Ok(None),
        Ok(true) => {}
        Err(error) => return Err(format!("cannot read frame length: {error}")),
    }
    let length = u32::from_le_bytes(header) as usize;
    if length == 0 {
        return Err("zero-length frame".to_string());
    }
    if length > MAX_FRAME_LEN {
        return Err(format!(
            "frame length {length} exceeds the {MAX_FRAME_LEN}-byte limit"
        ));
    }
    let mut body = vec![0u8; length];
    match read_exact_or_eof(reader, &mut body) {
        Ok(true) => {}
        Ok(false) => return Err("stream ended before the frame body".to_string()),
        Err(error) => return Err(format!("cannot read frame body: {error}")),
    }
    parse_request_body(&body).map(Some)
}

/// Parse the tag + payload of one frame (the bytes after the u32 length prefix).
pub fn parse_request_body(body: &[u8]) -> Result<Request, String> {
    let Some((&tag, payload)) = body.split_first() else {
        return Err("empty frame".to_string());
    };
    match tag {
        TAG_START => Ok(Request::Start),
        TAG_IS_RUNNING => Ok(Request::IsRunning),
        TAG_PLAY => parse_play(payload),
        TAG_STOP => Ok(Request::Stop),
        TAG_SHUTDOWN => Ok(Request::Shutdown),
        other => Err(format!("unknown request tag 0x{other:02x}")),
    }
}

fn parse_play(payload: &[u8]) -> Result<Request, String> {
    if payload.len() < 4 {
        return Err("Play frame is missing its u32 sample_count".to_string());
    }
    let sample_count =
        u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
    let side_bytes = sample_count
        .checked_mul(4)
        .ok_or_else(|| "Play sample_count overflows usize".to_string())?;
    let expected = 4usize
        .checked_add(
            side_bytes
                .checked_mul(2)
                .ok_or_else(|| "Play payload size overflows usize".to_string())?,
        )
        .ok_or_else(|| "Play payload size overflows usize".to_string())?;
    if payload.len() != expected {
        return Err(format!(
            "Play payload length mismatch: sample_count {sample_count} needs {expected} bytes, got {}",
            payload.len()
        ));
    }
    let left_end = 4 + side_bytes;
    let mut left = Vec::with_capacity(sample_count);
    for chunk in payload[4..left_end].chunks(4) {
        left.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    let mut right = Vec::with_capacity(sample_count);
    for chunk in payload[left_end..].chunks(4) {
        right.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok(Request::Play { left, right })
}

/// Reply to Start: `[status u8][msg_len u32 LE][UTF-8 message]`, flushed. Empty message on success.
pub fn write_start_reply(writer: &mut impl Write, result: Result<(), &str>) -> io::Result<()> {
    let (status, message) = match result {
        Ok(()) => (0u8, ""),
        Err(message) => (1u8, message),
    };
    let bytes = message.as_bytes();
    let length = u32::try_from(bytes.len())
        .map_err(|_| io::Error::new(ErrorKind::InvalidInput, "reply message too long"))?;
    writer.write_all(&[status])?;
    writer.write_all(&length.to_le_bytes())?;
    writer.write_all(bytes)?;
    writer.flush()
}

/// Reply to IsRunning: a single byte 1 (running) or 0.
pub fn write_is_running_reply(writer: &mut impl Write, running: bool) -> io::Result<()> {
    writer.write_all(&[u8::from(running)])?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn frame(tag: u8, payload: &[u8]) -> Vec<u8> {
        let len = (1 + payload.len()) as u32;
        let mut out = Vec::with_capacity(4 + 1 + payload.len());
        out.extend_from_slice(&len.to_le_bytes());
        out.push(tag);
        out.extend_from_slice(payload);
        out
    }

    fn play_frame(left: &[f32], right: &[f32]) -> Vec<u8> {
        let count = left.len().min(right.len());
        let mut payload = Vec::new();
        payload.extend_from_slice(&(count as u32).to_le_bytes());
        for value in &left[..count] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        for value in &right[..count] {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        frame(TAG_PLAY, &payload)
    }

    #[test]
    fn reads_simple_requests() {
        for (tag, expected) in [
            (TAG_START, Request::Start),
            (TAG_IS_RUNNING, Request::IsRunning),
            (TAG_STOP, Request::Stop),
            (TAG_SHUTDOWN, Request::Shutdown),
        ] {
            let bytes = frame(tag, &[]);
            let mut cursor = Cursor::new(bytes);
            assert_eq!(read_request(&mut cursor).unwrap(), Some(expected));
            assert_eq!(read_request(&mut cursor).unwrap(), None);
        }
    }

    #[test]
    fn reads_play_frame_with_little_endian_floats() {
        let left = [0.0f32, 0.25, -0.5, 1.0];
        let right = [-0.125f32, 0.75, 0.0, -1.0];
        let mut cursor = Cursor::new(play_frame(&left, &right));
        let request = read_request(&mut cursor).unwrap().unwrap();
        match request {
            Request::Play {
                left: got_left,
                right: got_right,
            } => {
                assert_eq!(got_left, left);
                assert_eq!(got_right, right);
            }
            other => panic!("unexpected request: {other:?}"),
        }
        assert_eq!(read_request(&mut cursor).unwrap(), None);
    }

    #[test]
    fn reads_zero_sample_play_and_multiple_frames() {
        let mut bytes = play_frame(&[], &[]);
        bytes.extend_from_slice(&frame(TAG_START, &[]));
        bytes.extend_from_slice(&frame(TAG_STOP, &[]));
        let mut cursor = Cursor::new(bytes);
        assert_eq!(
            read_request(&mut cursor).unwrap(),
            Some(Request::Play {
                left: Vec::new(),
                right: Vec::new()
            })
        );
        assert_eq!(read_request(&mut cursor).unwrap(), Some(Request::Start));
        assert_eq!(read_request(&mut cursor).unwrap(), Some(Request::Stop));
        assert_eq!(read_request(&mut cursor).unwrap(), None);
    }

    #[test]
    fn clean_eof_and_truncated_frames_differ() {
        let mut empty = Cursor::new(Vec::<u8>::new());
        assert_eq!(read_request(&mut empty).unwrap(), None);
        // Partial length prefix.
        let mut partial = Cursor::new(vec![1u8, 0]);
        assert!(read_request(&mut partial).is_err());
        // Complete length prefix, truncated body.
        let mut truncated = Cursor::new(vec![5u8, 0, 0, 0, TAG_START]);
        assert!(read_request(&mut truncated).is_err());
        // Partial frame body after a valid first frame.
        let mut bytes = frame(TAG_IS_RUNNING, &[]);
        bytes.extend_from_slice(&[2, 0, 0, 0, TAG_START]);
        let mut cursor = Cursor::new(bytes);
        assert_eq!(read_request(&mut cursor).unwrap(), Some(Request::IsRunning));
        assert!(read_request(&mut cursor).is_err());
    }

    #[test]
    fn rejects_zero_length_huge_length_and_unknown_tags() {
        let mut zero = Cursor::new(vec![0u8, 0, 0, 0]);
        assert!(read_request(&mut zero).is_err());
        // Only the length header is present; the limit is checked before allocating/reading the body.
        let too_big = (MAX_FRAME_LEN as u32 + 1).to_le_bytes().to_vec();
        let mut huge = Cursor::new(too_big);
        assert!(read_request(&mut huge).is_err());
        assert!(parse_request_body(&[0x7f]).is_err());
        assert!(parse_request_body(&[]).is_err());
    }

    #[test]
    fn rejects_malformed_play_payloads() {
        // Missing sample_count.
        assert!(parse_request_body(&[TAG_PLAY]).is_err());
        assert!(parse_request_body(&[TAG_PLAY, 1, 0, 0]).is_err());
        // sample_count=2 needs 4 + 2*2*4 = 20 payload bytes; supply only 16 (one side + one sample).
        let mut payload = 2u32.to_le_bytes().to_vec();
        payload.extend_from_slice(&[0u8; 12]);
        let mut body = vec![TAG_PLAY];
        body.extend_from_slice(&payload);
        assert!(parse_request_body(&body).is_err());
        // Absurd count must not panic or allocate.
        let mut bad = vec![TAG_PLAY];
        bad.extend_from_slice(&u32::MAX.to_le_bytes());
        bad.extend_from_slice(&[0u8; 8]);
        assert!(parse_request_body(&bad).is_err());
    }

    #[test]
    fn writes_start_and_running_replies() {
        let mut ok = Vec::new();
        write_start_reply(&mut ok, Ok(())).unwrap();
        assert_eq!(ok, vec![0, 0, 0, 0, 0]);

        let mut err = Vec::new();
        write_start_reply(&mut err, Err("no device")).unwrap();
        assert_eq!(err[0], 1);
        assert_eq!(&err[1..5], &9u32.to_le_bytes());
        assert_eq!(&err[5..], b"no device");

        let mut running = Vec::new();
        write_is_running_reply(&mut running, true).unwrap();
        assert_eq!(running, vec![1]);
        let mut stopped = Vec::new();
        write_is_running_reply(&mut stopped, false).unwrap();
        assert_eq!(stopped, vec![0]);
    }

    #[test]
    fn reads_fragmented_input_across_reads() {
        struct Trickle<'a> {
            data: &'a [u8],
            pos: usize,
        }
        impl Read for Trickle<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.pos >= self.data.len() || buf.is_empty() {
                    return Ok(0);
                }
                buf[0] = self.data[self.pos];
                self.pos += 1;
                Ok(1)
            }
        }
        let bytes = play_frame(&[0.5, -0.5], &[0.25, -0.25]);
        let mut reader = Trickle {
            data: &bytes,
            pos: 0,
        };
        match read_request(&mut reader).unwrap().unwrap() {
            Request::Play { left, right } => {
                assert_eq!(left, vec![0.5, -0.5]);
                assert_eq!(right, vec![0.25, -0.25]);
            }
            other => panic!("unexpected request: {other:?}"),
        }
    }
}
