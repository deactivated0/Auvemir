use auvemir_core::{
    database::Store,
    library::Facets,
    model::{Media, MediaKind, MediaSort},
};

#[test]
fn metadata_groups_and_literal_search_are_scoped_and_persistent() {
    let mut db = Store::memory().unwrap();
    let music = Media::new(MediaKind::LocalMusic, "local", "/a.flac", "Track");
    let book = Media::new(MediaKind::Audiobook, "local", "/b.m4b", "Book");
    db.upsert(&[music.clone(), book.clone()]).unwrap();
    let facets = Facets {
        genre: "Jazz".into(),
        composer: "A%_B".into(),
        narrator: String::new(),
        year: Some(1997),
    };
    db.save_facets(&[
        (music.id.clone(), facets.clone()),
        (book.id.clone(), facets),
    ])
    .unwrap();
    assert_eq!(
        db.facet_groups(MediaKind::LocalMusic, "year").unwrap(),
        vec![("1997".into(), 1)]
    );
    assert_eq!(
        db.facet_items(MediaKind::Audiobook, "genre", "jazz", 0)
            .unwrap(),
        vec![book]
    );
    assert_eq!(
        db.media_sorted(
            Some(MediaKind::LocalMusic),
            "%_",
            0,
            false,
            MediaSort::Title
        )
        .unwrap(),
        vec![music.clone()]
    );
    assert_eq!(
        db.facet_groups(MediaKind::LocalMusic, "decade").unwrap(),
        vec![("1990".into(), 1)]
    );
    assert_eq!(
        db.search_ranked(Some(MediaKind::LocalMusic), "jaz", 0)
            .unwrap(),
        vec![music]
    );
    assert!(
        db.facet_groups(MediaKind::LocalMusic, "year; DROP TABLE media")
            .is_err()
    );
}
