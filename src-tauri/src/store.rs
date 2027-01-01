use crate::source_app::SourceApp;
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: i64,
    pub kind: String,
    pub text: Option<String>,
    pub image_path: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub source_app: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// When the content was last copied or added. Unlike `updated_at`, editing does not move it.
    pub copied_at: i64,
    pub pinned: bool,
}

/// Which items to list, besides the search text.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Filter {
    pub kind: Option<KindFilter>,
    pub app: Option<SourceApp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KindFilter {
    /// Links included.
    Text,
    Link,
    Image,
}

/// The characters of `char::is_whitespace`; SQLite's `trim` only drops spaces unless given others.
macro_rules! blanks {
    () => {
        "char(9, 10, 11, 12, 13, 32, 133, 160, 5760, 8192, 8193, 8194, 8195, 8196, 8197, 8198, \
         8199, 8200, 8201, 8202, 8232, 8233, 8239, 8287, 12288)"
    };
}

/// The whole text, blanks around it aside, is one http(s) URL with a host.
const IS_LINK: &str = concat!(
    "kind = 'text' AND (lower(trim(text, ", blanks!(), ")) GLOB 'http://[^/?#]*'
        OR lower(trim(text, ", blanks!(), ")) GLOB 'https://[^/?#]*')
    AND trim(text, ", blanks!(), ") NOT GLOB '*[' || ", blanks!(), " || ']*'"
);

pub enum NewContent<'a> {
    Text(&'a str),
    Image {
        path: &'a str,
        hash: &'a str,
        width: i64,
        height: i64,
    },
}

pub struct Store {
    conn: Connection,
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

const SELECT_COLS: &str =
    "id, kind, text, image_path, width, height, source_app, created_at, updated_at, copied_at, pinned";

/// Display order: pinned items first, each group newest first.
const DISPLAY_ORDER: &str = "pinned DESC, sort_key DESC";

fn row_to_item(row: &Row) -> rusqlite::Result<Item> {
    Ok(Item {
        id: row.get(0)?,
        kind: row.get(1)?,
        text: row.get(2)?,
        image_path: row.get(3)?,
        width: row.get(4)?,
        height: row.get(5)?,
        source_app: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
        copied_at: row.get(9)?,
        pinned: row.get(10)?,
    })
}

fn escape_like(q: &str) -> String {
    let mut s = String::with_capacity(q.len());
    for c in q.chars() {
        if matches!(c, '%' | '_' | '\\') {
            s.push('\\');
        }
        s.push(c);
    }
    s
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::init(Connection::open(path)?)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             -- Deleted text is overwritten in the file rather than left in free pages.
             PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS items (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 kind TEXT NOT NULL,
                 text TEXT,
                 image_path TEXT,
                 width INTEGER,
                 height INTEGER,
                 hash TEXT NOT NULL,
                 sort_key REAL NOT NULL,
                 source_app TEXT,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS items_sort_key ON items(sort_key);
             CREATE INDEX IF NOT EXISTS items_hash ON items(hash);
             CREATE TABLE IF NOT EXISTS kv (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );",
        )?;
        // Databases made by older versions lack the columns added since.
        let has_column = |name: &str| -> rusqlite::Result<bool> {
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('items') WHERE name = ?1)",
                [name],
                |r| r.get(0),
            )
        };
        if !has_column("pinned")? {
            conn.execute_batch("ALTER TABLE items ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0")?;
        }
        if !has_column("copied_at")? {
            // Older versions did not tell a copy from an edit, so the later of the two is
            // used. One transaction, or a crash in between would leave the items at 0.
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE items ADD COLUMN copied_at INTEGER NOT NULL DEFAULT 0;
                 UPDATE items SET copied_at = updated_at;
                 COMMIT;",
            )?;
        }
        if !has_column("source_app_id")? {
            conn.execute_batch("ALTER TABLE items ADD COLUMN source_app_id TEXT")?;
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS items_display ON items(pinned, sort_key)",
        )?;
        Ok(Self { conn })
    }

    fn top_key(&self) -> rusqlite::Result<f64> {
        self.conn
            .query_row("SELECT COALESCE(MAX(sort_key), 0) FROM items", [], |r| {
                r.get(0)
            })
    }

    pub fn get(&self, id: i64) -> rusqlite::Result<Option<Item>> {
        self.conn
            .query_row(
                &format!("SELECT {SELECT_COLS} FROM items WHERE id = ?1"),
                [id],
                row_to_item,
            )
            .optional()
    }

    /// Adds content at the top, below the pinned items. An identical existing item is
    /// moved to the top of its group (it stays pinned) instead of being duplicated;
    /// returns `(item, was_new)`.
    pub fn add(
        &self,
        content: NewContent,
        source_app: Option<&SourceApp>,
    ) -> rusqlite::Result<(Item, bool)> {
        let (kind, text, image_path, width, height, hash) = match content {
            NewContent::Text(t) => ("text", Some(t), None, None, None, sha256_hex(t.as_bytes())),
            NewContent::Image {
                path,
                hash,
                width,
                height,
            } => (
                "image",
                None,
                Some(path),
                Some(width),
                Some(height),
                hash.to_string(),
            ),
        };
        let now = now_ms();
        let key = self.top_key()? + 1.0;
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM items WHERE hash = ?1 AND kind = ?2 LIMIT 1",
                params![hash, kind],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            // The source shown stays that of the first copy; only a missing id is filled in.
            self.conn.execute(
                "UPDATE items SET sort_key = ?1, updated_at = ?2, copied_at = ?2,
                     source_app_id = CASE WHEN source_app = ?4 THEN COALESCE(source_app_id, ?5) ELSE source_app_id END
                 WHERE id = ?3",
                params![
                    key,
                    now,
                    id,
                    source_app.map(|a| &a.name),
                    source_app.and_then(|a| a.id.as_ref())
                ],
            )?;
            return Ok((self.get(id)?.expect("row exists"), false));
        }
        self.conn.execute(
            "INSERT INTO items (kind, text, image_path, width, height, hash, sort_key, source_app, source_app_id, created_at, updated_at, copied_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, ?10)",
            params![
                kind,
                text,
                image_path,
                width,
                height,
                hash,
                key,
                source_app.map(|a| &a.name),
                source_app.and_then(|a| a.id.as_ref()),
                now
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok((self.get(id)?.expect("row exists"), true))
    }

    /// Inserts texts at the top keeping their order (texts[0] ends up first; a text that
    /// is already pinned goes to the top of the pinned items instead).
    pub fn add_many_at_top(&self, texts: &[String]) -> rusqlite::Result<Vec<Item>> {
        // All or nothing, so a failure never leaves half of a multi-item add.
        let tx = self.conn.unchecked_transaction()?;
        let mut out = Vec::with_capacity(texts.len());
        for t in texts.iter().rev() {
            out.push(self.add(NewContent::Text(t), None)?.0);
        }
        tx.commit()?;
        out.reverse();
        Ok(out)
    }

    pub fn list(&self, query: &str, filter: &Filter, limit: i64, offset: i64) -> rusqlite::Result<Vec<Item>> {
        use rusqlite::types::Value;
        let mut conds: Vec<String> = Vec::new();
        let mut values: Vec<Value> = vec![limit.into(), offset.into()];
        let mut bind = |v: &str| {
            values.push(Value::from(v.to_string()));
            format!("?{}", values.len())
        };
        match filter.kind {
            Some(KindFilter::Text) => conds.push("kind = 'text'".into()),
            Some(KindFilter::Link) => conds.push(IS_LINK.into()),
            Some(KindFilter::Image) => conds.push("kind = 'image'".into()),
            None => {}
        }
        if let Some(app) = &filter.app {
            // Items recorded before ids were stored have only the name.
            let by_name = format!("(source_app_id IS NULL AND source_app = {})", bind(&app.name));
            conds.push(match &app.id {
                Some(id) => format!("(source_app_id = {} OR {by_name})", bind(id)),
                None => by_name,
            });
        }
        // Every whitespace-separated term must match (AND search). The kind is checked once, not
        // per term: SQLite limits how many conditions can be chained.
        if !query.trim().is_empty() {
            conds.push("kind = 'text'".into());
        }
        for term in query.split_whitespace() {
            let pattern = bind(&format!("%{}%", escape_like(term)));
            conds.push(format!("text LIKE {pattern} ESCAPE '\\'"));
        }
        let filter_sql = if conds.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", conds.join(" AND "))
        };
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SELECT_COLS} FROM items {filter_sql} ORDER BY {DISPLAY_ORDER} LIMIT ?1 OFFSET ?2"
        ))?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values), row_to_item)?;
        rows.collect()
    }

    #[cfg(test)]
    pub fn count(&self) -> rusqlite::Result<i64> {
        self.conn
            .query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))
    }

    pub fn update_text(&self, id: i64, text: &str) -> rusqlite::Result<Option<Item>> {
        self.conn.execute(
            "UPDATE items SET text = ?1, hash = ?2, updated_at = ?3 WHERE id = ?4 AND kind = 'text'",
            params![text, sha256_hex(text.as_bytes()), now_ms(), id],
        )?;
        self.get(id)
    }

    /// Returns the image path of the deleted row so the caller can remove the file.
    pub fn delete(&self, id: i64) -> rusqlite::Result<Option<String>> {
        let path: Option<Option<String>> = self
            .conn
            .query_row("SELECT image_path FROM items WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        self.conn.execute("DELETE FROM items WHERE id = ?1", [id])?;
        Ok(path.flatten())
    }

    /// Deletes all `ids` in one transaction (all or nothing); returns image paths of deleted rows.
    pub fn delete_many(&self, ids: &[i64]) -> rusqlite::Result<Vec<String>> {
        let tx = self.conn.unchecked_transaction()?;
        let mut paths = Vec::new();
        for id in ids {
            let path: Option<Option<String>> = tx
                .query_row("SELECT image_path FROM items WHERE id = ?1", [id], |r| r.get(0))
                .optional()?;
            tx.execute("DELETE FROM items WHERE id = ?1", [id])?;
            paths.extend(path.flatten());
        }
        tx.commit()?;
        Ok(paths)
    }

    /// Pins or unpins an item. Either way it goes to the top of the group it enters,
    /// so an old item that is unpinned is not the next one `prune` removes.
    /// Returns false when the item no longer exists.
    pub fn set_pinned(&self, id: i64, pinned: bool) -> rusqlite::Result<bool> {
        let key = self.top_key()? + 1.0;
        self.conn.execute(
            "UPDATE items SET pinned = ?1, sort_key = ?2 WHERE id = ?3 AND pinned != ?1",
            params![pinned, key, id],
        )?;
        Ok(self.get(id)?.is_some())
    }

    /// `(id, copied_at)` of the items last copied at `since` (ms) or later, all of them for
    /// None. Pinned items are left out. Not `updated_at`: editing an old item does not make
    /// it recent.
    pub fn clearable(&self, since: Option<i64>) -> rusqlite::Result<Vec<(i64, i64)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, copied_at FROM items WHERE pinned = 0 AND (?1 IS NULL OR copied_at >= ?1)")?;
        let rows = stmt.query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    /// Deletes what `clearable` returned, except items pinned or copied again since, and
    /// leaves none of their text in the database files.
    pub fn clear(&self, items: &[(i64, i64)]) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for (id, copied_at) in items {
            tx.execute(
                "DELETE FROM items WHERE id = ?1 AND copied_at = ?2 AND pinned = 0",
                [id, copied_at],
            )?;
        }
        tx.commit()?;
        // The rows are gone whatever happens below, so a failure is not the caller's. VACUUM
        // also drops what was deleted before `secure_delete` was in use.
        if let Err(e) = self.conn.execute_batch("VACUUM") {
            eprintln!("stashling: cannot compact the history database: {e}");
        }
        self.truncate_wal();
        Ok(())
    }

    /// Deletes the items last copied before `before` (ms) except pinned ones; returns the
    /// number of deleted rows and the image paths among them.
    pub fn expire(&self, before: i64) -> rusqlite::Result<(usize, Vec<String>)> {
        let removed: Vec<Option<String>> = {
            let mut stmt = self.conn.prepare(
                "DELETE FROM items WHERE pinned = 0 AND copied_at < ?1 RETURNING image_path",
            )?;
            let rows = stmt.query_map([before], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if !removed.is_empty() {
            self.truncate_wal();
        }
        Ok((removed.len(), removed.into_iter().flatten().collect()))
    }

    /// The write-ahead log keeps earlier versions of the pages, with the deleted text in them.
    fn truncate_wal(&self) {
        // Reports a log it could not empty as a value, not as an error.
        let busy = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, bool>(0));
        if !matches!(busy, Ok(false)) {
            eprintln!("stashling: cannot empty the history log: {busy:?}");
        }
    }

    /// The apps the items came from, by name. Items recorded before ids were stored only
    /// count when no other item gives the id of that name.
    pub fn source_apps(&self) -> rusqlite::Result<Vec<SourceApp>> {
        let mut stmt = self.conn.prepare(
            "WITH apps AS (SELECT DISTINCT source_app AS name, source_app_id AS id FROM items
                           WHERE source_app IS NOT NULL)
             SELECT name, id FROM apps a
             WHERE id IS NOT NULL
                 OR NOT EXISTS (SELECT 1 FROM apps o WHERE o.name = a.name AND o.id IS NOT NULL)
             ORDER BY name COLLATE NOCASE, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SourceApp {
                name: r.get(0)?,
                id: r.get(1)?,
            })
        })?;
        rows.collect()
    }

    /// Image paths of all items.
    pub fn image_paths(&self) -> rusqlite::Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT image_path FROM items WHERE image_path IS NOT NULL")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        rows.collect()
    }

    /// Moves `id` so it sits directly below `above_id` (or at the top when `above_id`
    /// is None), in display order. An item stays in its group (pinned or not): below an
    /// item of the other group means the nearest end of its own.
    pub fn move_item(&self, id: i64, above_id: Option<i64>) -> rusqlite::Result<()> {
        let key_of = |iid: i64| -> rusqlite::Result<Option<(f64, bool)>> {
            self.conn
                .query_row("SELECT sort_key, pinned FROM items WHERE id = ?1", [iid], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()
        };
        let Some((_, pinned)) = key_of(id)? else {
            return Ok(());
        };
        let new_key = match above_id {
            None => self.top_key()? + 1.0,
            Some(above) => {
                let Some((above_key, above_pinned)) = key_of(above)? else {
                    return Ok(());
                };
                if above_pinned != pinned {
                    let new_key: f64 = if pinned {
                        self.conn.query_row(
                            "SELECT MIN(sort_key) - 1 FROM items WHERE pinned = 1",
                            [],
                            |r| r.get(0),
                        )?
                    } else {
                        self.top_key()? + 1.0
                    };
                    return self.set_sort_key(id, new_key);
                }
                let below_key: Option<f64> = self
                    .conn
                    .query_row(
                        "SELECT sort_key FROM items WHERE sort_key < ?1 AND id != ?2 AND pinned = ?3
                         ORDER BY sort_key DESC LIMIT 1",
                        params![above_key, id, pinned],
                        |r| r.get(0),
                    )
                    .optional()?;
                match below_key {
                    Some(b) if above_key - b > 1e-9 => (above_key + b) / 2.0,
                    Some(_) => {
                        self.renumber()?;
                        return self.move_item(id, above_id);
                    }
                    None => above_key - 1.0,
                }
            }
        };
        self.set_sort_key(id, new_key)
    }

    fn set_sort_key(&self, id: i64, key: f64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE items SET sort_key = ?1 WHERE id = ?2",
            params![key, id],
        )?;
        Ok(())
    }

    fn renumber(&self) -> rusqlite::Result<()> {
        let ids: Vec<i64> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM items ORDER BY sort_key ASC")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let tx = self.conn.unchecked_transaction()?;
        for (i, id) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE items SET sort_key = ?1 WHERE id = ?2",
                params![(i + 1) as f64, id],
            )?;
        }
        tx.commit()
    }

    /// Keeps the newest `max_items` rows and every pinned one, which do not count toward
    /// the limit; returns image paths of removed rows.
    pub fn prune(&self, max_items: i64) -> rusqlite::Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, image_path FROM items WHERE pinned = 0
             ORDER BY sort_key DESC LIMIT -1 OFFSET ?1",
        )?;
        let rows: Vec<(i64, Option<String>)> = stmt
            .query_map([max_items], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut paths = Vec::new();
        for (id, path) in rows {
            self.conn.execute("DELETE FROM items WHERE id = ?1", [id])?;
            if let Some(p) = path {
                paths.push(p);
            }
        }
        Ok(paths)
    }

    pub fn image_path_in_use(&self, path: &str) -> rusqlite::Result<bool> {
        self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM items WHERE image_path = ?1)",
            [path],
            |r| r.get(0),
        )
    }

    pub fn kv_get(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.conn
            .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
            .optional()
    }

    pub fn kv_set(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO kv (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(items: &[Item]) -> Vec<String> {
        items.iter().map(|i| i.text.clone().unwrap_or_default()).collect()
    }

    fn add_text(s: &Store, t: &str) -> Item {
        s.add(NewContent::Text(t), None).unwrap().0
    }

    #[test]
    fn newest_item_is_listed_first() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        add_text(&s, "a");
        add_text(&s, "b");
        // Act
        let items = s.list("", &Filter::default(), 10, 0).unwrap();
        // Assert
        assert_eq!(texts(&items), vec!["b", "a"]);
    }

    #[test]
    fn duplicate_copy_moves_existing_item_to_top() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        let first = add_text(&s, "a");
        add_text(&s, "b");
        // Act
        let (again, was_new) = s.add(NewContent::Text("a"), None).unwrap();
        // Assert
        assert!(!was_new);
        assert_eq!(again.id, first.id);
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["a", "b"]);
        assert_eq!(s.count().unwrap(), 2);
    }

    #[test]
    fn search_requires_all_terms_and_treats_wildcards_literally() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        add_text(&s, "hello world");
        add_text(&s, "hello there");
        add_text(&s, "100% done");
        add_text(&s, "100 done");
        // Act
        let both = s.list("hello world", &Filter::default(), 10, 0).unwrap();
        let percent = s.list("100%", &Filter::default(), 10, 0).unwrap();
        // Assert
        assert_eq!(texts(&both), vec!["hello world"]);
        assert_eq!(texts(&percent), vec!["100% done"]);
    }

    #[test]
    fn move_item_places_it_below_given_item() {
        // Arrange: display order c, b, a
        let s = Store::open_in_memory().unwrap();
        let a = add_text(&s, "a");
        add_text(&s, "b");
        let c = add_text(&s, "c");
        // Act: move c below a (to the bottom)
        s.move_item(c.id, Some(a.id)).unwrap();
        // Assert
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["b", "a", "c"]);
    }

    #[test]
    fn move_item_to_top_and_between() {
        // Arrange: display order c, b, a
        let s = Store::open_in_memory().unwrap();
        let a = add_text(&s, "a");
        let b = add_text(&s, "b");
        let c = add_text(&s, "c");
        // Act
        s.move_item(a.id, None).unwrap(); // a, c, b
        s.move_item(b.id, Some(a.id)).unwrap(); // a, b, c
        // Assert
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["a", "b", "c"]);
        let _ = c;
    }

    #[test]
    fn repeated_moves_into_same_gap_keep_order_after_renumber() {
        // Arrange: display order: top, x, bottom
        let s = Store::open_in_memory().unwrap();
        let bottom = add_text(&s, "bottom");
        let top = add_text(&s, "top");
        // Act: push 80 items one by one directly below "top" to exhaust float precision
        for i in 0..80 {
            let it = add_text(&s, &format!("n{i}"));
            s.move_item(it.id, Some(top.id)).unwrap();
        }
        // Assert: top stays first, bottom last, newest inserted directly under top
        let list = texts(&s.list("", &Filter::default(), 200, 0).unwrap());
        assert_eq!(list.first().unwrap(), "top");
        assert_eq!(list[1], "n79");
        assert_eq!(list.last().unwrap(), "bottom");
        assert_eq!(list.len(), 82);
        let _ = bottom;
    }

    #[test]
    fn delete_many_removes_all_and_returns_image_paths() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        let a = add_text(&s, "a");
        let img = s
            .add(NewContent::Image { path: "/img/x.png", hash: "hx", width: 1, height: 1 }, None)
            .unwrap()
            .0;
        add_text(&s, "c");
        // Act
        let paths = s.delete_many(&[a.id, img.id, 9999]).unwrap();
        // Assert
        assert_eq!(paths, vec!["/img/x.png".to_string()]);
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["c"]);
    }

    #[test]
    fn add_many_at_top_keeps_given_order() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        add_text(&s, "old");
        // Act
        s.add_many_at_top(&["1".into(), "2".into(), "3".into()]).unwrap();
        // Assert
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["1", "2", "3", "old"]);
    }

    #[test]
    fn prune_removes_lowest_items_and_returns_image_paths() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        s.add(
            NewContent::Image { path: "/img/1.png", hash: "h1", width: 1, height: 1 },
            None,
        )
        .unwrap();
        add_text(&s, "b");
        add_text(&s, "c");
        // Act
        let removed = s.prune(2).unwrap();
        // Assert
        assert_eq!(removed, vec!["/img/1.png".to_string()]);
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["c", "b"]);
    }

    #[test]
    fn prune_neither_counts_nor_removes_pinned_items() {
        // Arrange: a pinned text and a pinned image, older than everything else
        let s = Store::open_in_memory().unwrap();
        let text = add_text(&s, "pinned");
        let image = s
            .add(NewContent::Image { path: "/img/p.png", hash: "hp", width: 1, height: 1 }, None)
            .unwrap()
            .0;
        s.set_pinned(image.id, true).unwrap();
        s.set_pinned(text.id, true).unwrap();
        for t in ["a", "b", "c"] {
            add_text(&s, t);
        }
        // Act
        let removed = s.prune(2).unwrap();
        // Assert
        assert!(removed.is_empty());
        assert!(s.image_path_in_use("/img/p.png").unwrap());
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["pinned", "", "c", "b"]);
    }

    #[test]
    fn a_pin_survives_copying_again_editing_and_moving() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        let a = add_text(&s, "a");
        let b = add_text(&s, "b");
        s.set_pinned(b.id, true).unwrap();
        s.set_pinned(a.id, true).unwrap(); // a, b
        add_text(&s, "new");
        // Act
        let (again, was_new) = s.add(NewContent::Text("b"), None).unwrap();
        s.update_text(b.id, "b edited").unwrap();
        s.move_item(a.id, None).unwrap();
        // Assert
        assert!(!was_new && again.pinned);
        let list = s.list("", &Filter::default(), 10, 0).unwrap();
        assert_eq!(texts(&list), vec!["a", "b edited", "new"]);
        assert_eq!(list.iter().map(|i| i.pinned).collect::<Vec<_>>(), vec![true, true, false]);
    }

    #[test]
    fn unpinned_item_goes_to_the_top_of_the_others() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        let a = add_text(&s, "a");
        s.set_pinned(a.id, true).unwrap();
        add_text(&s, "b");
        add_text(&s, "c");
        // Act
        s.set_pinned(a.id, false).unwrap();
        // Assert
        assert!(!s.set_pinned(9999, true).unwrap());
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["a", "c", "b"]);
    }

    #[test]
    fn move_item_stays_in_its_group() {
        // Arrange: display order p2, p1 (pinned), c, b, a
        let s = Store::open_in_memory().unwrap();
        let p1 = add_text(&s, "p1");
        let p2 = add_text(&s, "p2");
        let a = add_text(&s, "a");
        add_text(&s, "b");
        let c = add_text(&s, "c");
        s.set_pinned(p1.id, true).unwrap();
        s.set_pinned(p2.id, true).unwrap();
        // Act: an unpinned item below the last pinned one, a pinned item below an unpinned one
        s.move_item(a.id, Some(p1.id)).unwrap();
        s.move_item(p2.id, Some(c.id)).unwrap();
        // Assert
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["p1", "p2", "a", "c", "b"]);
        // Act: within a group
        s.move_item(a.id, Some(c.id)).unwrap();
        s.move_item(p2.id, None).unwrap();
        // Assert
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["p2", "p1", "c", "a", "b"]);
    }

    #[test]
    fn search_lists_pinned_matches_first() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        let old = add_text(&s, "note old");
        add_text(&s, "note new");
        s.set_pinned(old.id, true).unwrap();
        add_text(&s, "note newest");
        // Act
        let found = s.list("note", &Filter::default(), 10, 0).unwrap();
        // Assert
        assert_eq!(texts(&found), vec!["note old", "note newest", "note new"]);
    }

    fn set_copied_at(s: &Store, id: i64, at: i64) {
        s.conn
            .execute("UPDATE items SET copied_at = ?1 WHERE id = ?2", [at, id])
            .unwrap();
    }

    #[test]
    fn clear_removes_the_recent_items_only() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        let old = add_text(&s, "old");
        let pinned = add_text(&s, "pinned");
        let image = s
            .add(NewContent::Image { path: "/img/r.png", hash: "hr", width: 1, height: 1 }, None)
            .unwrap()
            .0;
        for (id, at) in [(old.id, 100), (pinned.id, 200), (image.id, 200)] {
            set_copied_at(&s, id, at);
        }
        s.set_pinned(pinned.id, true).unwrap();
        // Editing is not copying.
        s.update_text(old.id, "old, edited").unwrap();
        // Act
        let found = s.clearable(Some(200)).unwrap();
        add_text(&s, "copied while the question was open");
        s.clear(&found).unwrap();
        // Assert
        assert_eq!(found, vec![(image.id, 200)]);
        assert!(s.image_paths().unwrap().is_empty());
        assert_eq!(
            texts(&s.list("", &Filter::default(), 10, 0).unwrap()),
            vec!["pinned", "copied while the question was open", "old, edited"]
        );
    }

    #[test]
    fn clearing_everything_keeps_pinned_items_and_leaves_no_text_in_the_files() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("stashling-clear-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("history.sqlite3");
        let s = Store::open(&path).unwrap();
        let keep = add_text(&s, "keep-me");
        for i in 0..200 {
            add_text(&s, &format!("very-secret-{i}"));
        }
        let late = add_text(&s, "pinned while the question was open");
        let again = add_text(&s, "copied again while the question was open");
        set_copied_at(&s, again.id, 1);
        s.set_pinned(keep.id, true).unwrap();
        // Act
        let found = s.clearable(None).unwrap();
        s.set_pinned(late.id, true).unwrap();
        add_text(&s, "copied again while the question was open");
        s.clear(&found).unwrap();
        // Assert
        assert_eq!(found.len(), 202);
        assert_eq!(s.count().unwrap(), 3);
        for file in std::fs::read_dir(&dir).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            assert!(!bytes.windows(11).any(|w| w == b"very-secret"));
        }
        drop(s);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn expire_removes_items_copied_before_the_limit() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        for (t, at) in [("expired", 99), ("kept", 100), ("pinned", 1), ("copied again", 1)] {
            let id = add_text(&s, t).id;
            set_copied_at(&s, id, at);
            s.set_pinned(id, t == "pinned").unwrap();
        }
        add_text(&s, "copied again");
        // Act
        let removed = s.expire(100).unwrap();
        // Assert
        assert_eq!(removed, (1, vec![]));
        assert_eq!(texts(&s.list("", &Filter::default(), 10, 0).unwrap()), vec!["pinned", "copied again", "kept"]);
    }

    #[test]
    fn source_apps_are_listed_once_with_their_id_when_known() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        let app = |name: &str, id: Option<&str>| SourceApp { name: name.into(), id: id.map(Into::into) };
        for (text, from) in [
            ("1", Some(app("Safari", None))),
            ("2", Some(app("Safari", Some("com.apple.Safari")))),
            ("3", Some(app("Safari", Some("com.apple.Safari")))),
            ("4", Some(app("mail", None))),
            ("5", None),
            ("6", Some(app("Notes", None))),
            ("6", Some(app("Other", Some("org.example.other")))),
            ("6", Some(app("Notes", Some("com.apple.Notes")))),
        ] {
            s.add(NewContent::Text(text), from.as_ref()).unwrap();
        }
        // Act
        let apps = s.source_apps().unwrap();
        // Assert
        assert_eq!(apps, vec![app("mail", None), app("Notes", Some("com.apple.Notes")), app("Safari", Some("com.apple.Safari"))]);
    }

    #[test]
    fn a_database_of_an_older_version_is_upgraded() {
        // Arrange: the schema of 0.12
        let dir = std::env::temp_dir().join(format!("stashling-pin-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("history.sqlite3");
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE items (
                     id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, text TEXT,
                     image_path TEXT, width INTEGER, height INTEGER, hash TEXT NOT NULL,
                     sort_key REAL NOT NULL, source_app TEXT, created_at INTEGER NOT NULL,
                     updated_at INTEGER NOT NULL
                 );
                 INSERT INTO items (kind, text, hash, sort_key, created_at, updated_at)
                 VALUES ('text', 'old', 'h1', 1, 1, 5), ('text', 'new', 'h2', 2, 2, 9);",
            )
            .unwrap();
        // Act
        let s = Store::open(&path).unwrap();
        let items = s.list("", &Filter::default(), 10, 0).unwrap();
        assert_eq!(s.clearable(Some(9)).unwrap(), vec![(items[0].id, 9)]);
        s.set_pinned(items[1].id, true).unwrap();
        drop(s);
        let reopened = Store::open(&path).unwrap().list("", &Filter::default(), 10, 0).unwrap();
        // Assert
        assert_eq!(texts(&items), vec!["new", "old"]);
        assert!(items.iter().all(|i| !i.pinned));
        assert_eq!(items.iter().map(|i| i.copied_at).collect::<Vec<_>>(), vec![9, 5]);
        assert_eq!(texts(&reopened), vec!["old", "new"]);
        assert!(reopened[0].pinned);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn update_text_changes_content_and_dedup_hash() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        let a = add_text(&s, "a");
        add_text(&s, "b");
        // Act
        s.update_text(a.id, "edited").unwrap();
        let (again, was_new) = s.add(NewContent::Text("edited"), None).unwrap();
        // Assert
        assert!(!was_new);
        assert_eq!(again.id, a.id);
    }

    fn app(name: &str, id: Option<&str>) -> SourceApp {
        SourceApp { name: name.into(), id: id.map(Into::into) }
    }

    fn by_kind(kind: KindFilter) -> Filter {
        Filter { kind: Some(kind), app: None }
    }

    fn by_app(name: &str, id: Option<&str>) -> Filter {
        Filter { kind: None, app: Some(app(name, id)) }
    }

    #[test]
    fn links_are_texts_that_are_one_url_as_a_whole() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        let links = [
            "https://example.com/a?b=[c]*",
            "http://localhost:3000",
            " \n\thttps://example.com/trailing\r\n",
            "\u{3000}HTTPS://EXAMPLE.COM\u{a0}\u{2003}",
        ];
        let others = [
            "see https://example.com",
            "https://example.com and more",
            "https://a.example\nhttps://b.example",
            "https://example.com\u{3000}メモ",
            "https://example.com\u{2003}memo",
            "https://",
            "https://?q=foo",
            "https:///path",
            "ftp://example.com",
            "httpsx://example.com",
            "",
        ];
        for t in links.iter().chain(&others) {
            add_text(&s, t);
        }
        s.add(NewContent::Image { path: "/img/a.png", hash: "h", width: 1, height: 1 }, None)
            .unwrap();
        // Act / Assert
        let mut found = texts(&s.list("", &by_kind(KindFilter::Link), 100, 0).unwrap());
        found.reverse();
        assert_eq!(found, links);
        assert_eq!(s.list("", &by_kind(KindFilter::Text), 100, 0).unwrap().len(), links.len() + others.len());
        assert_eq!(s.list("", &by_kind(KindFilter::Image), 100, 0).unwrap().len(), 1);
    }

    #[test]
    fn blanks_are_the_ones_rust_knows() {
        // Arrange
        let all: String = (0..=0x10FFFFu32).filter_map(char::from_u32).filter(|c| c.is_whitespace()).collect();
        // Act
        let sqlite: String = Store::open_in_memory()
            .unwrap()
            .conn
            .query_row(concat!("SELECT ", blanks!()), [], |r| r.get(0))
            .unwrap();
        // Assert
        assert_eq!(sqlite, all);
    }

    #[test]
    fn a_search_of_many_terms_is_not_too_deep_for_sqlite() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        add_text(&s, "a long text");
        let filter = Filter { kind: Some(KindFilter::Text), app: None };
        // Act
        let found = s.list(&"long ".repeat(600), &filter, 100, 0);
        // Assert
        assert_eq!(texts(&found.unwrap()), ["a long text"]);
    }

    #[test]
    fn an_app_is_matched_by_id_and_by_name_only_for_items_without_one() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        let add = |text: &str, source: Option<SourceApp>| {
            s.add(NewContent::Text(text), source.as_ref()).unwrap();
        };
        add("old", Some(app("Terminal", None)));
        add("english", Some(app("Terminal", Some("com.apple.Terminal"))));
        add("localized", Some(app("ターミナル", Some("com.apple.Terminal"))));
        add("namesake", Some(app("Terminal", Some("org.example.terminal"))));
        add("other", Some(app("Notes", None)));
        add("unknown", None);
        let list = |f: Filter| texts(&s.list("", &f, 100, 0).unwrap());
        // Act / Assert
        assert_eq!(
            list(by_app("Terminal", Some("com.apple.Terminal"))),
            ["localized", "english", "old"]
        );
        assert_eq!(list(by_app("Terminal", None)), ["old"]);
        assert_eq!(list(by_app("Notes", None)), ["other"]);
        assert!(list(by_app("Nope", Some("com.example.nope"))).is_empty());
    }

    #[test]
    fn filters_and_search_terms_are_combined_before_paging() {
        // Arrange: every third item is a link from Safari; a pinned one is among them
        let s = Store::open_in_memory().unwrap();
        let safari = app("Safari", Some("com.apple.Safari"));
        let notes = app("Notes", Some("com.apple.Notes"));
        for i in 0..30 {
            let (text, source) = match i % 3 {
                0 => (format!("https://example.com/page{i}"), &safari),
                1 => (format!("page{i}"), &safari),
                _ => (format!("https://example.com/page{i}"), &notes),
            };
            s.add(NewContent::Text(&text), Some(source)).unwrap();
        }
        let filter = Filter { kind: Some(KindFilter::Link), app: Some(safari) };
        let all = s.list("", &filter, 100, 0).unwrap();
        s.set_pinned(all.last().unwrap().id, true).unwrap();
        // Act
        let first = s.list("example page", &filter, 4, 0).unwrap();
        let second = s.list("example page", &filter, 4, 4).unwrap();
        let third = s.list("example page", &filter, 4, 8).unwrap();
        // Assert
        let paged: Vec<String> = [first, second, third].iter().flat_map(|p| texts(p)).collect();
        let mut expected = vec!["https://example.com/page0".to_string()];
        expected.extend((1..10).rev().map(|i| format!("https://example.com/page{}", i * 3)));
        assert_eq!(paged, expected);
        assert_eq!(texts(&s.list("page27", &filter, 100, 0).unwrap()), ["https://example.com/page27"]);
    }

    #[test]
    fn the_filter_is_read_as_the_panel_sends_it() {
        let f: Filter =
            serde_json::from_str(r#"{"kind":"link","app":{"name":"Safari","id":"com.apple.Safari"}}"#).unwrap();
        assert_eq!(f.kind, Some(KindFilter::Link));
        assert_eq!(f.app, Some(app("Safari", Some("com.apple.Safari"))));
        let none: Filter = serde_json::from_str(r#"{"kind":null,"app":null}"#).unwrap();
        assert!(none.kind.is_none() && none.app.is_none());
        let old: Filter = serde_json::from_str(r#"{"kind":null,"app":{"name":"Notes","id":null}}"#).unwrap();
        assert_eq!(old.app, Some(app("Notes", None)));
    }
}
