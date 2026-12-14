use super::*;

#[derive(Debug, serde::Deserialize)]
#[expect(dead_code, reason = "only decoding matters")]
struct Descriptor {
    url: String,
    token: String,
    port: Option<u16>,
}

fn error(text: &str) -> String {
    from_str::<Descriptor>(text).unwrap_err().to_string()
}

#[test]
fn a_syntax_error_on_the_token_line_names_the_position_but_not_the_line() {
    for text in [
        "url = 'http://x'\ntoken = \"SECRETSECRET\n",
        "url = 'http://x'\ntoken = SECRETSECRET\n",
        "url = 'http://x'\ntoken = 'SECRETSECRET' x\n",
        "url = 'http://x'\ntoken = 'SECRETSECRET'\ntoken = 'SECRETSECRET'\n",
    ] {
        let message = error(text);
        assert!(
            message.contains("at line 2, column") || message.contains("at line 3, column"),
            "{message}"
        );
        assert!(!message.contains("SECRET"), "{message}");
        assert!(
            !message.contains('|'),
            "the source snippet is not rendered: {message}"
        );
    }
}

#[test]
fn a_data_error_does_not_quote_the_rejected_value() {
    for text in [
        "url = 'http://x'\ntoken = 4242424242\n",
        "url = 'http://x'\ntoken = 'ok'\nport = 'SECRETSECRET'\n",
        "url = 'http://x'\ntoken = 'ok'\nport = 4242424242\n",
        "url = 'http://x'\ntoken = ['SECRETSECRET']\n",
    ] {
        let message = error(text);
        assert!(message.contains("at line"), "{message}");
        assert!(!message.contains("SECRET"), "{message}");
        assert!(!message.contains("4242424242"), "{message}");
    }
}

#[test]
fn a_missing_field_keeps_a_readable_reason() {
    let message = error("url = 'http://x'\n");
    assert!(message.starts_with("missing field `…`"), "{message}");
}

#[test]
fn a_document_parse_error_is_secret_free_too() {
    let text = "[daemon]\ntoken = \"SECRETSECRET\n";
    let parsed = text.parse::<toml_edit::DocumentMut>().unwrap_err();
    let message = Error::new(parsed.message(), parsed.span(), text).to_string();
    assert!(message.contains("at line 2, column"), "{message}");
    assert!(!message.contains("SECRET"), "{message}");
}

#[test]
fn quoted_segments_are_blanked_including_escapes_and_unterminated_quotes() {
    assert_eq!(
        blank_quoted(r#"invalid type: string "a\"b", expected `u16`"#),
        r#"invalid type: string "…", expected `…`"#
    );
    assert_eq!(blank_quoted("unterminated `SECRET"), "unterminated `…");
    assert_eq!(blank_quoted("no quotes"), "no quotes");
}

#[test]
fn positions_are_one_based_and_count_characters() {
    assert_eq!(position("ab\ncä", 4), (2, 2));
    assert_eq!(position("ab\ncä", 6), (2, 3));
    assert_eq!(position("x", 0), (1, 1));
}
