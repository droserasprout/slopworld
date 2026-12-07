use super::*;

use crate::test_support::fixture;
#[tokio::test]
async fn text_reads_whole_files_and_the_whole_lines_heading_an_oversized_one() {
    let dir = fixture("preview");
    let path = dir.join("README.md");
    std::fs::write(&path, "# hello\n\nworld\n").unwrap();
    let small = read_text(&path, None).await.unwrap();
    assert_eq!(small.text, "# hello\n\nworld\n");
    assert!(!small.truncated);

    // The limit falls inside a four-byte emoji on the last line: the head ends at the
    // line before, never on half a character.
    let limit = usize::try_from(READ_LIMIT).unwrap();
    let line = "x".repeat(99) + "\n";
    let mut content = line.repeat(limit / line.len());
    while content.len() < limit - 2 {
        content.push('y');
    }
    content.push_str("\u{1F600}\n");
    let large = dir.join("large.md");
    std::fs::write(&large, &content).unwrap();
    let head = read_text(&large, None).await.unwrap();
    assert!(head.truncated);
    assert_eq!(head.text, line.repeat(limit / line.len()));
}

#[tokio::test]
async fn image_reads_bytes_and_rejects_oversized_files() {
    let dir = fixture("image");
    let path = dir.join("work.png");
    let bytes = vec![137u8, 80, 78, 71];
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(read_image(&path, None).await.unwrap(), bytes);

    let large = dir.join("large.png");
    std::fs::write(&large, vec![0u8; usize::try_from(IMAGE_LIMIT).unwrap() + 1]).unwrap();
    let error = read_image(&large, None).await.unwrap_err().to_string();
    assert!(error.contains("image") && error.contains("limit"));
}

#[tokio::test]
async fn text_rejects_invalid_utf8_while_image_preserves_the_same_bytes() {
    let dir = fixture("preview-encoding");
    let path = dir.join("binary");
    std::fs::write(&path, [0xff, 0, 0xfe]).unwrap();
    read_text(&path, None).await.unwrap_err();
    assert_eq!(read_image(&path, None).await.unwrap(), [0xff, 0, 0xfe]);
}
