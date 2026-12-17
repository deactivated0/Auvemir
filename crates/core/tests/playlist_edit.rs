use auvemir_core::{
    database::{PlaylistEdit, Store},
    model::{Media, MediaKind},
};

#[test]
fn edit_playlist_preserves_duplicates_and_rolls_back_invalid_edits() {
    let mut db = Store::memory().unwrap();
    let a = Media::new(MediaKind::LocalMusic, "local", "a", "A");
    let b = Media::new(MediaKind::LocalMusic, "local", "b", "B");
    db.upsert(&[a.clone(), b.clone()]).unwrap();
    let id = db
        .playlist("Test", &[a.id.clone(), b.id.clone(), a.id.clone()])
        .unwrap();
    db.edit_playlist(id, PlaylistEdit::Move { from: 1, to: 0 })
        .unwrap();
    db.edit_playlist(id, PlaylistEdit::Remove(1)).unwrap();
    db.edit_playlist(id, PlaylistEdit::Append(b.id.clone()))
        .unwrap();
    assert!(db.edit_playlist(id, PlaylistEdit::Remove(9)).is_err());
    assert!(
        db.edit_playlist(id, PlaylistEdit::Append("missing".into()))
            .is_err()
    );
    let ids: Vec<_> = db
        .playlist_items(id)
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, [b.id.clone(), a.id, b.id]);
}

#[test]
fn trashed_recordings_preserve_favorites_and_hidden_playlist_entries() {
    let mut db = Store::memory().unwrap();
    let a = Media::new(MediaKind::LocalMusic, "local", "a", "A");
    let b = Media::new(MediaKind::LocalMusic, "local", "b", "B");
    let recording = Media::new(MediaKind::Recording, "local", "/voice.wav", "Voice");
    db.upsert(&[a.clone(), b.clone(), recording.clone()])
        .unwrap();
    db.favorite(&recording.id).unwrap();
    let list = db
        .playlist("Test", &[a.id.clone(), recording.id.clone(), b.id.clone()])
        .unwrap();
    db.trash_recording(&recording.id).unwrap();
    assert!(db.get(&recording.id).unwrap().is_none());
    assert_eq!(db.count().unwrap(), 2);
    assert_eq!(db.playlist_items(list).unwrap().len(), 2);
    db.edit_playlist(list, PlaylistEdit::Move { from: 1, to: 0 })
        .unwrap();
    assert!(db.restore_recording("/voice.wav").unwrap());
    assert!(db.get(&recording.id).unwrap().unwrap().favorite);
    let ids: Vec<_> = db
        .playlist_items(list)
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert!(ids.contains(&recording.id));
    assert_eq!(ids.iter().filter(|id| **id == a.id).count(), 1);
}
