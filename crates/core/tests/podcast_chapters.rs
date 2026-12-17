use auvemir_core::providers::{parse_podcast_chapters, podcast_chapter_url};

#[test]
fn chapters_are_matched_to_the_correct_enclosure() {
    let feed = br#"<rss xmlns:podcast="https://podcastindex.org/namespace/1.0"><channel>
        <item><enclosure url="https://example.com/a.mp3"/><podcast:chapters url="https://example.com/a.json"/></item>
        <item><enclosure url="https://example.com/b.mp3"/><podcast:chapters url="https://example.com/b.json"/></item>
        </channel></rss>"#;
    assert_eq!(
        podcast_chapter_url(
            feed,
            "https://example.com/feed",
            "https://example.com/b.mp3"
        )
        .unwrap()
        .as_deref(),
        Some("https://example.com/b.json")
    );
}
#[test]
fn invalid_and_duplicate_chapters_are_filtered() {
    let chapters = parse_podcast_chapters(br#"{"chapters":[{"startTime":10,"title":"B"},{"startTime":0,"title":"A"},{"startTime":10},{"startTime":-1}]}"#).unwrap();
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0].position_ms, 0);
    assert_eq!(chapters[1].position_ms, 10000);
}
