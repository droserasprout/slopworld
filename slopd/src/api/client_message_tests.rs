use super::*;
use wire::client_message::Payload;

#[test]
fn uploaded_image_preserves_binary_data_and_run_without_text() {
    let bytes = vec![137, 80, 78, 71, 0, 255];
    let ClientMsg::Paste(req) = command(Payload::Paste(wire::PasteReq {
        name: Some("codex".into()),
        run_id: Some(7),
        image_data: Some(bytes.clone()),
        ..Default::default()
    }))
    .unwrap() else {
        panic!("expected paste")
    };
    assert_eq!(req.image_data, Some(bytes));
    assert_eq!(req.run_id, Some(7));
    assert!(req.text.is_empty());
}

fn command(payload: Payload) -> anyhow::Result<ClientMsg> {
    decode(
        &wire::ClientMessage {
            payload: Some(payload),
        }
        .encode_to_vec(),
    )
}

#[test]
fn redraw_preserves_optional_dimensions_and_rejects_overflow() {
    for (cols, rows) in [(None, None), (Some(142), Some(38))] {
        assert!(matches!(
            command(Payload::Redraw(wire::RedrawReq { cols, rows })).unwrap(),
            ClientMsg::Redraw { cols: c, rows: r }
                if c.map(u32::from) == cols && r.map(u32::from) == rows
        ));
    }
    for (cols, rows) in [(Some(65536), None), (None, Some(65536))] {
        assert!(command(Payload::Redraw(wire::RedrawReq { cols, rows })).is_err());
    }
}

#[test]
fn terminal_colors_are_24_bit() {
    let colors = |foreground| {
        command(Payload::TerminalColors(wire::TerminalColorsReq {
            foreground,
            background: 0xfdf6e3,
        }))
    };
    assert!(matches!(
        colors(0x586e75).unwrap(),
        ClientMsg::TerminalColors(colors)
            if colors.foreground == [0x58, 0x6e, 0x75] && colors.background == [0xfd, 0xf6, 0xe3]
    ));
    assert!(colors(0x0100_0000).is_err());
}

#[test]
fn subscriptions_require_names() {
    let name = wire::NameReq {
        row_delta: None,
        name: Some("agent".into()),
    };
    assert!(matches!(command(Payload::Sub(name.clone())).unwrap(),
        ClientMsg::Sub { name, .. } if name == "agent"));
    assert!(matches!(command(Payload::Unsub(name)).unwrap(),
        ClientMsg::Unsub { name } if name == "agent"));
    assert!(command(Payload::Sub(Default::default())).is_err());
    assert!(command(Payload::Unsub(Default::default())).is_err());
}

#[test]
fn missing_unknown_and_malformed_commands_are_rejected() {
    assert!(
        decode(&[])
            .err()
            .unwrap()
            .to_string()
            .contains("missing command")
    );
    // Unknown length-delimited field 100 is skipped by Prost, leaving no command.
    assert!(
        decode(&[0xa2, 0x06, 0])
            .err()
            .unwrap()
            .to_string()
            .contains("missing command")
    );
    assert!(decode(&[0x80]).is_err());
}

#[test]
fn audio_payload_reaches_music_dispatch() {
    assert!(matches!(
        command(Payload::Audio(wire::AudioRequest::default())).unwrap(),
        ClientMsg::Audio(_)
    ));
}
