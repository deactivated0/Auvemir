BEGIN IMMEDIATE;
DROP TRIGGER media_search_insert;
DROP TRIGGER media_search_update;
DROP TRIGGER media_search_delete;
DROP TRIGGER facet_search_insert;
DROP TRIGGER facet_search_update;
DROP TRIGGER facet_search_delete;
DROP TABLE media_search;
CREATE VIRTUAL TABLE media_search USING fts5(
    title, artist, album, genre, composer, year, narrator, lyrics,
    tokenize='unicode61 remove_diacritics 2', prefix='2 3'
);
INSERT INTO media_search(rowid,title,artist,album,genre,composer,year,narrator,lyrics)
SELECT m.rowid,m.title,m.artist,m.album,coalesce(f.genre,''),coalesce(f.composer,''),
    coalesce(CAST(f.year AS TEXT),''),coalesce(f.narrator,''),coalesce(l.text,'')
FROM media m LEFT JOIN media_facets f ON f.media_id=m.id LEFT JOIN lyrics l ON l.media_id=m.id;
CREATE TRIGGER media_search_insert AFTER INSERT ON media BEGIN
    INSERT INTO media_search(rowid,title,artist,album,genre,composer,year,narrator,lyrics)
    VALUES(new.rowid,new.title,new.artist,new.album,'','','','','');
END;
CREATE TRIGGER media_search_update AFTER UPDATE OF title,artist,album ON media BEGIN
    UPDATE media_search SET title=new.title,artist=new.artist,album=new.album WHERE rowid=new.rowid;
END;
CREATE TRIGGER media_search_delete AFTER DELETE ON media BEGIN
    DELETE FROM media_search WHERE rowid=old.rowid;
END;
CREATE TRIGGER facet_search_insert AFTER INSERT ON media_facets BEGIN
    UPDATE media_search SET genre=new.genre,composer=new.composer,year=coalesce(CAST(new.year AS TEXT),''),narrator=new.narrator
    WHERE rowid=(SELECT rowid FROM media WHERE id=new.media_id);
END;
CREATE TRIGGER facet_search_update AFTER UPDATE ON media_facets BEGIN
    UPDATE media_search SET genre=new.genre,composer=new.composer,year=coalesce(CAST(new.year AS TEXT),''),narrator=new.narrator
    WHERE rowid=(SELECT rowid FROM media WHERE id=new.media_id);
END;
CREATE TRIGGER facet_search_delete AFTER DELETE ON media_facets BEGIN
    UPDATE media_search SET genre='',composer='',year='',narrator='' WHERE rowid=(SELECT rowid FROM media WHERE id=old.media_id);
END;
CREATE TRIGGER lyrics_search_insert AFTER INSERT ON lyrics BEGIN
    UPDATE media_search SET lyrics=new.text WHERE rowid=(SELECT rowid FROM media WHERE id=new.media_id);
END;
CREATE TRIGGER lyrics_search_update AFTER UPDATE ON lyrics BEGIN
    UPDATE media_search SET lyrics=new.text WHERE rowid=(SELECT rowid FROM media WHERE id=new.media_id);
END;
CREATE TRIGGER lyrics_search_delete AFTER DELETE ON lyrics BEGIN
    UPDATE media_search SET lyrics='' WHERE rowid=(SELECT rowid FROM media WHERE id=old.media_id);
END;
CREATE VIRTUAL TABLE media_search_vocab USING fts5vocab(media_search, 'row');
PRAGMA user_version=10;
COMMIT;
