BEGIN IMMEDIATE;
CREATE VIRTUAL TABLE media_search USING fts5(
    title, artist, album, genre, composer, year,
    tokenize='unicode61 remove_diacritics 2',
    prefix='2 3'
);
INSERT INTO media_search(rowid,title,artist,album,genre,composer,year)
SELECT m.rowid,m.title,m.artist,m.album,coalesce(f.genre,''),coalesce(f.composer,''),coalesce(CAST(f.year AS TEXT),'')
FROM media m LEFT JOIN media_facets f ON f.media_id=m.id;
CREATE TRIGGER media_search_insert AFTER INSERT ON media BEGIN
    INSERT INTO media_search(rowid,title,artist,album,genre,composer,year)
    VALUES(new.rowid,new.title,new.artist,new.album,'','','');
END;
CREATE TRIGGER media_search_update AFTER UPDATE OF title,artist,album ON media BEGIN
    UPDATE media_search SET title=new.title,artist=new.artist,album=new.album WHERE rowid=new.rowid;
END;
CREATE TRIGGER media_search_delete AFTER DELETE ON media BEGIN
    DELETE FROM media_search WHERE rowid=old.rowid;
END;
CREATE TRIGGER facet_search_insert AFTER INSERT ON media_facets BEGIN
    UPDATE media_search SET genre=new.genre,composer=new.composer,year=coalesce(CAST(new.year AS TEXT),'')
    WHERE rowid=(SELECT rowid FROM media WHERE id=new.media_id);
END;
CREATE TRIGGER facet_search_update AFTER UPDATE ON media_facets BEGIN
    UPDATE media_search SET genre=new.genre,composer=new.composer,year=coalesce(CAST(new.year AS TEXT),'')
    WHERE rowid=(SELECT rowid FROM media WHERE id=new.media_id);
END;
CREATE TRIGGER facet_search_delete AFTER DELETE ON media_facets BEGIN
    UPDATE media_search SET genre='',composer='',year=''
    WHERE rowid=(SELECT rowid FROM media WHERE id=old.media_id);
END;
PRAGMA user_version=7;
COMMIT;
