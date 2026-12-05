//! Ogg page framing for librespot's passthrough output: whole pages with their stream
//! serial, flags and granule position, read from a byte stream without decoding audio.
//! `spotify` owns what the pages mean (tracks, pacing, listeners).

use std::io::{self, Read};

/// The capture pattern and the only stream structure version.
const CAPTURE: &[u8; 5] = b"OggS\0";
const HEADER: usize = 27;
/// A page holds at most 255 segments of 255 bytes.
const MAX_BODY: usize = 255 * 255;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Page {
    /// The page exactly as read, header included, for relaying unchanged.
    pub bytes: Vec<u8>,
    pub serial: u32,
    /// The page begins a logical stream (librespot: a track, or a track after a seek).
    pub bos: bool,
    pub eos: bool,
    /// Samples decoded once this page ends; `None` while no packet finishes on it.
    pub granule: Option<u64>,
}

impl Page {
    /// The page's packet data, after the segment table.
    pub fn body(&self) -> &[u8] {
        let segments = usize::from(self.bytes.get(HEADER - 1).copied().unwrap_or(0));
        self.bytes.get(HEADER + segments..).unwrap_or_default()
    }
}

/// Read the next page, skipping any bytes before a capture pattern. `Ok(None)` at end
/// of input between pages.
pub(crate) fn read_page(input: &mut impl Read) -> io::Result<Option<Page>> {
    let mut header = [0u8; HEADER];
    if !sync(input, &mut header)? {
        return Ok(None);
    }
    let segments = usize::from(header[HEADER - 1]);
    let mut table = vec![0u8; segments];
    input.read_exact(&mut table)?;
    let body_len: usize = table.iter().map(|&size| usize::from(size)).sum();
    debug_assert!(body_len <= MAX_BODY);
    let mut bytes = Vec::with_capacity(HEADER + segments + body_len);
    bytes.extend_from_slice(&header);
    bytes.extend_from_slice(&table);
    bytes.resize(HEADER + segments + body_len, 0);
    input.read_exact(bytes.get_mut(HEADER + segments..).unwrap_or_default())?;

    let flags = header[5];
    let granule = i64::from_le_bytes(header[6..14].try_into().unwrap_or_default());
    let serial = u32::from_le_bytes(header[14..18].try_into().unwrap_or_default());
    Ok(Some(Page {
        bytes,
        serial,
        bos: flags & 0x02 != 0,
        eos: flags & 0x04 != 0,
        granule: u64::try_from(granule).ok(),
    }))
}

/// Fill `header` with the next 27 header bytes that start with `OggS`.
fn sync(input: &mut impl Read, header: &mut [u8; HEADER]) -> io::Result<bool> {
    let mut filled = 0;
    loop {
        let count = input.read(header.get_mut(filled..).unwrap_or_default())?;
        if count == 0 {
            if filled == 0 {
                return Ok(false);
            }
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        filled += count;
        // Drop bytes up to the first possible capture pattern.
        let start = (0..filled)
            .find(|&at| {
                let rest = header.get(at..filled).unwrap_or_default();
                CAPTURE.starts_with(rest) || rest.starts_with(CAPTURE)
            })
            .unwrap_or(filled);
        if start > 0 {
            header.copy_within(start..filled, 0);
            filled -= start;
        }
        if filled == HEADER {
            return Ok(true);
        }
    }
}

/// The sample rate of a Vorbis identification packet (`\x01vorbis`), if `body` is one.
pub(crate) fn vorbis_rate(body: &[u8]) -> Option<u32> {
    if body.get(..7)? != b"\x01vorbis" {
        return None;
    }
    let rate = u32::from_le_bytes(body.get(12..16)?.try_into().ok()?);
    (rate > 0).then_some(rate)
}

#[cfg(test)]
#[path = "ogg_tests.rs"]
pub(crate) mod tests;
