//! Daemon-to-client compression for `slopworld.protobuf.v2.deflate`, shared by slopd
//! and the web client shell.
//!
//! Each daemon message is one sync-flushed segment of a per-socket raw-deflate stream,
//! with the trailing `00 00 FF FF` stripped as in RFC 7692. Segments reference earlier
//! ones, so an unchanged terminal row costs a few bytes. Client messages stay plain.
//! After a codec error or a lost segment the stream states diverge; close the socket.

use std::io::Write;

use flate2::Compression;
use flate2::write::{DeflateDecoder, DeflateEncoder};

pub(crate) const PROTOCOL: &str = "slopworld.protobuf.v2";
pub(crate) const DEFLATE_PROTOCOL: &str = "slopworld.protobuf.v2.deflate";

const SYNC_TAIL: [u8; 4] = [0, 0, 0xff, 0xff];

/// Select the compressed protocol when offered; otherwise keep plain v2.
pub(crate) fn select_protocol(offered: &str) -> Option<&'static str> {
    let mut plain = false;
    for protocol in offered.split(',').map(str::trim) {
        if protocol == DEFLATE_PROTOCOL {
            return Some(DEFLATE_PROTOCOL);
        }
        plain |= protocol == PROTOCOL;
    }
    plain.then_some(PROTOCOL)
}

/// Sender half of one socket's stream. Callers compress in send order under the writer lock.
pub(crate) struct MessageDeflater {
    encoder: DeflateEncoder<Vec<u8>>,
}

impl MessageDeflater {
    pub(crate) fn new() -> Self {
        Self {
            encoder: DeflateEncoder::new(Vec::new(), Compression::default()),
        }
    }

    pub(crate) fn compress(&mut self, message: &[u8]) -> std::io::Result<Vec<u8>> {
        self.encoder.write_all(message)?;
        // flate2 performs a sync flush, which ends on a byte boundary with an empty stored block.
        self.encoder.flush()?;
        let mut segment = std::mem::take(self.encoder.get_mut());
        if !segment.ends_with(&SYNC_TAIL) {
            return Err(std::io::Error::other(
                "deflate flush did not end at a sync point",
            ));
        }
        segment.truncate(segment.len() - SYNC_TAIL.len());
        Ok(segment)
    }
}

/// Receiver half. The output bound applies to each restored message.
pub(crate) struct MessageInflater {
    decoder: DeflateDecoder<BoundedBuffer>,
}

impl MessageInflater {
    pub(crate) fn new(max_message: usize) -> Self {
        Self {
            decoder: DeflateDecoder::new(BoundedBuffer {
                bytes: Vec::new(),
                limit: max_message,
            }),
        }
    }

    pub(crate) fn inflate(&mut self, segment: &[u8]) -> std::io::Result<Vec<u8>> {
        self.decoder.write_all(segment)?;
        self.decoder.write_all(&SYNC_TAIL)?;
        self.decoder.flush()?;
        Ok(std::mem::take(&mut self.decoder.get_mut().bytes))
    }
}

/// Rejects output beyond one message limit, so a small segment cannot expand without bound.
struct BoundedBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for BoundedBuffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.bytes.len().saturating_add(buf.len()) > self.limit {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "inflated message exceeds the limit",
            ));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "socket_deflate_tests.rs"]
mod tests;
