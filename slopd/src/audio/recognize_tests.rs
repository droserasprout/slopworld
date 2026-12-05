use super::*;

#[test]
fn parse_reads_the_track_after_progress_lines() {
    let output = "Fingerprinting...\n{\"matches\":[{}],\"track\":{\"subtitle\":\" Boards of Canada \",\"title\":\"Roygbiv\"}}\n";
    assert_eq!(
        parse(output),
        Some(Recognized {
            artist: "Boards of Canada".into(),
            title: "Roygbiv".into()
        })
    );
}

#[test]
fn parse_treats_a_reply_without_a_track_as_no_match() {
    assert_eq!(parse("{\"matches\":[]}"), None);
    assert_eq!(parse("not json"), None);
    assert_eq!(
        parse("{\"track\":{\"subtitle\":\"\",\"title\":\"x\"}}"),
        None
    );
}

#[test]
fn short_error_keeps_the_first_line_and_falls_back_when_empty() {
    assert_eq!(short_error("\n  boom  \nmore", "fallback"), "boom");
    assert_eq!(short_error("   ", "fallback"), "fallback");
    assert_eq!(short_error(&"x".repeat(300), "f").len(), 240);
}

#[test]
fn clips_are_named_for_their_container() {
    assert_eq!(extension("audio/ogg"), ".ogg");
    assert_eq!(extension("application/ogg; charset=x"), ".ogg");
    assert_eq!(extension("audio/aacp"), ".aac");
    assert_eq!(extension("audio/mpeg"), ".mp3");
}
