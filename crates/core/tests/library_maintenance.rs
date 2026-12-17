use auvemir_core::{
    database::Store,
    library::{Facets, audit_local_files, scan_batched_excluding},
    model::{Media, MediaKind},
};
use std::sync::{Arc, atomic::AtomicBool};

#[test]
fn audit_groups_exact_duplicates_and_never_deletes_files() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.flac");
    let b = dir.path().join("b.flac");
    let c = dir.path().join("c.flac");
    let missing = dir.path().join("missing.flac");
    std::fs::write(&a, b"same").unwrap();
    std::fs::write(&b, b"same").unwrap();
    std::fs::write(&c, b"diff").unwrap();
    let files = [&a, &b, &c, &missing]
        .into_iter()
        .enumerate()
        .map(|(i, p)| (i.to_string(), p.to_string_lossy().into_owned()))
        .collect();
    let audit = audit_local_files(files, &AtomicBool::new(false));
    assert_eq!(audit.missing.len(), 1);
    assert_eq!(audit.duplicates.len(), 1);
    assert_eq!(audit.duplicates[0].len(), 2);
    assert!(a.exists() && b.exists() && c.exists());
}

#[test]
fn excluded_directories_are_pruned_before_metadata_reads() {
    let dir = tempfile::tempdir().unwrap();
    let excluded = dir.path().join("excluded");
    std::fs::create_dir(&excluded).unwrap();
    std::fs::write(excluded.join("bad.mp3"), b"invalid").unwrap();
    let mut batches = 0;
    scan_batched_excluding(
        dir.path(),
        MediaKind::LocalMusic,
        &Default::default(),
        Arc::new(AtomicBool::new(false)),
        None,
        &[excluded],
        |_| {
            batches += 1;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(batches, 0);
}

#[test]
fn completion_narrator_lyrics_and_fuzzy_search_persist() {
    let mut db = Store::memory().unwrap();
    let book = Media::new(MediaKind::Audiobook, "local", "/book.m4b", "The Odyssey");
    db.upsert(std::slice::from_ref(&book)).unwrap();
    db.save_facets(&[(
        book.id.clone(),
        Facets {
            narrator: "Morgan Reader".into(),
            genre: "History".into(),
            ..Default::default()
        },
    )])
    .unwrap();
    db.save_lyrics(&book.id, "A distant shore").unwrap();
    db.set_completed(&book.id, true).unwrap();
    assert!(db.is_completed(&book.id).unwrap());
    db.set_completed(&book.id, false).unwrap();
    assert!(!db.is_completed(&book.id).unwrap());
    for query in ["Morgan", "distant", "Odyssea"] {
        assert_eq!(
            db.search_ranked(Some(MediaKind::Audiobook), query, 0)
                .unwrap()
                .len(),
            1,
            "{query}"
        );
    }
    db.remember_search("Odyssey").unwrap();
    db.remember_search("odyssey").unwrap();
    assert_eq!(db.search_history().unwrap().len(), 1);
}
