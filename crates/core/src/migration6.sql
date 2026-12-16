BEGIN IMMEDIATE;
CREATE TABLE media_facets(
    media_id TEXT PRIMARY KEY REFERENCES media(id) ON DELETE CASCADE,
    genre TEXT NOT NULL DEFAULT '',
    composer TEXT NOT NULL DEFAULT '',
    year INTEGER
);
CREATE INDEX media_facets_genre ON media_facets(genre COLLATE NOCASE);
CREATE INDEX media_facets_composer ON media_facets(composer COLLATE NOCASE);
CREATE INDEX media_facets_year ON media_facets(year);
PRAGMA user_version=6;
COMMIT;
