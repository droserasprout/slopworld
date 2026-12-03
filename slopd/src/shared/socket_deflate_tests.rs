use super::*;

#[test]
fn selection_prefers_deflate_and_keeps_plain_fallback() {
    assert_eq!(
        select_protocol("slopworld.protobuf.v2.deflate, slopworld.protobuf.v2"),
        Some(DEFLATE_PROTOCOL)
    );
    assert_eq!(
        select_protocol("slopworld.protobuf.v2 ,slopworld.protobuf.v2.deflate"),
        Some(DEFLATE_PROTOCOL)
    );
    assert_eq!(select_protocol("slopworld.protobuf.v2"), Some(PROTOCOL));
    assert_eq!(select_protocol("slopworld.protobuf.v1, chat"), None);
    assert_eq!(select_protocol(""), None);
}

#[test]
fn messages_round_trip_through_one_stream() {
    let mut deflater = MessageDeflater::new();
    let mut inflater = MessageInflater::new(1024 * 1024);
    let messages: Vec<Vec<u8>> = vec![
        b"first screen row\n".repeat(40),
        Vec::new(),
        (0..=255u8).cycle().take(70_000).collect(),
        b"first screen row\n".repeat(40),
    ];
    for message in &messages {
        let segment = deflater.compress(message).expect("compress");
        assert!(!segment.ends_with(&SYNC_TAIL));
        assert_eq!(&inflater.inflate(&segment).expect("inflate"), message);
    }
}

#[test]
fn repeated_screen_costs_a_small_fraction_of_its_first_send() {
    let screen: Vec<u8> = (0..40)
        .flat_map(|row| {
            format!("\x1b[38;2;80;{row};200mrow {row} of a terminal screen\x1b[0m\n").into_bytes()
        })
        .collect();
    let mut deflater = MessageDeflater::new();
    let first = deflater.compress(&screen).expect("first").len();
    let mut next = screen.clone();
    next.extend_from_slice(b"spinner");
    let repeat = deflater.compress(&next).expect("repeat").len();
    assert!(first < screen.len());
    assert!(
        repeat * 20 < screen.len(),
        "repeat {repeat} of {}",
        screen.len()
    );
}

#[test]
fn oversized_output_is_rejected() {
    let mut deflater = MessageDeflater::new();
    let mut inflater = MessageInflater::new(1024);
    let segment = deflater.compress(&[b'x'; 4096]).expect("compress");
    let error = inflater.inflate(&segment).expect_err("bounded");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn a_dropped_segment_breaks_the_stream() {
    let mut deflater = MessageDeflater::new();
    let mut inflater = MessageInflater::new(1024 * 1024);
    let text = b"the same terminal row appears in every frame ".repeat(8);
    let first = deflater.compress(&text).expect("first");
    let second = deflater.compress(&text).expect("second");
    drop(first);
    // The second segment back-references the missing first one.
    assert_ne!(
        inflater.inflate(&second).ok().as_deref(),
        Some(text.as_slice())
    );
}
