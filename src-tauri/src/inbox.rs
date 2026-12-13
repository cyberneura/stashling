//! Requests from the `stashling` CLI to the running app.
//!
//! The CLI writes one JSON file per request into `<app data>/inbox/` (written to a
//! temporary name, then renamed, so the app never reads half a file); the app's
//! watcher picks them up, acts on them and deletes them. A file left while the
//! app is not running is handled when it next starts.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Larger requests are refused (by the CLI) and skipped (by the app).
pub const MAX_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Add each entry to the history (the first entry ends up on top).
    Add,
    Revolver,
    Palette,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub action: Action,
    pub entries: Vec<Entry>,
}

impl Request {
    pub fn validate(&self) -> Result<(), String> {
        if self.entries.is_empty() {
            return Err("nothing to send".into());
        }
        if self.entries.len() > MAX_ENTRIES {
            return Err(format!("too many entries (max {MAX_ENTRIES})"));
        }
        if self.entries.iter().any(|e| e.text.is_empty()) {
            return Err("an entry has empty text".into());
        }
        Ok(())
    }
}

pub fn inbox_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("inbox")
}

/// Writes `request` atomically and returns the file's path.
pub fn write_request(data_dir: &Path, request: &Request) -> Result<PathBuf, String> {
    request.validate()?;
    let json = serde_json::to_vec(request).map_err(|e| e.to_string())?;
    if json.len() as u64 > MAX_BYTES {
        return Err(format!("request too large (max {} MB)", MAX_BYTES / 1024 / 1024));
    }
    let dir = inbox_dir(data_dir);
    create_private_dir(&dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let name = format!("{stamp:020}-{}", std::process::id());
    let tmp = dir.join(format!(".{name}.tmp"));
    let path = dir.join(format!("{name}.json"));
    write_private(&tmp, &json).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, &path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

/// The requests share the clipboard history's sensitivity: only the user may read them.
#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> Result<(), String> {
    // %APPDATA% is already readable only by the user (and administrators).
    fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::fs::PermissionsExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    // A directory made before (or by something else) keeps its mode otherwise.
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("cannot protect {}: {e}", dir.display()))
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(bytes)
}

/// Pending request files, oldest first.
pub fn pending(data_dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = fs::read_dir(inbox_dir(data_dir)) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = read
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    paths
}

/// Removes a handled (or unreadable) request so it is not handled again.
pub fn remove(path: &Path) {
    let _ = fs::remove_file(path);
}

/// Reads one request. Only regular files are read, and at most MAX_BYTES of
/// them: a FIFO or a huge file dropped in the inbox must not stall the watcher.
pub fn read_request(path: &Path) -> Result<Request, String> {
    use std::io::Read;
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.file_type().is_file() {
        return Err("not a regular file".into());
    }
    if meta.len() > MAX_BYTES {
        return Err("request too large".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("request too large".into());
    }
    let request: Request =
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid request: {e}"))?;
    request.validate()?;
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("stashling-inbox-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn take_requests(dir: &Path) -> Vec<Result<Request, String>> {
        pending(dir)
            .into_iter()
            .map(|p| {
                let r = read_request(&p);
                remove(&p);
                r
            })
            .collect()
    }

    fn request(action: Action, texts: &[&str]) -> Request {
        Request {
            action,
            entries: texts
                .iter()
                .map(|t| Entry { label: None, text: t.to_string() })
                .collect(),
        }
    }

    #[test]
    fn written_requests_are_taken_once_in_order() {
        // Arrange
        let dir = temp_dir("order");
        write_request(&dir, &request(Action::Add, &["first"])).unwrap();
        write_request(&dir, &request(Action::Palette, &["second"])).unwrap();
        // Act
        let taken = take_requests(&dir);
        let again = take_requests(&dir);
        // Assert
        let actions: Vec<Action> = taken.into_iter().map(|r| r.unwrap().action).collect();
        assert_eq!(actions, vec![Action::Add, Action::Palette]);
        assert!(again.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_files_are_reported_and_removed() {
        // Arrange
        let dir = temp_dir("broken");
        fs::create_dir_all(inbox_dir(&dir)).unwrap();
        fs::write(inbox_dir(&dir).join("0-1.json"), b"{not json").unwrap();
        fs::write(inbox_dir(&dir).join(".0-2.tmp"), b"partial").unwrap();
        // Act
        let taken = take_requests(&dir);
        // Assert: the half-written temp file is left alone
        assert_eq!(taken.len(), 1);
        assert!(taken[0].is_err());
        assert!(!inbox_dir(&dir).join("0-1.json").exists());
        assert!(inbox_dir(&dir).join(".0-2.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_or_oversized_requests_are_refused() {
        let dir = temp_dir("refuse");
        assert!(write_request(&dir, &request(Action::Add, &[])).is_err());
        assert!(write_request(&dir, &request(Action::Add, &[""])).is_err());
        let many: Vec<&str> = vec!["x"; MAX_ENTRIES + 1];
        assert!(write_request(&dir, &request(Action::Revolver, &many)).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn fifos_are_refused_without_blocking() {
        // Arrange
        let dir = temp_dir("fifo");
        fs::create_dir_all(inbox_dir(&dir)).unwrap();
        let fifo = inbox_dir(&dir).join("0-1.json");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        // Act
        let result = read_request(&fifo);
        // Assert
        assert_eq!(result.unwrap_err(), "not a regular file");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn requests_are_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        // Arrange: an inbox left with a looser mode by an earlier version
        let dir = temp_dir("perm");
        fs::create_dir_all(inbox_dir(&dir)).unwrap();
        fs::set_permissions(inbox_dir(&dir), fs::Permissions::from_mode(0o755)).unwrap();
        // Act
        let path = write_request(&dir, &request(Action::Add, &["secret"])).unwrap();
        // Assert
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&inbox_dir(&dir)), 0o700);
        assert_eq!(mode(&path), 0o600);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn labels_are_optional_in_json() {
        let r: Request = serde_json::from_str(
            r#"{"action":"palette","entries":[{"text":"a"},{"label":"B","text":"b"}]}"#,
        )
        .unwrap();
        assert_eq!(r.entries[0].label, None);
        assert_eq!(r.entries[1].label.as_deref(), Some("B"));
    }
}
