use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::Serialize;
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
}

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
    "id, kind, text, image_path, width, height, source_app, created_at, updated_at";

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

    /// Adds content at the top. An identical existing item is moved to the
    /// top instead of being duplicated; returns `(item, was_new)`.
    pub fn add(
        &self,
        content: NewContent,
        source_app: Option<&str>,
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
            self.conn.execute(
                "UPDATE items SET sort_key = ?1, updated_at = ?2 WHERE id = ?3",
                params![key, now, id],
            )?;
            return Ok((self.get(id)?.expect("row exists"), false));
        }
        self.conn.execute(
            "INSERT INTO items (kind, text, image_path, width, height, hash, sort_key, source_app, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
            params![kind, text, image_path, width, height, hash, key, source_app, now],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok((self.get(id)?.expect("row exists"), true))
    }

    /// Inserts texts at the top keeping their order (texts[0] ends up first).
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

    pub fn list(&self, query: &str, limit: i64, offset: i64) -> rusqlite::Result<Vec<Item>> {
        let q = query.trim();
        if q.is_empty() {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT {SELECT_COLS} FROM items ORDER BY sort_key DESC LIMIT ?1 OFFSET ?2"
            ))?;
            let rows = stmt.query_map(params![limit, offset], row_to_item)?;
            return rows.collect();
        }
        // Every whitespace-separated term must match (AND search).
        let terms: Vec<String> = q
            .split_whitespace()
            .map(|t| format!("%{}%", escape_like(t)))
            .collect();
        let cond = (0..terms.len())
            .map(|i| format!("text LIKE ?{} ESCAPE '\\'", i + 3))
            .collect::<Vec<_>>()
            .join(" AND ");
        let sql = format!(
            "SELECT {SELECT_COLS} FROM items WHERE kind = 'text' AND {cond}
             ORDER BY sort_key DESC LIMIT ?1 OFFSET ?2"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut values: Vec<rusqlite::types::Value> = vec![limit.into(), offset.into()];
        values.extend(terms.into_iter().map(rusqlite::types::Value::from));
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

    /// Moves `id` so it sits directly below `above_id` (or at the very top
    /// when `above_id` is None), in display order (sort_key DESC).
    pub fn move_item(&self, id: i64, above_id: Option<i64>) -> rusqlite::Result<()> {
        let key_of = |iid: i64| -> rusqlite::Result<Option<f64>> {
            self.conn
                .query_row("SELECT sort_key FROM items WHERE id = ?1", [iid], |r| {
                    r.get(0)
                })
                .optional()
        };
        let new_key = match above_id {
            None => self.top_key()? + 1.0,
            Some(above) => {
                let Some(above_key) = key_of(above)? else {
                    return Ok(());
                };
                let below_key: Option<f64> = self
                    .conn
                    .query_row(
                        "SELECT sort_key FROM items WHERE sort_key < ?1 AND id != ?2
                         ORDER BY sort_key DESC LIMIT 1",
                        params![above_key, id],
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
        self.conn.execute(
            "UPDATE items SET sort_key = ?1 WHERE id = ?2",
            params![new_key, id],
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

    /// Keeps the newest `max_items` rows; returns image paths of removed rows.
    pub fn prune(&self, max_items: i64) -> rusqlite::Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, image_path FROM items ORDER BY sort_key DESC LIMIT -1 OFFSET ?1",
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
        let items = s.list("", 10, 0).unwrap();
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
        assert_eq!(texts(&s.list("", 10, 0).unwrap()), vec!["a", "b"]);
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
        let both = s.list("hello world", 10, 0).unwrap();
        let percent = s.list("100%", 10, 0).unwrap();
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
        assert_eq!(texts(&s.list("", 10, 0).unwrap()), vec!["b", "a", "c"]);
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
        assert_eq!(texts(&s.list("", 10, 0).unwrap()), vec!["a", "b", "c"]);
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
        let list = texts(&s.list("", 200, 0).unwrap());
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
        assert_eq!(texts(&s.list("", 10, 0).unwrap()), vec!["c"]);
    }

    #[test]
    fn add_many_at_top_keeps_given_order() {
        // Arrange
        let s = Store::open_in_memory().unwrap();
        add_text(&s, "old");
        // Act
        s.add_many_at_top(&["1".into(), "2".into(), "3".into()]).unwrap();
        // Assert
        assert_eq!(texts(&s.list("", 10, 0).unwrap()), vec!["1", "2", "3", "old"]);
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
        assert_eq!(texts(&s.list("", 10, 0).unwrap()), vec!["c", "b"]);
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
}
