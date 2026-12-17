use crate::model::{Bookmark, Media, MediaKind, MediaSort, Station};
use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use std::{collections::HashSet, path::Path, time::Duration};

#[derive(Debug, Clone, Default)]
pub struct SearchFilters {
    pub min_duration_ms: Option<u64>,
    pub max_duration_ms: Option<u64>,
    pub year: Option<u32>,
    pub genre: Option<String>,
    pub downloaded: bool,
}
impl SearchFilters {
    fn active(&self) -> bool {
        self.min_duration_ms.is_some()
            || self.max_duration_ms.is_some()
            || self.year.is_some()
            || self.genre.is_some()
            || self.downloaded
    }
}
const SEARCH_FILTER: &str = " AND m.kind<>'trashed_recording' AND (?4 IS NULL OR m.duration_ms>=?4)
 AND (?5 IS NULL OR m.duration_ms<=?5)
 AND (?6 IS NULL OR EXISTS(SELECT 1 FROM media_facets f WHERE f.media_id=m.id AND f.year=?6))
 AND (?7 IS NULL OR EXISTS(SELECT 1 FROM media_facets f WHERE f.media_id=m.id AND f.genre=?7 COLLATE NOCASE))
 AND (?8=0 OR EXISTS(SELECT 1 FROM downloads d WHERE d.media_id=m.id)) ";

pub struct Store {
    pub(crate) conn: Connection,
}
const MIGRATION: &str = include_str!("schema.sql");

pub enum PlaylistEdit {
    Move { from: usize, to: usize },
    Remove(usize),
    Append(String),
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;",
        )?;
        let version: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > 10 {
            bail!("Database was created by a newer Auvemir version");
        }
        if version == 0 {
            conn.execute_batch(MIGRATION)?;
        }
        if version < 2 {
            conn.execute_batch(include_str!("migration2.sql"))?;
        }
        if version < 3 {
            conn.execute_batch(include_str!("migration3.sql"))?;
        }
        if version < 4 {
            conn.execute_batch(include_str!("migration4.sql"))?;
        }
        if version < 5 {
            conn.execute_batch(include_str!("migration5.sql"))?;
        }
        if version < 6 {
            conn.execute_batch(include_str!("migration6.sql"))?;
        }
        if version < 7 {
            conn.execute_batch(include_str!("migration7.sql"))?;
        }
        if version < 8 {
            conn.execute_batch(include_str!("migration8.sql"))?;
        }
        if version < 9 {
            conn.execute_batch(include_str!("migration9.sql"))?;
        }
        if version < 10 {
            conn.execute_batch(include_str!("migration10.sql"))?;
        }
        // Keep Lamport revision allocation logarithmic as the sync log grows.
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS sync_records_counter ON sync_records(counter)",
        )?;
        Ok(Self { conn })
    }
    pub fn memory() -> Result<Self> {
        Self::open(":memory:")
    }
    pub fn upsert(&mut self, items: &[Media]) -> Result<()> {
        let tx = self.conn.transaction()?;
        Self::write_media(&tx, items)?;
        tx.commit()?;
        Ok(())
    }
    fn write_media(conn: &Connection, items: &[Media]) -> Result<()> {
        let mut q = conn.prepare_cached("INSERT INTO media(id,kind,title,artist,album,location,duration_ms,artwork,favorite,provider,group_id,track_number) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12) ON CONFLICT(id) DO UPDATE SET title=excluded.title,artist=excluded.artist,album=excluded.album,location=excluded.location,duration_ms=excluded.duration_ms,artwork=excluded.artwork,group_id=excluded.group_id,track_number=excluded.track_number")?;
        for m in items {
            q.execute(params![
                m.id,
                m.kind.as_str(),
                m.title,
                m.artist,
                m.album,
                m.location,
                sql_int(m.duration_ms)?,
                m.artwork,
                m.favorite,
                m.provider,
                m.group_id,
                m.track_number
            ])?;
        }
        Ok(())
    }
    /// Metadata and scan fingerprints must commit together so failed batches are retried.
    pub fn save_scan(&mut self, scan: &crate::library::Scanned) -> Result<()> {
        let tx = self.conn.transaction()?;
        Self::write_media(&tx, &scan.items)?;
        Self::write_facets(&tx, &scan.facets)?;
        {
            let mut q = tx.prepare_cached("INSERT INTO files(path,size,modified) VALUES(?1,?2,?3) ON CONFLICT(path) DO UPDATE SET size=excluded.size,modified=excluded.modified")?;
            for (path, size, modified) in &scan.fingerprints {
                q.execute(params![path, sql_int(*size)?, sql_int(*modified)?])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
    fn write_facets(conn: &Connection, facets: &[(String, crate::library::Facets)]) -> Result<()> {
        let mut q = conn.prepare_cached("INSERT INTO media_facets(media_id,genre,composer,year,narrator) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(media_id) DO UPDATE SET genre=excluded.genre,composer=excluded.composer,year=excluded.year,narrator=excluded.narrator")?;
        for (id, f) in facets {
            q.execute(params![
                id,
                f.genre.trim(),
                f.composer.trim(),
                f.year,
                f.narrator.trim()
            ])?;
        }
        Ok(())
    }
    pub fn save_facets(&mut self, facets: &[(String, crate::library::Facets)]) -> Result<()> {
        let tx = self.conn.transaction()?;
        Self::write_facets(&tx, facets)?;
        tx.commit()?;
        Ok(())
    }
    pub fn save_missing_facets(
        &mut self,
        facets: &[(String, crate::library::Facets)],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        let mut q = tx.prepare_cached("INSERT OR IGNORE INTO media_facets(media_id,genre,composer,year,narrator) SELECT ?1,?2,?3,?4,?5 WHERE EXISTS(SELECT 1 FROM media WHERE id=?1)")?;
        for (id, f) in facets {
            q.execute(params![
                id,
                f.genre.trim(),
                f.composer.trim(),
                f.year,
                f.narrator.trim()
            ])?;
        }
        drop(q);
        tx.commit()?;
        Ok(())
    }
    /// Keyset pagination keeps reindexing bounded for large libraries.
    pub fn unindexed_local(&self, after: &str) -> Result<Vec<(String, String)>> {
        let mut q = self.conn.prepare_cached("SELECT m.id,m.location FROM media m LEFT JOIN media_facets f ON f.media_id=m.id WHERE m.provider='local' AND m.id>?1 AND f.media_id IS NULL ORDER BY m.id LIMIT 100")?;
        Ok(q.query_map([after], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn facet_groups(&self, kind: MediaKind, field: &str) -> Result<Vec<(String, u64)>> {
        let field = facet_expression(field)?;
        let mut q = self.conn.prepare(&format!("SELECT CAST({field} AS TEXT),COUNT(*) FROM media_facets f JOIN media m ON m.id=f.media_id WHERE m.kind=?1 AND {field} IS NOT NULL AND CAST({field} AS TEXT)<>'' GROUP BY {field} COLLATE NOCASE ORDER BY {field} COLLATE NOCASE LIMIT 500"))?;
        Ok(q.query_map([kind.as_str()], |r| {
            Ok((r.get(0)?, r.get::<_, i64>(1)? as u64))
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn facet_items(
        &self,
        kind: MediaKind,
        field: &str,
        value: &str,
        offset: usize,
    ) -> Result<Vec<Media>> {
        let field = facet_expression(field)?;
        let mut q = self.conn.prepare(&format!("SELECT m.id,m.kind,m.title,m.artist,m.album,m.location,m.duration_ms,m.artwork,m.favorite,m.provider,m.group_id,m.track_number FROM media m JOIN media_facets f ON f.media_id=m.id WHERE m.kind=?1 AND CAST({field} AS TEXT)=?2 COLLATE NOCASE ORDER BY m.album COLLATE NOCASE,m.track_number,m.id LIMIT 100 OFFSET ?3"))?;
        Ok(q.query_map(
            params![kind.as_str(), value, sql_int(offset as u64)?],
            decode_media,
        )?
        .collect::<rusqlite::Result<_>>()?)
    }
    /// Rank local music using listening history and favorites.
    pub fn recommendations(&self, offset: usize) -> Result<Vec<Media>> {
        let mut q = self.conn.prepare_cached(
            "WITH affinity AS (
                SELECT m.artist,COUNT(*) AS plays FROM history h
                JOIN media m ON m.id=h.media_id WHERE m.kind='local_music'
                GROUP BY m.artist COLLATE NOCASE
            ), recent AS (
                SELECT media_id,MAX(played_at) AS last_played FROM history GROUP BY media_id
            )
            SELECT m.id,m.kind,m.title,m.artist,m.album,m.location,m.duration_ms,m.artwork,m.favorite,m.provider,m.group_id,m.track_number
            FROM media m LEFT JOIN affinity a ON a.artist=m.artist COLLATE NOCASE
            LEFT JOIN recent r ON r.media_id=m.id WHERE m.kind='local_music'
            ORDER BY (min(coalesce(a.plays,0),20) + m.favorite*5) DESC,
                (r.last_played IS NULL) DESC, coalesce(r.last_played,0), m.id
            LIMIT 100 OFFSET ?1"
        )?;
        Ok(q.query_map([sql_int(offset as u64)?], decode_media)?
            .collect::<rusqlite::Result<_>>()?)
    }
    /// Rank word-prefix matches using the local full-text index.
    /// Punctuation-only searches retain the literal substring behavior.
    pub fn search_ranked(
        &self,
        kind: Option<MediaKind>,
        search: &str,
        offset: usize,
    ) -> Result<Vec<Media>> {
        self.search_filtered(kind, search, offset, &SearchFilters::default())
    }
    pub fn search_filtered(
        &self,
        kind: Option<MediaKind>,
        search: &str,
        offset: usize,
        filters: &SearchFilters,
    ) -> Result<Vec<Media>> {
        let terms = search.split_whitespace().collect::<Vec<_>>();
        if terms.is_empty()
            || terms.len() > 16
            || terms
                .iter()
                .any(|term| !term.chars().all(char::is_alphanumeric))
        {
            if !filters.active() {
                return self.media_sorted(kind, search, offset, false, MediaSort::Title);
            }
            let sql = format!(
                "SELECT m.id,m.kind,m.title,m.artist,m.album,m.location,m.duration_ms,m.artwork,m.favorite,m.provider,m.group_id,m.track_number FROM media m WHERE (?2 IS NULL OR m.kind=?2) AND (?1='' OR instr(lower(m.title),lower(?1))>0 OR instr(lower(m.artist),lower(?1))>0 OR instr(lower(m.album),lower(?1))>0) {SEARCH_FILTER} ORDER BY m.title COLLATE NOCASE,m.id LIMIT 100 OFFSET ?3"
            );
            let mut q = self.conn.prepare(&sql)?;
            return Ok(q
                .query_map(
                    params![
                        search,
                        kind.map(|k| k.as_str()),
                        sql_int(offset as u64)?,
                        filters.min_duration_ms.map(sql_int).transpose()?,
                        filters.max_duration_ms.map(sql_int).transpose()?,
                        filters.year,
                        filters.genre,
                        filters.downloaded
                    ],
                    decode_media,
                )?
                .collect::<rusqlite::Result<_>>()?);
        }
        let mut expression = terms
            .iter()
            .map(|term| format!("\"{term}\"*"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let sql = format!(
            "SELECT m.id,m.kind,m.title,m.artist,m.album,m.location,m.duration_ms,m.artwork,m.favorite,m.provider,m.group_id,m.track_number FROM media_search JOIN media m ON m.rowid=media_search.rowid WHERE media_search MATCH ?1 AND (?2 IS NULL OR m.kind=?2) {SEARCH_FILTER} ORDER BY bm25(media_search,6.0,3.0,2.0,1.0,1.0,1.0,2.0,0.5),m.id LIMIT 100 OFFSET ?3"
        );
        let mut q = self.conn.prepare(&sql)?;
        let exact = q
            .query_map(
                params![
                    expression,
                    kind.map(|k| k.as_str()),
                    sql_int(offset as u64)?,
                    filters.min_duration_ms.map(sql_int).transpose()?,
                    filters.max_duration_ms.map(sql_int).transpose()?,
                    filters.year,
                    filters.genre,
                    filters.downloaded
                ],
                decode_media,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if !exact.is_empty() || offset != 0 {
            return Ok(exact);
        }
        drop(q);
        // Fuzzy fallback is bounded by token length and a fixed vocabulary sample.
        let mut groups = Vec::new();
        for term in terms {
            if term.chars().count() < 4 || term.chars().count() > 32 {
                return Ok(exact);
            }
            let lower = term.to_lowercase();
            let length = lower.chars().count() as i64;
            let mut vocab = self.conn.prepare_cached("SELECT term,doc FROM media_search_vocab WHERE length(term) BETWEEN ?1 AND ?2 ORDER BY doc DESC LIMIT 10000")?;
            let words = vocab
                .query_map(params![(length - 2).max(1), length + 2], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut candidates = words
                .into_iter()
                .filter_map(|(word, count)| {
                    if !word.chars().all(char::is_alphanumeric) {
                        return None;
                    }
                    let distance = edit_distance(&lower, &word);
                    (distance <= 2).then_some((distance, std::cmp::Reverse(count), word))
                })
                .collect::<Vec<_>>();
            candidates.sort();
            let mut alternatives = vec![format!("{term}*")];
            alternatives.extend(candidates.into_iter().take(4).map(|(_, _, word)| word));
            groups.push(format!("({})", alternatives.join(" OR ")));
        }
        expression = groups.join(" AND ");
        let mut q = self.conn.prepare(&sql)?;
        Ok(q.query_map(
            params![
                expression,
                kind.map(|k| k.as_str()),
                0i64,
                filters.min_duration_ms.map(sql_int).transpose()?,
                filters.max_duration_ms.map(sql_int).transpose()?,
                filters.year,
                filters.genre,
                filters.downloaded
            ],
            decode_media,
        )?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn media(
        &self,
        kind: Option<MediaKind>,
        search: &str,
        offset: usize,
        favorites: bool,
    ) -> Result<Vec<Media>> {
        self.media_sorted(kind, search, offset, favorites, MediaSort::Album)
    }
    pub fn media_sorted(
        &self,
        kind: Option<MediaKind>,
        search: &str,
        offset: usize,
        favorites: bool,
        sort: MediaSort,
    ) -> Result<Vec<Media>> {
        // Escaped LIKE patterns; all user values are parameters.
        let pattern = format!(
            "%{}%",
            search
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let sql = format!(
            "SELECT id,kind,title,artist,album,location,duration_ms,artwork,favorite,provider,group_id,track_number FROM media WHERE kind<>'trashed_recording' AND (?1 IS NULL OR kind=?1) AND (?2=0 OR favorite=1) AND (title LIKE ?3 ESCAPE '\\' OR artist LIKE ?3 ESCAPE '\\' OR album LIKE ?3 ESCAPE '\\' OR EXISTS (SELECT 1 FROM media_facets f WHERE f.media_id=media.id AND (f.genre LIKE ?3 ESCAPE '\\' OR f.composer LIKE ?3 ESCAPE '\\' OR CAST(f.year AS TEXT) LIKE ?3 ESCAPE '\\'))) ORDER BY {} LIMIT 100 OFFSET ?4",
            sort.order_by()
        );
        let mut q = self.conn.prepare_cached(&sql)?;
        Ok(q.query_map(
            params![
                kind.map(|k| k.as_str()),
                favorites,
                pattern,
                sql_int(offset as u64)?
            ],
            decode_media,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn get(&self, id: &str) -> Result<Option<Media>> {
        Ok(self.conn.prepare_cached("SELECT id,kind,title,artist,album,location,duration_ms,artwork,favorite,provider,group_id,track_number FROM media WHERE id=?1 AND kind<>'trashed_recording'")?.query_row([id], decode_media).optional()?)
    }
    pub fn count(&self) -> Result<u64> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM media WHERE kind<>'trashed_recording'",
            [],
            |r| r.get::<_, i64>(0),
        )? as u64)
    }
    pub fn favorite(&self, id: &str) -> Result<()> {
        self.conn
            .execute("UPDATE media SET favorite=NOT favorite WHERE id=?1", [id])?;
        self.conn.execute("UPDATE stations SET favorite=(SELECT favorite FROM media WHERE media.id=stations.id) WHERE id=?1", [id])?;
        self.sync_touch_media(id, false)?;
        Ok(())
    }
    pub fn progress(&self, id: &str) -> Result<u64> {
        Ok(self
            .conn
            .query_row(
                "SELECT position_ms FROM progress WHERE media_id=?1",
                [id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0)
            .max(0) as u64)
    }
    pub fn progress_with_age(&self, id: &str) -> Result<(u64, u64)> {
        Ok(self
            .conn
            .query_row(
                "SELECT position_ms,max(0,unixepoch()-updated) FROM progress WHERE media_id=?1",
                [id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?.max(0) as u64,
                        row.get::<_, i64>(1)?.max(0) as u64,
                    ))
                },
            )
            .optional()?
            .unwrap_or((0, 0)))
    }
    pub fn save_progress(&self, id: &str, ms: u64) -> Result<()> {
        self.conn.execute("INSERT INTO progress(media_id,position_ms,updated) VALUES(?1,?2,unixepoch()) ON CONFLICT(media_id) DO UPDATE SET position_ms=excluded.position_ms,updated=excluded.updated", params![id,sql_int(ms)?])?;
        self.sync_touch_media(id, true)?;
        Ok(())
    }
    pub fn played(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO history(media_id,played_at) VALUES(?1,unixepoch())",
            [id],
        )?;
        Ok(())
    }
    pub fn recent(&self) -> Result<Vec<Media>> {
        let mut q=self.conn.prepare_cached("SELECT m.id,m.kind,m.title,m.artist,m.album,m.location,m.duration_ms,m.artwork,m.favorite,m.provider,m.group_id,m.track_number FROM media m JOIN (SELECT media_id,MAX(played_at) t FROM history GROUP BY media_id) h ON h.media_id=m.id WHERE m.kind<>'trashed_recording' ORDER BY h.t DESC LIMIT 100")?;
        Ok(q.query_map([], decode_media)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn bookmark(&self, id: &str, ms: u64, name: &str) -> Result<()> {
        if name.trim().is_empty() {
            bail!("Give the bookmark a name");
        }
        self.conn.execute(
            "INSERT INTO bookmarks(media_id,position_ms,name) VALUES(?1,?2,?3)",
            params![id, sql_int(ms)?, name.trim()],
        )?;
        Ok(())
    }
    pub fn bookmarks(&self, id: &str) -> Result<Vec<Bookmark>> {
        let mut q=self.conn.prepare_cached("SELECT id,media_id,position_ms,name FROM bookmarks WHERE media_id=?1 ORDER BY position_ms")?;
        Ok(q.query_map([id], |r| {
            Ok(Bookmark {
                id: r.get(0)?,
                media_id: r.get(1)?,
                position_ms: r.get::<_, i64>(2)?.max(0) as u64,
                name: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn remove_bookmark(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM bookmarks WHERE id=?1", [id])?;
        Ok(())
    }
    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value])?;
        if crate::sync::allowed_setting(key) && self.setting("sync-device")?.is_some() {
            self.sync_put(
                &format!("s:{key}"),
                &crate::sync::Value::Setting(value.into()),
            )?;
        }
        Ok(())
    }
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .prepare_cached("SELECT value FROM settings WHERE key=?1")?
            .query_row([key], |r| r.get(0))
            .optional()?)
    }
    pub fn save_queue(&self, ids: &[String], cursor: usize) -> Result<()> {
        self.set("queue", &serde_json::to_string(&(ids, cursor))?)
    }
    pub fn load_queue(&self) -> Result<(Vec<String>, usize)> {
        Ok(self
            .setting("queue")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }
    pub fn playlist(&mut self, name: &str, ids: &[String]) -> Result<i64> {
        if name.trim().is_empty() {
            bail!("Give the playlist a name");
        }
        let tx = self.conn.transaction()?;
        tx.execute("INSERT INTO playlists(name) VALUES(?1)", [name.trim()])?;
        let id = tx.last_insert_rowid();
        for (i, item) in ids.iter().enumerate() {
            tx.execute(
                "INSERT INTO playlist_entries(playlist_id,position,media_id) VALUES(?1,?2,?3)",
                params![id, sql_int(i as u64)?, item],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }
    pub fn playlists(&self) -> Result<Vec<(i64, String)>> {
        let mut q = self
            .conn
            .prepare_cached("SELECT id,name FROM playlists ORDER BY name COLLATE NOCASE")?;
        Ok(q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn playlist_items(&self, id: i64) -> Result<Vec<Media>> {
        let mut q=self.conn.prepare_cached("SELECT m.id,m.kind,m.title,m.artist,m.album,m.location,m.duration_ms,m.artwork,m.favorite,m.provider,m.group_id,m.track_number FROM media m JOIN playlist_entries p ON p.media_id=m.id WHERE p.playlist_id=?1 AND m.kind<>'trashed_recording' ORDER BY p.position")?;
        Ok(q.query_map([id], decode_media)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    /// Edit entries by position so repeated tracks remain independent.
    pub fn edit_playlist(&mut self, id: i64, edit: PlaylistEdit) -> Result<()> {
        let tx = self.conn.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM playlists WHERE id=?1)",
            [id],
            |r| r.get(0),
        )?;
        if !exists {
            bail!("Playlist no longer exists");
        }
        let mut query = tx.prepare(
            "SELECT p.media_id,m.kind<>'trashed_recording' FROM playlist_entries p JOIN media m ON m.id=p.media_id WHERE p.playlist_id=?1 ORDER BY p.position",
        )?;
        let mut entries: Vec<(String, bool)> = query
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        drop(query);
        let visible = entries
            .iter()
            .enumerate()
            .filter_map(|(i, (_, show))| show.then_some(i))
            .collect::<Vec<_>>();
        match edit {
            PlaylistEdit::Move { from, to } => {
                let (Some(&from), Some(&to)) = (visible.get(from), visible.get(to)) else {
                    bail!("Invalid playlist position");
                };
                let entry = entries.remove(from);
                entries.insert(to, entry);
            }
            PlaylistEdit::Remove(index) => {
                let Some(&index) = visible.get(index) else {
                    bail!("Invalid playlist position");
                };
                entries.remove(index);
            }
            PlaylistEdit::Append(media) => entries.push((media, true)),
        }
        tx.execute("DELETE FROM playlist_entries WHERE playlist_id=?1", [id])?;
        for (position, (media, _)) in entries.iter().enumerate() {
            tx.execute(
                "INSERT INTO playlist_entries(playlist_id,position,media_id) VALUES(?1,?2,?3)",
                params![id, sql_int(position as u64)?, media],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn rename_playlist(&self, id: i64, name: &str) -> Result<()> {
        if name.trim().is_empty() {
            bail!("Give the playlist a name");
        }
        self.conn.execute(
            "UPDATE playlists SET name=?2 WHERE id=?1",
            params![id, name.trim()],
        )?;
        Ok(())
    }
    pub fn delete_playlist(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM playlists WHERE id=?1", [id])?;
        Ok(())
    }
    pub fn save_station(&mut self, s: &Station) -> Result<()> {
        crate::network::validate_url(&s.url, true)?;
        if s.name.trim().is_empty() {
            bail!("Give the station a name");
        }
        let tx = self.conn.transaction()?;
        tx.execute("INSERT INTO stations(id,name,url,country,language,tags,logo,custom,favorite) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(id) DO UPDATE SET name=excluded.name,url=excluded.url,country=excluded.country,language=excluded.language,tags=excluded.tags,logo=excluded.logo",params![s.id,s.name,s.url,s.country,s.language,s.tags,s.logo,s.custom,s.favorite])?;
        tx.commit()?;
        self.upsert(&[s.media()])
    }
    pub fn stations(&self) -> Result<Vec<Station>> {
        let mut q=self.conn.prepare_cached("SELECT id,name,url,country,language,tags,logo,custom,favorite FROM stations ORDER BY name COLLATE NOCASE")?;
        Ok(q.query_map([], |r| {
            Ok(Station {
                id: r.get(0)?,
                name: r.get(1)?,
                url: r.get(2)?,
                country: r.get(3)?,
                language: r.get(4)?,
                tags: r.get(5)?,
                logo: r.get(6)?,
                custom: r.get(7)?,
                favorite: r.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn delete_station(&mut self, id: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        let custom: bool = tx.query_row("SELECT custom FROM stations WHERE id=?1", [id], |r| {
            r.get(0)
        })?;
        if !custom {
            bail!(
                "Only custom stations can be deleted. Remove a public station from favorites instead."
            );
        }
        tx.execute("DELETE FROM stations WHERE id=?1", [id])?;
        tx.execute("DELETE FROM media WHERE id=?1", [id])?;
        tx.commit()?;
        Ok(())
    }
    pub fn fingerprints(&self) -> Result<std::collections::HashMap<String, (u64, u64)>> {
        let mut q = self
            .conn
            .prepare_cached("SELECT path,size,modified FROM files")?;
        Ok(q.query_map([], |r| {
            Ok((
                r.get(0)?,
                (
                    r.get::<_, i64>(1)?.max(0) as u64,
                    r.get::<_, i64>(2)?.max(0) as u64,
                ),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn fingerprint(&self, path: &str, size: u64, modified: u64) -> Result<()> {
        self.conn.execute("INSERT INTO files(path,size,modified) VALUES(?1,?2,?3) ON CONFLICT(path) DO UPDATE SET size=excluded.size,modified=excluded.modified",params![path,sql_int(size)?,sql_int(modified)?])?;
        Ok(())
    }
    pub fn lyrics(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT text FROM lyrics WHERE media_id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?)
    }
    pub fn save_lyrics(&self, id: &str, text: &str) -> Result<()> {
        self.conn.execute("INSERT INTO lyrics(media_id,text) VALUES(?1,?2) ON CONFLICT(media_id) DO UPDATE SET text=excluded.text",params![id,text])?;
        Ok(())
    }
    pub fn subscription(&self, url: &str, title: &str, kind: MediaKind) -> Result<()> {
        self.conn.execute("INSERT INTO subscriptions(url,title,kind) VALUES(?1,?2,?3) ON CONFLICT(url) DO UPDATE SET title=excluded.title",params![url,title,kind.as_str()])?;
        Ok(())
    }
    pub fn subscriptions(&self) -> Result<Vec<(String, String, MediaKind)>> {
        let mut q = self
            .conn
            .prepare_cached("SELECT url,title,kind FROM subscriptions ORDER BY title")?;
        Ok(q.query_map([], |r| {
            let s: String = r.get(2)?;
            Ok((r.get(0)?, r.get(1)?, parse_kind(&s)))
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn attach_download(&self, id: &str, path: &str) -> Result<()> {
        self.conn.execute("INSERT INTO downloads(media_id,path) VALUES(?1,?2) ON CONFLICT(media_id) DO UPDATE SET path=excluded.path",params![id,path])?;
        Ok(())
    }
    pub fn attach_automatic_download(&self, id: &str, path: &str) -> Result<()> {
        self.attach_download(id, path)?;
        self.conn.execute("INSERT OR REPLACE INTO automatic_downloads(media_id,created_at) VALUES(?1,unixepoch())", [id])?;
        Ok(())
    }
    pub fn automatic_downloads(&self) -> Result<Vec<(String, String, String, bool)>> {
        let mut q = self.conn.prepare_cached("SELECT a.media_id,d.path,m.group_id,EXISTS(SELECT 1 FROM completed_media c WHERE c.media_id=a.media_id) FROM automatic_downloads a JOIN downloads d ON d.media_id=a.media_id JOIN media m ON m.id=a.media_id ORDER BY a.created_at,a.media_id")?;
        Ok(
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?,
        )
    }
    pub fn forget_automatic_download(&self, id: &str) -> Result<()> {
        self.forget_download(id)
    }
    pub fn forget_download(&self, id: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM automatic_downloads WHERE media_id=?1", [id])?;
        tx.execute("DELETE FROM downloads WHERE media_id=?1", [id])?;
        tx.commit()?;
        Ok(())
    }
    pub fn download_path(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT path FROM downloads WHERE media_id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?)
    }
    /// Download indicators for a visible page, preserving legacy path conversion rules.
    pub fn download_flags(&self, ids: &[&str]) -> Result<HashSet<String>> {
        if ids.is_empty() {
            return Ok(HashSet::new());
        }
        let encoded = serde_json::to_string(ids)?;
        let mut q = self.conn.prepare_cached("SELECT media_id,path FROM downloads WHERE media_id IN (SELECT value FROM json_each(?1))")?;
        let rows = q.query_map([encoded], |r| {
            let id: String = r.get(0)?;
            Ok(r.get_ref(1)?.as_str().ok().map(|_| id))
        })?;
        let mut out = HashSet::new();
        for row in rows {
            if let Some(id) = row? {
                out.insert(id);
            }
        }
        Ok(out)
    }
    pub fn groups(&self, kind: MediaKind, field: &str) -> Result<Vec<(String, String, u64)>> {
        let field = match field {
            "artist" => "artist",
            "album" => "album",
            "group_id" => "group_id",
            _ => bail!("Unknown grouping"),
        };
        let mut q = self.conn.prepare(&format!("SELECT {field},CASE WHEN '{field}'='group_id' THEN MAX(album) ELSE {field} END,COUNT(*) FROM media WHERE kind=?1 AND {field}<>'' GROUP BY {field} ORDER BY 2 COLLATE NOCASE LIMIT 500"))?;
        Ok(q.query_map([kind.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64))
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn group_items(&self, kind: MediaKind, field: &str, value: &str) -> Result<Vec<Media>> {
        let field = match field {
            "artist" => "artist",
            "album" => "album",
            "group_id" => "group_id",
            _ => bail!("Unknown grouping"),
        };
        let mut q=self.conn.prepare(&format!("SELECT id,kind,title,artist,album,location,duration_ms,artwork,favorite,provider,group_id,track_number FROM media WHERE kind=?1 AND {field}=?2 ORDER BY album COLLATE NOCASE,track_number,title COLLATE NOCASE LIMIT 1000"))?;
        Ok(q.query_map(params![kind.as_str(), value], decode_media)?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn record_listen(
        &self,
        listen: &crate::scrobble::Listen,
        services: &[String],
    ) -> Result<i64> {
        let tx = self.conn.unchecked_transaction()?;
        let media_id = self.get(&listen.media_id)?.map(|m| m.id);
        tx.execute("INSERT INTO listens(media_id,title,artist,album,duration_ms,started_at,listened_ms) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(title,artist,album,started_at) DO UPDATE SET listened_ms=MAX(listens.listened_ms,excluded.listened_ms)",params![media_id,listen.title,listen.artist,listen.album,sql_int(listen.duration_ms)?,listen.started_at,sql_int(listen.listened_ms)?])?;
        let id = tx.query_row(
            "SELECT id FROM listens WHERE title=?1 AND artist=?2 AND album=?3 AND started_at=?4",
            params![listen.title, listen.artist, listen.album, listen.started_at],
            |r| r.get(0),
        )?;
        for service in services {
            tx.execute(
                "INSERT OR IGNORE INTO scrobble_outbox(service_id,listen_id) VALUES(?1,?2)",
                params![service, id],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }
    pub fn scrobbles(&self, now: i64) -> Result<Vec<(i64, String, crate::scrobble::Listen)>> {
        let mut q=self.conn.prepare("SELECT o.id,o.service_id,l.media_id,l.title,l.artist,l.album,l.duration_ms,l.started_at,l.listened_ms FROM scrobble_outbox o JOIN listens l ON l.id=o.listen_id WHERE o.next_attempt<=?1 ORDER BY o.id LIMIT 10")?;
        Ok(q.query_map([now], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                crate::scrobble::Listen {
                    media_id: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    title: r.get(3)?,
                    artist: r.get(4)?,
                    album: r.get(5)?,
                    duration_ms: r.get::<_, i64>(6)? as u64,
                    started_at: r.get(7)?,
                    listened_ms: r.get::<_, i64>(8)? as u64,
                },
            ))
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn scrobble_result(&self, id: i64, success: bool, now: i64) -> Result<()> {
        if success {
            self.conn
                .execute("DELETE FROM scrobble_outbox WHERE id=?1", [id])?;
        } else {
            self.conn.execute("UPDATE scrobble_outbox SET attempts=attempts+1,next_attempt=?2+MIN(3600,30*(1<<MIN(attempts,7))) WHERE id=?1",params![id,now])?;
        }
        Ok(())
    }
    pub fn pending_scrobbles(&self) -> Result<u64> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM scrobble_outbox", [], |r| {
                r.get::<_, i64>(0)
            })? as u64)
    }
    pub fn remove_scrobbles(&self, service: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM scrobble_outbox WHERE service_id=?1", [service])?;
        Ok(())
    }
    pub fn listening_history(&self) -> Result<Vec<crate::scrobble::Listen>> {
        let mut q=self.conn.prepare("SELECT media_id,title,artist,album,duration_ms,started_at,listened_ms FROM listens ORDER BY started_at DESC LIMIT 100000")?;
        Ok(q.query_map([], |r| {
            Ok(crate::scrobble::Listen {
                media_id: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                title: r.get(1)?,
                artist: r.get(2)?,
                album: r.get(3)?,
                duration_ms: r.get::<_, i64>(4)? as u64,
                started_at: r.get(5)?,
                listened_ms: r.get::<_, i64>(6)? as u64,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn set_completed(&self, id: &str, completed: bool) -> Result<()> {
        if completed {
            self.conn.execute("INSERT OR REPLACE INTO completed_media(media_id,completed_at) VALUES(?1,unixepoch())", [id])?;
        } else {
            self.conn
                .execute("DELETE FROM completed_media WHERE media_id=?1", [id])?;
        }
        Ok(())
    }
    pub fn is_completed(&self, id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM completed_media WHERE media_id=?1)",
            [id],
            |r| r.get(0),
        )?)
    }
    /// Only local files are returned. Remote downloads and streams are never removed by a library audit.
    pub fn local_files(&self) -> Result<Vec<(String, String)>> {
        let mut q = self.conn.prepare_cached("SELECT id,location FROM media WHERE provider='local' AND kind IN ('local_music','audiobook') ORDER BY id")?;
        Ok(q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
    /// Remove the index entry only. The underlying file is never deleted.
    pub fn forget_local_file(&mut self, id: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM files WHERE path IN (SELECT location FROM media WHERE id=?1 AND provider='local')", [id])?;
        tx.execute("DELETE FROM media WHERE id=?1 AND provider='local' AND kind IN ('local_music','audiobook')", [id])?;
        tx.commit()?;
        Ok(())
    }
    pub fn search_history(&self) -> Result<Vec<String>> {
        Ok(self
            .setting("search-history")?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default())
    }
    pub fn remember_search(&self, query: &str) -> Result<()> {
        let query = query.trim();
        if query.is_empty() || query.len() > 256 {
            return Ok(());
        }
        let mut history = self.search_history()?;
        history.retain(|q| !q.eq_ignore_ascii_case(query));
        history.insert(0, query.to_owned());
        history.truncate(30);
        self.set("search-history", &serde_json::to_string(&history)?)
    }
    pub fn clear_search_history(&self) -> Result<()> {
        self.set("search-history", "[]")
    }
    pub fn analytics_by(&self, field: &str) -> Result<Vec<(String, u64, u64)>> {
        let expression = match field {
            "artist" => "CASE WHEN l.artist='' THEN 'Unknown artist' ELSE l.artist END",
            "album" => {
                "CASE WHEN l.album='' THEN 'Unknown album' ELSE l.album || CASE WHEN l.artist='' THEN '' ELSE ' · ' || l.artist END END"
            }
            "genre" => "coalesce(nullif(f.genre,''),'Unknown genre')",
            _ => bail!("Unknown analytics field"),
        };
        let mut q = self.conn.prepare(&format!("SELECT {expression},COUNT(*),SUM(l.listened_ms) FROM listens l LEFT JOIN media_facets f ON f.media_id=l.media_id GROUP BY 1 ORDER BY 3 DESC LIMIT 50"))?;
        Ok(q.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, i64>(2)? as u64,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn analytics(&self) -> Result<Vec<(String, u64, u64)>> {
        let mut q=self.conn.prepare("SELECT CASE WHEN artist='' THEN 'Unknown artist' ELSE artist END,COUNT(*),SUM(listened_ms) FROM listens GROUP BY artist ORDER BY SUM(listened_ms) DESC LIMIT 30")?;
        Ok(q.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, i64>(1)? as u64,
                r.get::<_, i64>(2)? as u64,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn rename_media(&self, id: &str, title: &str) -> Result<()> {
        if title.trim().is_empty() {
            bail!("Enter a title");
        }
        self.conn.execute(
            "UPDATE media SET title=?2 WHERE id=?1",
            params![id, title.trim()],
        )?;
        Ok(())
    }
    /// Hide a managed recording without deleting its history, favorites or playlist entries.
    pub fn trash_recording(&self, id: &str) -> Result<()> {
        let count = self.conn.execute(
            "UPDATE media SET kind='trashed_recording' WHERE id=?1 AND kind='recording' AND provider='local'", [id]
        )?;
        if count != 1 {
            bail!("Recording no longer exists");
        }
        Ok(())
    }
    pub fn restore_recording(&self, location: &str) -> Result<bool> {
        Ok(self.conn.execute(
            "UPDATE media SET kind='recording' WHERE location=?1 AND kind='trashed_recording' AND provider='local'", [location]
        )? == 1)
    }
    pub fn remove_media(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM media WHERE id=?1", [id])?;
        Ok(())
    }
    pub fn unsubscribe(&self, url: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM subscriptions WHERE url=?1", [url])?;
        Ok(())
    }
    pub fn downloaded_items(&self) -> Result<Vec<Media>> {
        let mut q=self.conn.prepare("SELECT m.id,m.kind,m.title,m.artist,m.album,m.location,m.duration_ms,m.artwork,m.favorite,m.provider,m.group_id,m.track_number FROM media m JOIN downloads d ON d.media_id=m.id ORDER BY m.album,m.track_number LIMIT 100")?;
        Ok(q.query_map([], decode_media)?
            .collect::<rusqlite::Result<_>>()?)
    }
}
fn parse_kind(s: &str) -> MediaKind {
    match s {
        "online_music" => MediaKind::OnlineMusic,
        "audiobook" => MediaKind::Audiobook,
        "podcast" => MediaKind::Podcast,
        "radio" => MediaKind::Radio,
        "ambient" => MediaKind::Ambient,
        "recording" => MediaKind::Recording,
        _ => MediaKind::LocalMusic,
    }
}
pub(crate) fn decode_media(r: &rusqlite::Row<'_>) -> rusqlite::Result<Media> {
    let k: String = r.get(1)?;
    Ok(Media {
        id: r.get(0)?,
        kind: parse_kind(&k),
        title: r.get(2)?,
        artist: r.get(3)?,
        album: r.get(4)?,
        location: r.get(5)?,
        duration_ms: r.get::<_, i64>(6)?.max(0) as u64,
        artwork: r.get(7)?,
        favorite: r.get(8)?,
        provider: r.get(9)?,
        group_id: r.get(10)?,
        track_number: r.get(11)?,
    })
}

fn sql_int(n: u64) -> Result<i64> {
    Ok(i64::try_from(n)?)
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b = b.chars().collect::<Vec<_>>();
    let mut row = (0..=b.len()).collect::<Vec<_>>();
    for (i, ca) in a.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let old = row[j + 1];
            row[j + 1] = (row[j + 1] + 1)
                .min(row[j] + 1)
                .min(previous + usize::from(ca != *cb));
            previous = old;
        }
    }
    row[b.len()]
}

fn facet_expression(field: &str) -> Result<&'static str> {
    match field {
        "genre" => Ok("f.genre"),
        "composer" => Ok("f.composer"),
        "narrator" => Ok("f.narrator"),
        "year" => Ok("f.year"),
        "decade" => Ok("(f.year / 10 * 10)"),
        _ => bail!("Unknown metadata field"),
    }
}

#[cfg(test)]
mod performance_regression_tests {
    use super::*;
    #[test]
    fn prepared_media_lookup_observes_updates_deletion_and_decode_errors() {
        let mut db = Store::memory().unwrap();
        let mut item = Media::new(MediaKind::LocalMusic, "local", "/queue.flac", "Before");
        assert_eq!(db.get(&item.id).unwrap(), None);
        db.upsert(std::slice::from_ref(&item)).unwrap();
        assert_eq!(db.get(&item.id).unwrap(), Some(item.clone()));
        db.favorite(&item.id).unwrap();
        item.favorite = true;
        item.title = "After".into();
        item.duration_ms = 21000;
        db.upsert(std::slice::from_ref(&item)).unwrap();
        assert_eq!(db.get(&item.id).unwrap(), Some(item.clone()));
        db.conn
            .execute("UPDATE media SET duration_ms=x'00' WHERE id=?1", [&item.id])
            .unwrap();
        assert!(db.get(&item.id).is_err());
        db.conn
            .execute("UPDATE media SET duration_ms=21000 WHERE id=?1", [&item.id])
            .unwrap();
        assert_eq!(db.get(&item.id).unwrap(), Some(item.clone()));
        db.conn
            .execute("DELETE FROM media WHERE id=?1", [&item.id])
            .unwrap();
        assert_eq!(db.get(&item.id).unwrap(), None);
    }
    #[test]
    fn prepared_settings_observe_updates_and_deletions() {
        let db = Store::memory().unwrap();
        assert_eq!(db.setting("theme").unwrap(), None);
        db.set("theme", "black").unwrap();
        assert_eq!(db.setting("theme").unwrap().as_deref(), Some("black"));
        db.conn
            .execute("UPDATE settings SET value='white' WHERE key='theme'", [])
            .unwrap();
        assert_eq!(db.setting("theme").unwrap().as_deref(), Some("white"));
        db.conn
            .execute("DELETE FROM settings WHERE key='theme'", [])
            .unwrap();
        assert_eq!(db.setting("theme").unwrap(), None);
    }
    #[test]
    fn batched_flags_preserve_malformed_path_behavior() {
        let mut db = Store::memory().unwrap();
        let m = Media::new(MediaKind::LocalMusic, "local", "/audio.wav", "Audio");
        db.upsert(std::slice::from_ref(&m)).unwrap();
        for value in [
            rusqlite::types::Value::Blob(vec![0xff]),
            rusqlite::types::Value::Integer(12),
        ] {
            db.conn
                .execute(
                    "INSERT OR REPLACE INTO downloads(media_id,path) VALUES(?1,?2)",
                    params![m.id, value],
                )
                .unwrap();
            let expected = db.download_path(&m.id).ok().flatten().is_some();
            assert_eq!(
                db.download_flags(&[&m.id]).unwrap().contains(&m.id),
                expected
            );
        }
        db.conn
            .execute("UPDATE downloads SET path=CAST(x'ff' AS TEXT)", [])
            .unwrap();
        assert!(db.download_path(&m.id).is_err());
        assert!(db.download_flags(&[&m.id]).unwrap().is_empty());
    }
    #[test]
    fn revision_maximum_uses_the_counter_index() {
        let db = Store::memory().unwrap();
        let detail: String = db
            .conn
            .query_row(
                "EXPLAIN QUERY PLAN SELECT MAX(counter) FROM sync_records",
                [],
                |r| r.get(3),
            )
            .unwrap();
        assert!(detail.contains("sync_records_counter"), "{detail}");
    }
}
