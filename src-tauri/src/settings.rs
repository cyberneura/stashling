//! The Settings window's form and how it is written back to `config.yaml`.
//!
//! The file is edited line by line: only the keys whose value changed are rewritten, so
//! hand-written comments, blank lines and the keys the form does not cover (`api_key`,
//! `config_override_command`, unknown keys) stay as they are. The `commands:` and `ignored_apps:`
//! lists are written anew when they change; only comments after its last entry are kept. The result is parsed
//! again: it must give exactly the form and leave every other key as it was; otherwise nothing
//! is written (a layout this editor does not understand, such as a block scalar, is never
//! corrupted).

use crate::config::{self, Config, UserCommand};
use crate::source_app::IgnoredApp;
use serde::{Deserialize, Serialize};
use tauri_plugin_global_shortcut::Shortcut;

pub const PROVIDERS: [&str; 2] = ["openai", "anthropic"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsForm {
    pub hotkey: String,
    pub max_items: i64,
    pub keep_days: i64,
    pub ignored_apps: Vec<IgnoredApp>,
    pub ocr_copy_enabled: bool,
    pub ocr_copy_hotkey: String,
    pub type_delay_seconds: u64,
    pub type_interval_ms: u64,
    pub revolver_next_hotkey: String,
    pub revolver_prev_hotkey: String,
    pub ai_provider: String,
    /// Empty: the provider's default model.
    pub ai_model: String,
    /// Empty: `auto`.
    pub ai_translate_to: String,
    pub commands: Vec<UserCommand>,
}

impl SettingsForm {
    pub fn from_config(c: &Config) -> Self {
        Self {
            hotkey: c.hotkey.clone(),
            max_items: c.max_items,
            keep_days: c.keep_days.max(0),
            ignored_apps: c.ignored_apps.clone(),
            ocr_copy_enabled: c.ocr_copy_enabled,
            ocr_copy_hotkey: c.ocr_copy_hotkey.clone(),
            type_delay_seconds: c.type_delay_seconds,
            type_interval_ms: c.type_interval_ms,
            revolver_next_hotkey: c.revolver_next_hotkey.clone(),
            revolver_prev_hotkey: c.revolver_prev_hotkey.clone(),
            ai_provider: c.ai.provider.clone().unwrap_or_else(|| PROVIDERS[0].into()),
            ai_model: c.ai.model.clone().unwrap_or_default(),
            ai_translate_to: c.ai.translate_to.clone().unwrap_or_default(),
            commands: c.commands.clone(),
        }
    }

    /// Reasons the form cannot be saved, for the user to fix.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut keys: Vec<(&str, Shortcut)> = Vec::new();
        let mut hotkey = |label: &'static str, spec: &str, used: bool| match spec.parse::<Shortcut>() {
            Ok(sc) => {
                if used {
                    if let Some((other, _)) = keys.iter().find(|(_, k)| *k == sc) {
                        out.push(format!("{label} is the same as {other}"));
                    }
                    keys.push((label, sc));
                }
            }
            Err(_) => out.push(format!("{label}: \"{spec}\" is not a hotkey")),
        };
        hotkey("History hotkey", &self.hotkey, true);
        hotkey("OCR copy hotkey", &self.ocr_copy_hotkey, self.ocr_copy_enabled);
        hotkey("Revolver next", &self.revolver_next_hotkey, true);
        hotkey("Revolver previous", &self.revolver_prev_hotkey, true);
        for (label, spec) in [
            ("History hotkey", &self.hotkey),
            ("OCR copy hotkey", &self.ocr_copy_hotkey),
            ("Revolver next", &self.revolver_next_hotkey),
            ("Revolver previous", &self.revolver_prev_hotkey),
        ] {
            if needs_modifier(spec) {
                out.push(format!("{label} needs a modifier key (⌃ ⌥ ⇧ ⌘)"));
            }
        }
        if self.max_items < 1 {
            out.push("Items to keep must be at least 1".into());
        }
        if self.keep_days < 0 {
            out.push("Days to keep the history must be 0 (forever) or more".into());
        }
        if self.type_delay_seconds < 1 {
            out.push("Type countdown must be at least 1 second".into());
        }
        if self.type_interval_ms < 10 {
            out.push("Type interval must be at least 10 ms".into());
        }
        if !PROVIDERS.contains(&self.ai_provider.as_str()) {
            out.push(format!("Unknown AI provider \"{}\"", self.ai_provider));
        }
        if self.ignored_apps.iter().any(|a| a.name.trim().is_empty()) {
            out.push("An app whose copies are not recorded needs a name".into());
        }
        for (i, c) in self.commands.iter().enumerate() {
            if c.name.trim().is_empty() || c.command.trim().is_empty() {
                out.push(format!("Command {} needs a name and a command", i + 1));
            }
        }
        out
    }
}

/// A global hotkey on a plain typing key would swallow that key in every app. Function keys
/// alone are fine.
fn needs_modifier(spec: &str) -> bool {
    let Ok(sc) = spec.parse::<Shortcut>() else {
        return false;
    };
    let function_key = format!("{:?}", sc.key)
        .strip_prefix('F')
        .is_some_and(|n| n.parse::<u8>().is_ok());
    sc.mods.is_empty() && !function_key
}

const LAYOUT_ERROR: &str =
    "config.yaml is written in a way the Settings window cannot edit. Change it in config.yaml instead.";

/// `source` with the keys that differ from `form` rewritten. An empty file starts from the defaults.
pub fn apply(source: &str, form: &SettingsForm) -> Result<String, String> {
    let defaults = config::default_config();
    let base = if source.trim().is_empty() { defaults.as_str() } else { source };
    let old = SettingsForm::from_config(&config::parse(base)?);
    let mut lines: Vec<String> = base.lines().map(str::to_string).collect();

    let top: [(&str, String, String); 9] = [
        ("hotkey", scalar(&old.hotkey), scalar(&form.hotkey)),
        ("max_items", old.max_items.to_string(), form.max_items.to_string()),
        ("keep_days", old.keep_days.to_string(), form.keep_days.to_string()),
        ("ocr_copy_enabled", old.ocr_copy_enabled.to_string(), form.ocr_copy_enabled.to_string()),
        ("ocr_copy_hotkey", scalar(&old.ocr_copy_hotkey), scalar(&form.ocr_copy_hotkey)),
        ("type_delay_seconds", old.type_delay_seconds.to_string(), form.type_delay_seconds.to_string()),
        ("type_interval_ms", old.type_interval_ms.to_string(), form.type_interval_ms.to_string()),
        ("revolver_next_hotkey", scalar(&old.revolver_next_hotkey), scalar(&form.revolver_next_hotkey)),
        ("revolver_prev_hotkey", scalar(&old.revolver_prev_hotkey), scalar(&form.revolver_prev_hotkey)),
    ];
    for (key, before, after) in top {
        if before != after {
            set_top(&mut lines, key, &after);
        }
    }
    let ai: [(&str, &str, &str); 3] = [
        ("provider", &old.ai_provider, &form.ai_provider),
        ("model", &old.ai_model, &form.ai_model),
        ("translate_to", &old.ai_translate_to, &form.ai_translate_to),
    ];
    // Removals last: removing the only key also removes `ai:`, which would move the block.
    let (sets, removals): (Vec<_>, Vec<_>) = ai.into_iter().partition(|(_, _, after)| !after.is_empty());
    for (key, before, after) in sets.into_iter().chain(removals) {
        if before != after {
            set_nested(&mut lines, "ai", key, (!after.is_empty()).then(|| scalar(after)).as_deref());
        }
    }
    if old.commands != form.commands {
        set_list(&mut lines, "commands", &form.commands);
    }
    if old.ignored_apps != form.ignored_apps {
        set_list(&mut lines, "ignored_apps", &form.ignored_apps);
    }

    let mut out = lines.join("\n");
    out.push('\n');
    let same_form = config::parse(&out).is_ok_and(|c| SettingsForm::from_config(&c) == *form);
    let same_rest = matches!((untouched(base), untouched(&out)), (Some(a), Some(b)) if a == b);
    if same_form && same_rest {
        Ok(out)
    } else {
        Err(LAYOUT_ERROR.into())
    }
}

/// The document without the keys the form covers, so that an edit which leaked into another
/// key (`api_key` taken from the lines of a removed block scalar, for example) is caught.
fn untouched(text: &str) -> Option<serde_yaml::Value> {
    use serde_yaml::Value;
    let mut doc: Value = serde_yaml::from_str(text).ok()?;
    if doc.is_null() {
        doc = Value::Mapping(Default::default());
    }
    let map = doc.as_mapping_mut()?;
    for key in [
        "hotkey",
        "max_items",
        "keep_days",
        "ignored_apps",
        "ocr_copy_enabled",
        "ocr_copy_hotkey",
        "type_delay_seconds",
        "type_interval_ms",
        "revolver_next_hotkey",
        "revolver_prev_hotkey",
        "commands",
    ] {
        map.remove(key);
    }
    if let Some(ai) = map.get_mut("ai") {
        if let Some(ai_map) = ai.as_mapping_mut() {
            for key in ["provider", "model", "translate_to"] {
                ai_map.remove(key);
            }
        }
        if ai.is_null() || ai.as_mapping().is_some_and(|m| m.is_empty()) {
            map.remove("ai");
        }
    }
    Some(doc)
}

/// A YAML scalar for `s`, quoted only when plain text would be read as something else.
fn scalar(s: &str) -> String {
    serde_yaml::to_string(s)
        .map(|t| t.trim_end_matches('\n').to_string())
        .unwrap_or_else(|_| format!("{s:?}"))
}

/// The line starts `key:` with nothing (or only space) between the key and the colon's space.
fn key_of(line: &str) -> Option<&str> {
    let (key, rest) = line.split_once(':')?;
    (rest.is_empty() || rest.starts_with([' ', '\t'])).then_some(key)
}

/// Byte offset of the ` #` comment after a value (the text after `key:`), if any. Only a value
/// that starts with a quote is quoted (`O'Reilly` is plain), and `\"` does not end a
/// double-quoted one.
fn comment_start(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    let first = bytes.iter().position(|b| !b.is_ascii_whitespace())?;
    let mut i = first;
    if let q @ (b'"' | b'\'') = bytes[first] {
        i += 1;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' if q == b'"' => i += 2,
                b'\'' if q == b'\'' && bytes.get(i + 1) == Some(&b'\'') => i += 2,
                b if b == q => break,
                _ => i += 1,
            }
        }
        i += 1;
    }
    (i.min(bytes.len())..bytes.len()).find(|&j| bytes[j] == b'#' && j > 0 && bytes[j - 1].is_ascii_whitespace())
}

/// `prefix` + `value`, keeping a trailing comment of `old_line` in its column when it fits.
fn rewrite(old_line: &str, prefix: &str, value: &str) -> String {
    let rest = &old_line[prefix.len()..];
    let mut out = if value.is_empty() { prefix.to_string() } else { format!("{prefix} {value}") };
    if let Some(at) = comment_start(rest) {
        let column = prefix.len() + at;
        let pad = column.saturating_sub(out.len()).max(1);
        out.push_str(&" ".repeat(pad));
        out.push_str(&rest[at..]);
    }
    out
}

fn is_top_level(line: &str) -> bool {
    !line.is_empty() && !line.starts_with([' ', '\t', '#'])
}

fn set_top(lines: &mut Vec<String>, key: &str, value: &str) {
    match lines.iter().position(|l| is_top_level(l) && key_of(l) == Some(key)) {
        Some(i) => lines[i] = rewrite(&lines[i], &format!("{key}:"), value),
        None => lines.push(format!("{key}: {value}")),
    }
}

/// Index of `key:` at the top level and the end (exclusive) of the lines that belong to it:
/// indented lines and blank lines, but not trailing blank lines before the next section.
fn block(lines: &[String], key: &str) -> Option<(usize, usize)> {
    let start = lines.iter().position(|l| is_top_level(l) && key_of(l) == Some(key))?;
    let mut end = start + 1;
    let mut last = start + 1;
    while end < lines.len() {
        let l = &lines[end];
        if l.trim().is_empty() {
            end += 1;
            continue;
        }
        if !l.starts_with([' ', '\t']) && !l.starts_with("- ") {
            break;
        }
        end += 1;
        last = end;
    }
    Some((start, last))
}

/// Sets (or with None removes) `parent.key` in an indented block under `parent:`.
fn set_nested(lines: &mut Vec<String>, parent: &str, key: &str, value: Option<&str>) {
    let Some((start, end)) = block(lines, parent) else {
        if let Some(v) = value {
            lines.push(format!("{parent}:"));
            lines.push(format!("  {key}: {v}"));
        }
        return;
    };
    let found = (start + 1..end).find(|&i| {
        let l = &lines[i];
        let trimmed = l.trim_start();
        !trimmed.starts_with('#') && key_of(trimmed) == Some(key)
    });
    match (found, value) {
        (Some(i), Some(v)) => {
            let indent = lines[i].len() - lines[i].trim_start().len();
            let prefix = format!("{}{key}:", &lines[i][..indent]);
            lines[i] = rewrite(&lines[i], &prefix, v);
        }
        (Some(i), None) => {
            lines.remove(i);
            // A bare `parent:` reads as null, which does not parse as a table.
            let remaining = start + 1..end - 1;
            if remaining.clone().all(|j| lines[j].trim().is_empty()) {
                lines.remove(start);
            } else if remaining.clone().all(|j| matches!(lines[j].trim_start().chars().next(), None | Some('#'))) {
                lines[start] = rewrite(&lines[start], &format!("{parent}:"), "{}");
            }
        }
        (None, Some(v)) => {
            let indent = (start + 1..end)
                .map(|i| &lines[i])
                .find(|l| !l.trim().is_empty())
                .map_or(2, |l| l.len() - l.trim_start().len());
            lines.insert(end, format!("{}{key}: {v}", " ".repeat(indent)));
        }
        (None, None) => {}
    }
}

/// Replaces the block of a top-level list. The header's comment and the comment lines after the last
/// entry (commented-out examples) are kept; comments between entries are dropped with them.
fn set_list<T: Serialize>(lines: &mut Vec<String>, key: &str, entries: &[T]) {
    let found = block(lines, key);
    let header = |value: &str| match found {
        Some((start, _)) => rewrite(&lines[start], &format!("{key}:"), value),
        None => format!("{key}: {value}").trim_end().to_string(),
    };
    let mut new = Vec::new();
    if entries.is_empty() {
        new.push(header("[]"));
    } else {
        new.push(header(""));
        let body = serde_yaml::to_string(entries).unwrap_or_default();
        new.extend(body.lines().map(|l| format!("  {l}")));
    }
    match found {
        Some((start, end)) => {
            let last_entry = (start + 1..end)
                .rev()
                .find(|&i| !matches!(lines[i].trim_start().chars().next(), None | Some('#')))
                .unwrap_or(start);
            new.extend(lines[last_entry + 1..end].iter().cloned());
            lines.splice(start..end, new);
        }
        None => lines.extend(new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_CONFIG;

    fn form_of(text: &str) -> SettingsForm {
        SettingsForm::from_config(&config::parse(text).unwrap())
    }

    #[test]
    fn unchanged_form_leaves_the_text_as_it_was() {
        // Arrange
        let form = form_of(DEFAULT_CONFIG);
        // Act
        let out = apply(DEFAULT_CONFIG, &form).unwrap();
        // Assert
        assert_eq!(out, DEFAULT_CONFIG);
    }

    #[test]
    fn changing_one_key_rewrites_only_that_line_and_keeps_its_comment_column() {
        // Arrange
        let mut form = form_of(DEFAULT_CONFIG);
        form.ai_model = "claude-haiku-4-5".into();
        form.hotkey = "Control+Alt+V".into();
        // Act
        let out = apply(DEFAULT_CONFIG, &form).unwrap();
        // Assert
        let changed: Vec<(&str, &str)> = DEFAULT_CONFIG
            .lines()
            .zip(out.lines())
            .filter(|(a, b)| a != b)
            .collect();
        assert_eq!(
            changed,
            vec![
                ("hotkey: Alt+Command+V", "hotkey: Control+Alt+V"),
                (
                    "  model: gpt-6-luna         # e.g. claude-haiku-4-5 for anthropic",
                    "  model: claude-haiku-4-5   # e.g. claude-haiku-4-5 for anthropic"
                ),
            ]
        );
        assert_eq!(out.lines().count(), DEFAULT_CONFIG.lines().count());
    }

    #[test]
    fn keys_the_form_does_not_cover_survive() {
        // Arrange
        let text = "hotkey: Alt+Command+V\nai:\n  api_key: sk-secret\n  provider: openai\nconfig_override_command: op read x\nbeckwell_path: /usr/local/bin/beckwell\n";
        let mut form = form_of(text);
        form.ai_provider = "anthropic".into();
        // Act
        let out = apply(text, &form).unwrap();
        // Assert
        assert_eq!(
            out,
            "hotkey: Alt+Command+V\nai:\n  api_key: sk-secret\n  provider: anthropic\nconfig_override_command: op read x\nbeckwell_path: /usr/local/bin/beckwell\n"
        );
    }

    #[test]
    fn missing_keys_are_added_and_an_emptied_ai_key_is_removed() {
        // Arrange
        let text = "ai:\n  model: m1\n# trailing comment\n";
        let mut form = form_of(text);
        form.ocr_copy_enabled = true;
        form.ai_model = String::new();
        form.ai_translate_to = "English".into();
        // Act
        let out = apply(text, &form).unwrap();
        // Assert
        assert_eq!(
            out,
            "ai:\n  translate_to: English\n# trailing comment\nocr_copy_enabled: true\n"
        );
    }

    #[test]
    fn removing_the_last_ai_key_removes_the_ai_line() {
        // Arrange
        let text = "ai:\n  model: m1\nmax_items: 5\n";
        let mut form = form_of(text);
        form.ai_model = String::new();
        // Act
        let out = apply(text, &form).unwrap();
        // Assert
        assert_eq!(out, "max_items: 5\n");
    }

    #[test]
    fn commands_block_is_replaced_up_to_the_next_section_and_quotes_what_needs_it() {
        // Arrange
        let text = "commands:\n  - name: Word count\n    command: wc\n  # - name: Open URL\n\n# AI features\nmax_items: 5\n";
        let mut form = form_of(text);
        form.commands = vec![
            UserCommand { name: "Copy".into(), command: "printf %s \"$1\" | pbcopy".into() },
            UserCommand { name: "yes".into(), command: "open".into() },
        ];
        // Act
        let out = apply(text, &form).unwrap();
        // Assert
        assert!(out.starts_with("commands:\n  - name: Copy\n"), "{out}");
        assert!(out.ends_with("\n  # - name: Open URL\n\n# AI features\nmax_items: 5\n"), "{out}");
        assert_eq!(form_of(&out).commands, form.commands);
    }

    #[test]
    fn ignored_apps_are_written_and_removed_without_touching_the_rest() {
        // Arrange
        let mut form = form_of(DEFAULT_CONFIG);
        form.ignored_apps = vec![
            IgnoredApp { name: "Terminal".into(), id: Some("com.apple.Terminal".into()) },
            IgnoredApp { name: "yes".into(), id: None },
        ];
        // Act
        let out = apply(DEFAULT_CONFIG, &form).unwrap();
        let old_file = "hotkey: Alt+Command+V # mine\n";
        let added_to_old_file = apply(old_file, &{
            let mut f = form_of(old_file);
            f.ignored_apps = form.ignored_apps[..1].to_vec();
            f
        });
        form.ignored_apps.clear();
        let back = apply(&out, &form).unwrap();
        // Assert
        assert!(
            out.contains("\nignored_apps:\n  - name: Terminal\n    id: com.apple.Terminal\n  - name: yes\n\n# Commands"),
            "{out}"
        );
        assert_eq!(back, DEFAULT_CONFIG);
        assert_eq!(
            added_to_old_file.unwrap(),
            "hotkey: Alt+Command+V # mine\nignored_apps:\n  - name: Terminal\n    id: com.apple.Terminal\n"
        );
    }

    #[test]
    fn emptying_the_commands_writes_an_empty_list() {
        // Arrange
        let mut form = form_of(DEFAULT_CONFIG);
        form.commands.clear();
        // Act
        let out = apply(DEFAULT_CONFIG, &form).unwrap();
        // Assert
        assert!(out.contains("\ncommands: []\n  # - name: Open URL\n"), "{out}");
        assert!(out.contains("# AI features"));
    }

    #[test]
    fn commands_header_comment_is_kept() {
        // Arrange
        let text = "commands:   # run with $1\n  - name: A\n    command: a\n";
        let mut form = form_of(text);
        form.commands[0].name = "B".into();
        // Act
        let out = apply(text, &form).unwrap();
        // Assert
        assert!(out.starts_with("commands:   # run with $1\n  - name: B\n"), "{out}");
    }

    #[test]
    fn removed_block_scalar_that_would_leak_into_another_key_is_refused() {
        // Arrange
        let text = "ai:\n  model: |-\n    api_key: placeholder\n";
        let mut form = form_of(text);
        form.ai_model.clear();
        // Act / Assert
        assert_eq!(apply(text, &form), Err(LAYOUT_ERROR.to_string()));
    }

    #[test]
    fn removing_the_last_ai_key_beside_comments_writes_an_empty_table() {
        // Arrange
        let text = "ai:   # AI\n  model: m\n  # api_key: sk-...\nmax_items: 5\n";
        let mut form = form_of(text);
        form.ai_model.clear();
        // Act
        let out = apply(text, &form).unwrap();
        // Assert
        assert_eq!(out, "ai: {} # AI\n  # api_key: sk-...\nmax_items: 5\n");
    }

    #[test]
    fn plain_value_with_an_apostrophe_keeps_its_comment() {
        // Arrange
        let text = "ai:\n  model: O'Reilly # keep\n  translate_to: \"a \\\" #b\" # also\n";
        let mut form = form_of(text);
        form.ai_model = "m".into();
        form.ai_translate_to = "ja".into();
        // Act
        let out = apply(text, &form).unwrap();
        // Assert
        assert!(out.contains("  model: m        # keep\n"), "{out}");
        assert!(out.contains("  translate_to: ja        # also\n"), "{out}");
    }

    #[test]
    fn plain_key_without_a_modifier_is_a_problem_but_a_function_key_is_not() {
        // Arrange
        let mut form = form_of(DEFAULT_CONFIG);
        form.revolver_next_hotkey = "F5".into();
        form.revolver_prev_hotkey = "A".into();
        // Act
        let problems = form.problems();
        // Assert
        assert_eq!(problems, vec!["Revolver previous needs a modifier key (⌃ ⌥ ⇧ ⌘)".to_string()]);
    }

    #[test]
    fn empty_file_starts_from_the_defaults() {
        // Arrange
        let mut form = form_of(DEFAULT_CONFIG);
        form.max_items = 10;
        // Act
        let out = apply("", &form).unwrap();
        // Assert
        assert!(out.contains("# Stashling configuration"));
        assert!(out.contains("\nmax_items: 10\n"));
    }

    #[test]
    fn layout_it_cannot_edit_is_refused_instead_of_written() {
        // Arrange
        let text = "hotkey: >-\n  Alt+Command+V\n";
        let mut form = form_of(text);
        form.hotkey = "Control+Alt+V".into();
        // Act
        let r = apply(text, &form);
        // Assert
        assert_eq!(r.unwrap_err(), LAYOUT_ERROR);
    }

    #[test]
    fn hash_inside_quotes_is_not_a_comment() {
        // Arrange
        let text = "ocr_copy_hotkey: \"Shift+Command+3\" # not this\nai:\n  model: \"a # b\"\n";
        let mut form = form_of(text);
        form.ocr_copy_hotkey = "Shift+Command+2".into();
        // Act
        let out = apply(text, &form).unwrap();
        // Assert
        assert!(out.starts_with("ocr_copy_hotkey: Shift+Command+2   # not this\n"), "{out}");
        assert!(out.contains("model: \"a # b\""));
    }

    #[test]
    fn problems_report_bad_and_duplicate_hotkeys_and_ranges() {
        // Arrange
        let mut form = form_of(DEFAULT_CONFIG);
        form.ocr_copy_enabled = true;
        form.ocr_copy_hotkey = form.hotkey.clone();
        form.revolver_next_hotkey = "Command+Nope".into();
        form.type_interval_ms = 5;
        form.ai_provider = "gemini".into();
        form.commands.push(UserCommand { name: " ".into(), command: "x".into() });
        // Act
        let problems = form.problems();
        // Assert
        assert_eq!(
            problems,
            vec![
                "OCR copy hotkey is the same as History hotkey".to_string(),
                "Revolver next: \"Command+Nope\" is not a hotkey".into(),
                "Type interval must be at least 10 ms".into(),
                "Unknown AI provider \"gemini\"".into(),
                "Command 2 needs a name and a command".into(),
            ]
        );
    }

    #[test]
    fn disabled_ocr_hotkey_may_repeat_another_key() {
        // Arrange
        let mut form = form_of(DEFAULT_CONFIG);
        form.ocr_copy_hotkey = form.hotkey.clone();
        // Act / Assert
        assert!(form.problems().is_empty());
    }
}
