use super::*;

/// One page with the given flags, granule and packet data in a single segment run.
pub(crate) fn page(serial: u32, flags: u8, granule: i64, body: &[u8]) -> Vec<u8> {
    let mut table = vec![255u8; body.len() / 255];
    table.push(u8::try_from(body.len() % 255).unwrap());
    let mut bytes = b"OggS".to_vec();
    bytes.push(0);
    bytes.push(flags);
    bytes.extend_from_slice(&granule.to_le_bytes());
    bytes.extend_from_slice(&serial.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.push(u8::try_from(table.len()).unwrap());
    bytes.extend_from_slice(&table);
    bytes.extend_from_slice(body);
    bytes
}

pub(crate) fn ident(rate: u32) -> Vec<u8> {
    let mut body = b"\x01vorbis".to_vec();
    body.extend_from_slice(&0u32.to_le_bytes());
    body.push(2);
    body.extend_from_slice(&rate.to_le_bytes());
    body.extend_from_slice(&[0; 14]);
    body
}

#[test]
fn reads_pages_with_their_serial_flags_and_granule() {
    let mut input = Vec::new();
    input.extend(page(7, 0x02, 0, &ident(44_100)));
    input.extend(page(7, 0, 44_100, &[1; 600]));
    input.extend(page(7, 0x04, -1, &[2; 3]));
    let mut reader = input.as_slice();

    let first = read_page(&mut reader).unwrap().unwrap();
    assert!(first.bos && !first.eos);
    assert_eq!(first.serial, 7);
    assert_eq!(vorbis_rate(first.body()), Some(44_100));
    let second = read_page(&mut reader).unwrap().unwrap();
    assert_eq!(second.granule, Some(44_100));
    assert_eq!(second.body(), &[1; 600][..]);
    let third = read_page(&mut reader).unwrap().unwrap();
    assert!(third.eos);
    assert_eq!(third.granule, None);
    assert!(read_page(&mut reader).unwrap().is_none());
}

#[test]
fn skips_garbage_before_a_page_and_keeps_the_page_bytes_intact() {
    let original = page(3, 0x02, 0, b"abc");
    let mut input = b"xxOgOggS?".to_vec();
    input.extend(&original);
    let read = read_page(&mut input.as_slice()).unwrap().unwrap();
    assert_eq!(read.bytes, original);
}

#[test]
fn a_page_cut_short_is_an_error() {
    let mut input = page(1, 0, 10, &[0; 100]);
    input.truncate(60);
    read_page(&mut input.as_slice()).unwrap_err();
}

#[test]
fn only_vorbis_identification_packets_have_a_rate() {
    assert_eq!(vorbis_rate(b"\x03vorbis...."), None);
    assert_eq!(vorbis_rate(&ident(48_000)), Some(48_000));
}
