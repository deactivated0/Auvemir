BEGIN IMMEDIATE;
ALTER TABLE media_facets ADD COLUMN narrator TEXT NOT NULL DEFAULT '';
CREATE INDEX media_facets_narrator ON media_facets(narrator COLLATE NOCASE);
CREATE TABLE completed_media(media_id TEXT PRIMARY KEY REFERENCES media(id) ON DELETE CASCADE, completed_at INTEGER NOT NULL);
PRAGMA user_version=8;
COMMIT;
