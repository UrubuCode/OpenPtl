//! What the application and the browser bridge must agree on: the frame
//! format and the address of the local channel.
//!
//! Compiled into both binaries. It depends only on the standard library and the
//! digest, so the bridge keeps not knowing the vault.

use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

pub const PROTOCOL_VERSION: u32 = 1;
/// Ceiling of one message. Ours are hundreds of bytes; without a ceiling, a
/// forged length would reserve gigabytes.
pub const MAX_MESSAGE: usize = 64 * 1024;

/// Address of the channel of the application that uses this data directory.
///
/// It derives from the same directory the instance lock protects: one instance,
/// one channel. On Windows pipes live in a single namespace, hence the digest.
pub fn channel_path(storage_root: &Path) -> PathBuf {
    named_channel(storage_root, "browser")
}

/// Version of what is spoken on the AI channel, in `backend/agent/server.rs`.
///
/// 2 since the handshake proves a key. A bridge from before that sends no
/// key and would never answer the challenge, so it would sit there until
/// the line dropped; the bump turns that silence into `incompatible_version`,
/// which the bridge already knows how to explain.
#[allow(dead_code)] // The browser bridge compiles this file and does not use it.
pub const AGENT_PROTOCOL_VERSION: u32 = 2;

/// Channel separate from the extension's, with the same care over the address.
#[allow(dead_code)]
pub fn agent_channel_path(storage_root: &Path) -> PathBuf {
    named_channel(storage_root, "agent")
}

#[cfg(windows)]
fn named_channel(storage_root: &Path, kind: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(storage_root.to_string_lossy().to_lowercase().as_bytes());
    let name: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    PathBuf::from(format!(r"\\.\pipe\openptl-{kind}-{name}"))
}

#[cfg(not(windows))]
fn named_channel(storage_root: &Path, kind: &str) -> PathBuf {
    storage_root.join(format!("{kind}.sock"))
}

/// Browser frame: length in 4 bytes, in native order, and JSON in
/// UTF-8. `None` when the other side closes between two messages.
pub fn read_frame(input: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0u8; 4];
    match input.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let mut body = vec![0u8; frame_length(length)?];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

pub fn write_frame(output: &mut impl Write, body: &[u8]) -> io::Result<()> {
    output.write_all(&frame(body)?)?;
    output.flush()
}

pub fn frame_length(prefix: [u8; 4]) -> io::Result<usize> {
    let length = u32::from_ne_bytes(prefix) as usize;
    if length > MAX_MESSAGE {
        return Err(too_big());
    }
    Ok(length)
}

/// Prefix and body in a single block, so it goes out in one write.
pub fn frame(body: &[u8]) -> io::Result<Vec<u8>> {
    if body.len() > MAX_MESSAGE {
        return Err(too_big());
    }
    let mut framed = Vec::with_capacity(4 + body.len());
    framed.extend_from_slice(&(body.len() as u32).to_ne_bytes());
    framed.extend_from_slice(body);
    Ok(framed)
}

fn too_big() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "message too large")
}

/// An answer to a request, in the protocol envelope.
pub fn reply(id: &str, kind: &str, data: Value) -> Value {
    serde_json::json!({ "v": PROTOCOL_VERSION, "id": id, "kind": kind, "data": data })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_survives_the_round_trip() {
        let mut raw = Vec::new();
        write_frame(&mut raw, "João".as_bytes()).expect("write");
        let mut input = raw.as_slice();
        let body = read_frame(&mut input).expect("read").expect("frame");
        assert_eq!(body, "João".as_bytes());
        assert!(read_frame(&mut input).expect("end").is_none());
    }

    #[test]
    fn truncated_and_oversized_frames_are_refused() {
        let mut truncated = 10u32.to_ne_bytes().to_vec();
        truncated.extend_from_slice(b"abc");
        assert!(read_frame(&mut truncated.as_slice()).is_err());
        assert!(read_frame(&mut u32::MAX.to_ne_bytes().as_slice()).is_err());
        assert!(frame(&vec![0; MAX_MESSAGE + 1]).is_err());
    }

    #[test]
    fn each_data_dir_has_its_own_channel() {
        let one = channel_path(Path::new("dados-a"));
        assert_eq!(one, channel_path(Path::new("dados-a")));
        assert_ne!(one, channel_path(Path::new("dados-b")));
    }
}
