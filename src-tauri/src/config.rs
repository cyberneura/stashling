//! `~/.config/stashling/config.yaml`.
//!
//! `config_override_command` (e.g. `op read "op://..."`) prints YAML that is merged
//! over the file. It is run lazily, only when an AI feature first needs a key, so
//! that starting the app never triggers a 1Password prompt.

use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::path::{Path, PathBuf};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const DEFAULT_CONFIG: &str = r#"# Stashling configuration. After editing it by hand, press Reload in Settings > General.

# Global hotkey that shows the history.
hotkey: Alt+Command+V

# Hotkeys used only while the revolver is running.
revolver_next_hotkey: Command+B
revolver_prev_hotkey: Command+Shift+B

# OCR copy: the hotkey lets you select an area of the screen and copies the text in it.
# Needs the Screen Recording permission.
ocr_copy_enabled: false
ocr_copy_hotkey: Shift+Command+2

# "Type" action: seconds to wait before typing (time to focus the target window),
# and milliseconds per character. Slow links such as VNC may need a larger interval.
type_delay_seconds: 3
type_interval_ms: 100

# Oldest items beyond this count are deleted.
max_items: 2000

# Commands offered from the "Run command" action. The item text is passed as $1.
# If the command does not contain $1, ` "$1"` is appended.
commands:
  - name: Word count
    command: printf %s "$1" | wc
  # - name: Open URL
  #   command: open

# AI features (smart join, translate) send the item to this provider.
ai:
  provider: openai          # openai | anthropic
  model: gpt-6-luna         # e.g. claude-haiku-4-5 for anthropic
  # api_key: sk-...         # or set OPENAI_API_KEY / ANTHROPIC_API_KEY,
                            # or provide it through config_override_command
  translate_to: auto        # auto = Japanese <-> English

# YAML printed by this command is merged over this file (run on first AI use).
# config_override_command: op read "op://development/stashling/config-yaml"
"#;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UserCommand {
    pub name: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct AiConfig {
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(skip_serializing)]
    pub api_key: Option<String>,
    pub translate_to: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub hotkey: String,
    pub revolver_next_hotkey: String,
    pub revolver_prev_hotkey: String,
    pub ocr_copy_enabled: bool,
    pub ocr_copy_hotkey: String,
    pub max_items: i64,
    pub type_delay_seconds: u64,
    pub type_interval_ms: u64,
    pub commands: Vec<UserCommand>,
    pub ai: AiConfig,
    #[serde(skip_serializing)]
    pub config_override_command: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "Alt+Command+V".into(),
            revolver_next_hotkey: "Command+B".into(),
            revolver_prev_hotkey: "Command+Shift+B".into(),
            ocr_copy_enabled: false,
            ocr_copy_hotkey: "Shift+Command+2".into(),
            max_items: 2000,
            type_delay_seconds: 3,
            type_interval_ms: 100,
            commands: Vec::new(),
            ai: AiConfig::default(),
            config_override_command: None,
        }
    }
}

pub fn config_dir() -> PathBuf {
    std::env::home_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(".config/stashling")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.yaml")
}

/// Creates the file with defaults when missing.
pub fn ensure_file(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, DEFAULT_CONFIG)?;
    }
    Ok(())
}

/// Replaces the file through a temporary file and rename, so a crash never leaves half a
/// config. A symlinked config (dotfiles) is written where the link points, keeping the link.
/// The file may hold an API key, so the temporary file starts owner-only and then takes the
/// original file's mode (a new file stays owner-only).
pub fn write(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mode = std::fs::metadata(&target).map_or(0o600, |m| m.permissions().mode() & 0o777);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let tmp = target.with_extension(format!("yaml.{}-{nanos}.tmp", std::process::id()));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
            f.set_permissions(std::fs::Permissions::from_mode(mode))
        })
        .and_then(|()| std::fs::rename(&tmp, &target));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Cannot write {}: {e}", target.display())
    })
}

/// The file's text; a missing file reads as empty. Other failures (permissions, not UTF-8)
/// are errors, so that a file that could not be read is never taken for an empty one.
pub fn read(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("Cannot read {}: {e}", path.display())),
    }
}

/// serde's messages quote the offending value, which can be an API key, and these errors are
/// shown in windows; keep only where the problem is.
fn yaml_error(source: &str, e: &serde_yaml::Error) -> String {
    match e.location() {
        Some(at) => format!("{source}: invalid value at line {}, column {}", at.line(), at.column()),
        None => format!("{source}: invalid YAML"),
    }
}

pub fn parse(text: &str) -> Result<Config, String> {
    if text.trim().is_empty() {
        return Ok(Config::default());
    }
    serde_yaml::from_str(text).map_err(|e| yaml_error("config.yaml", &e))
}

pub fn load(path: &Path) -> Result<Config, String> {
    parse(&read(path)?)
}

/// Deep-merges `over` into `base` (mappings merge, everything else replaces).
pub fn merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Mapping(b), Value::Mapping(o)) => {
            for (k, v) in o {
                match b.get_mut(&k) {
                    Some(existing) => merge(existing, v),
                    None => {
                        b.insert(k, v);
                    }
                }
            }
        }
        (b, o) => *b = o,
    }
}

/// Long enough for a 1Password approval prompt.
const OVERRIDE_TIMEOUT: Duration = Duration::from_secs(120);

/// Runs `cmd` with zsh and returns stdout. stderr is not returned because
/// secret managers may print sensitive details there.
fn run_with_timeout(cmd: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    let mut child = Command::new("/bin/zsh")
        .arg("-lc")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("config_override_command: {e}"))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    // Read in a thread so a large output cannot fill the pipe and stall the child.
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "config_override_command timed out after {} s",
                timeout.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let out = reader.join().unwrap_or_default();
    if !status.success() {
        return Err(format!(
            "config_override_command failed (exit {})",
            status.code().map_or("signal".into(), |c| c.to_string())
        ));
    }
    Ok(out)
}

/// Loads the file and merges the override command's output.
pub fn load_with_override(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut doc: Value = if text.trim().is_empty() {
        Value::Mapping(Mapping::new())
    } else {
        serde_yaml::from_str(&text).map_err(|e| yaml_error("config.yaml", &e))?
    };
    let cmd = parse(&text)?.config_override_command;
    if let Some(cmd) = cmd.filter(|c| !c.trim().is_empty()) {
        let stdout = run_with_timeout(&cmd, OVERRIDE_TIMEOUT)?;
        // The output usually holds secrets; never echo it (or parse errors quoting it).
        let over: Value = serde_yaml::from_slice(&stdout)
            .map_err(|_| "config_override_command printed invalid YAML".to_string())?;
        merge(&mut doc, over);
    }
    serde_yaml::from_value(doc).map_err(|e| yaml_error("config", &e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_text_parses_with_example_command() {
        // Act
        let c = parse(DEFAULT_CONFIG).unwrap();
        // Assert
        assert_eq!(c.hotkey, "Alt+Command+V");
        assert_eq!(c, Config { commands: c.commands.clone(), ai: c.ai.clone(), ..Config::default() });
        assert_eq!(c.commands.len(), 1);
        assert_eq!(c.ai.provider.as_deref(), Some("openai"));
        assert_eq!(c.config_override_command, None);
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        // Act
        let c = parse("max_items: 10\n").unwrap();
        // Assert
        assert_eq!(c.max_items, 10);
        assert_eq!(c.hotkey, "Alt+Command+V");
        assert!(c.commands.is_empty());
    }

    #[test]
    fn override_command_output_is_returned_and_failure_hides_stderr() {
        // Act
        let ok = run_with_timeout("printf 'a: 1'", Duration::from_secs(5));
        let failed = run_with_timeout("echo secret-token >&2; exit 3", Duration::from_secs(5));
        // Assert
        assert_eq!(ok.unwrap(), b"a: 1");
        let msg = failed.unwrap_err();
        assert!(msg.contains("exit 3"));
        assert!(!msg.contains("secret-token"));
    }

    #[test]
    fn override_command_is_killed_after_timeout() {
        // Act
        let started = Instant::now();
        let r = run_with_timeout("sleep 5", Duration::from_millis(300));
        // Assert
        assert!(r.unwrap_err().contains("timed out"));
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn parse_errors_do_not_quote_the_value() {
        // Act
        let e = parse("ai:\n  api_key sk-secret-value\n").unwrap_err();
        // Assert
        assert!(!e.contains("sk-secret"), "{e}");
        assert!(e.contains("line"), "{e}");
    }

    #[test]
    fn write_keeps_an_owner_only_mode() {
        // Arrange
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("stashling-mode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.yaml");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        // Act
        write(&path, "new").unwrap();
        // Assert
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file left");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unreadable_file_is_an_error_and_missing_file_is_empty() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("stashling-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("utf16.yaml");
        std::fs::write(&bad, [0xff, 0xfe, 0x68, 0x00]).unwrap();
        // Act
        let missing = read(&dir.join("none.yaml"));
        let unreadable = read(&bad);
        // Assert
        assert_eq!(missing.unwrap(), "");
        assert!(unreadable.is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_replaces_the_file_behind_a_symlink_and_keeps_the_link() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("stashling-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("real.yaml");
        let link = dir.join("config.yaml");
        std::fs::write(&real, "old").unwrap();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        // Act
        write(&link, "new").unwrap();
        // Assert
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn merge_overrides_nested_keys_and_keeps_others() {
        // Arrange
        let mut base: Value =
            serde_yaml::from_str("ai:\n  provider: openai\n  model: m1\nmax_items: 5\n").unwrap();
        let over: Value = serde_yaml::from_str("ai:\n  api_key: secret\n  model: m2\n").unwrap();
        // Act
        merge(&mut base, over);
        let c: Config = serde_yaml::from_value(base).unwrap();
        // Assert
        assert_eq!(c.ai.provider.as_deref(), Some("openai"));
        assert_eq!(c.ai.model.as_deref(), Some("m2"));
        assert_eq!(c.ai.api_key.as_deref(), Some("secret"));
        assert_eq!(c.max_items, 5);
    }
}
