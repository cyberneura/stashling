//! Pure text transformations (no I/O). Ported reflow logic from
//! `~/home-files/rust/reflow-clipboard-text` so the local step works without AI.

/// Split into non-empty lines (trailing whitespace-only lines are dropped).
pub fn split_lines(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.to_string())
        .collect()
}

/// Split into blocks separated by one or more blank lines.
pub fn split_paragraphs(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(current.join("\n"));
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        blocks.push(current.join("\n"));
    }
    blocks
}

fn strip_marker(line: &str) -> Option<&str> {
    if line == "⏺" {
        Some("")
    } else {
        line.strip_prefix("⏺ ")
    }
}

fn is_block_starter(line: &str) -> bool {
    if line.starts_with("- ")
        || line.starts_with("* ")
        || line.starts_with("# ")
        || line.starts_with("## ")
    {
        return true;
    }
    if let Some(dot_pos) = line.find(". ") {
        if dot_pos > 0 && line[..dot_pos].chars().all(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    false
}

/// Japanese / Chinese text has no spaces between words, so a wrap inside it
/// must be joined without one.
fn is_unspaced_script(c: char) -> bool {
    matches!(c as u32,
        0x3000..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF
        // Planes 2 and 3 hold only CJK ideographs.
        | 0x20000..=0x3FFFF)
}

fn join_wrapped(paragraph: &mut String, line: &str) {
    let prev = paragraph.chars().next_back();
    let next = line.chars().next();
    if let (Some(prev), Some(next)) = (prev, next) {
        if !is_unspaced_script(prev) && !is_unspaced_script(next) {
            paragraph.push(' ');
        }
    }
    paragraph.push_str(line);
}

fn flush_paragraph(buffer: &mut String, output: &mut Vec<String>) {
    if !buffer.is_empty() {
        let normalized = buffer.split_whitespace().collect::<Vec<_>>().join(" ");
        output.push(normalized);
        buffer.clear();
    }
}

/// Join wrapped lines into paragraphs, keeping lists, headings and code fences.
pub fn reflow(text: &str) -> String {
    let mut output: Vec<String> = Vec::new();
    let mut paragraph = String::new();
    let mut in_code_block = false;

    for line in text.lines() {
        if in_code_block {
            if line.trim().starts_with("```") {
                in_code_block = false;
                output.push(line.trim().to_string());
            } else {
                output.push(line.to_string());
            }
            continue;
        }

        let trimmed = line.trim();

        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph, &mut output);
            output.push(String::new());
            continue;
        }

        if trimmed.starts_with("```") {
            flush_paragraph(&mut paragraph, &mut output);
            in_code_block = true;
            output.push(trimmed.to_string());
            continue;
        }

        if let Some(rest) = strip_marker(trimmed) {
            flush_paragraph(&mut paragraph, &mut output);
            paragraph.push_str(rest);
            continue;
        }

        if is_block_starter(trimmed) {
            flush_paragraph(&mut paragraph, &mut output);
            paragraph.push_str(trimmed);
            continue;
        }

        join_wrapped(&mut paragraph, trimmed);
    }

    flush_paragraph(&mut paragraph, &mut output);

    // Consecutive blank lines collapse to one; leading/trailing ones are dropped.
    let mut collapsed: Vec<String> = Vec::with_capacity(output.len());
    for line in output {
        if line.is_empty() && collapsed.last().is_none_or(|l: &String| l.is_empty()) {
            continue;
        }
        collapsed.push(line);
    }
    while collapsed.last().is_some_and(|s| s.is_empty()) {
        collapsed.pop();
    }
    collapsed.join("\n")
}

/// Removes the leading whitespace shared by all non-blank lines.
/// Whitespace-only lines do not count toward the shared indent.
pub fn unindent(text: &str) -> String {
    let indent = |l: &str| l.len() - l.trim_start_matches([' ', '\t']).len();
    let mut common: Option<&str> = None;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let prefix = &line[..indent(line)];
        common = Some(match common {
            None => prefix,
            Some(c) => {
                let n = c.bytes().zip(prefix.bytes()).take_while(|(a, b)| a == b).count();
                &c[..n]
            }
        });
    }
    let common = common.unwrap_or("");
    let out: Vec<&str> = text
        .split('\n')
        .map(|l| {
            if l.trim().is_empty() {
                l.trim_start_matches([' ', '\t'])
            } else {
                &l[common.len()..]
            }
        })
        .collect();
    out.join("\n")
}

/// Merges an edit of `base` with copies appended to the buffer since then.
/// Returns None when `current` no longer starts with `base` (rewritten elsewhere).
pub fn merge_appended(base: &str, edited: &str, current: &str) -> Option<String> {
    let arrived = current.strip_prefix(base)?;
    if arrived.is_empty() {
        return Some(edited.to_string());
    }
    // The appender inserts a separating newline only after text that does not
    // already end with one; any other leading newline belongs to the copy.
    let separated = !base.is_empty() && !base.ends_with('\n');
    let arrived = if separated {
        arrived.strip_prefix('\n').unwrap_or(arrived)
    } else {
        arrived
    };
    if edited.is_empty() || edited.ends_with('\n') {
        Some(format!("{edited}{arrived}"))
    } else {
        Some(format!("{edited}\n{arrived}"))
    }
}

/// Rough check used to pick translation direction: true when the text
/// contains a meaningful share of Japanese characters.
pub fn looks_japanese(text: &str) -> bool {
    let mut ja = 0usize;
    let mut letters = 0usize;
    for c in text.chars() {
        if c.is_alphabetic() {
            letters += 1;
            if matches!(c as u32,
                0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xFF66..=0xFF9F)
            {
                ja += 1;
            }
        }
    }
    letters > 0 && ja * 5 >= letters
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_lines_drops_blank_lines() {
        // Arrange
        let input = "a\n\n  \nb\nc  \n";
        // Act
        let result = split_lines(input);
        // Assert
        assert_eq!(result, vec!["a", "b", "c  "]);
    }

    #[test]
    fn split_paragraphs_groups_by_blank_lines() {
        // Arrange
        let input = "\na1\na2\n\n\n b1\n\nc1\n";
        // Act
        let result = split_paragraphs(input);
        // Assert
        assert_eq!(result, vec!["a1\na2", " b1", "c1"]);
    }

    #[test]
    fn split_paragraphs_without_blank_line_is_single_block() {
        // Arrange
        let input = "x\ny";
        // Act
        let result = split_paragraphs(input);
        // Assert
        assert_eq!(result, vec!["x\ny"]);
    }

    #[test]
    fn reflow_joins_claude_code_output() {
        // Arrange
        let input = "⏺ Good research. The pattern is clear — aws s3 sync with            \n  S3-compatible endpoint. Let me check     \n  bucket.               ";
        // Act
        let result = reflow(input);
        // Assert
        assert_eq!(
            result,
            "Good research. The pattern is clear — aws s3 sync with S3-compatible endpoint. Let me check bucket."
        );
    }

    #[test]
    fn reflow_keeps_list_items_separate() {
        // Arrange
        let input = "Items:\n\n  - one continues\n    here\n  - two\n1. first\n2. second\n   more";
        // Act
        let result = reflow(input);
        // Assert
        assert_eq!(
            result,
            "Items:\n\n- one continues here\n- two\n1. first\n2. second more"
        );
    }

    #[test]
    fn reflow_preserves_code_block_contents() {
        // Arrange
        let input = "Code:\n\n  ```rust\n  fn main() {\n      x();\n  }\n  ```\n\nEnd.";
        // Act
        let result = reflow(input);
        // Assert
        assert_eq!(
            result,
            "Code:\n\n```rust\n  fn main() {\n      x();\n  }\n```\n\nEnd."
        );
    }

    #[test]
    fn reflow_collapses_repeated_blank_lines() {
        // Arrange
        let input = "\n\na\n\n\n\nb\n\n";
        // Act
        let result = reflow(input);
        // Assert
        assert_eq!(result, "a\n\nb");
    }

    #[test]
    fn reflow_joins_japanese_without_space() {
        // Arrange
        let input = "⏺ これは日本語の\n  文章です。React\n  を使う。\n  - 項目が\n    続く\n  - English then\n    日本語";
        // Act
        let result = reflow(input);
        // Assert
        assert_eq!(
            result,
            "これは日本語の文章です。Reactを使う。\n- 項目が続く\n- English then日本語"
        );
        assert_eq!(reflow("𠮷\n𠮷"), "𠮷𠮷");
        assert_eq!(reflow("\u{31350}\n\u{31350}"), "\u{31350}\u{31350}");
    }

    #[test]
    fn unindent_removes_shared_indent_only() {
        // Arrange
        let input = "    fn a() {\n        b();\n\n    }\n";
        // Act
        let result = unindent(input);
        // Assert
        assert_eq!(result, "fn a() {\n    b();\n\n}\n");
    }

    #[test]
    fn unindent_ignores_whitespace_only_lines_and_mixed_tabs() {
        assert_eq!(unindent("\t\tx\n  \n\ty"), "\tx\n\ny");
        assert_eq!(unindent("  a\n\tb"), "  a\n\tb");
        assert_eq!(unindent(""), "");
    }

    #[test]
    fn merge_appended_keeps_copies_that_arrived_while_editing() {
        // Arrange: the user deleted line "b" while "c" was appended
        let base = "a\nb";
        let edited = "a";
        let current = "a\nb\nc";
        // Act
        let merged = merge_appended(base, edited, current);
        // Assert
        assert_eq!(merged.as_deref(), Some("a\nc"));
    }

    #[test]
    fn merge_appended_without_new_copies_returns_edit() {
        assert_eq!(merge_appended("a", "x", "a").as_deref(), Some("x"));
        assert_eq!(merge_appended("", "", "c").as_deref(), Some("c"));
    }

    #[test]
    fn merge_appended_keeps_leading_newline_of_a_copy() {
        // Arrange: base ends with a newline, so the copy "\nb" was appended as is
        let merged = merge_appended("a\n", "edited\n", "a\n\nb");
        // Assert
        assert_eq!(merged.as_deref(), Some("edited\n\nb"));
    }

    #[test]
    fn merge_appended_refuses_when_buffer_was_rewritten() {
        assert_eq!(merge_appended("a\nb", "a", "z\nc"), None);
    }

    #[test]
    fn looks_japanese_detects_mixed_text() {
        assert!(looks_japanese("これは test です"));
        assert!(!looks_japanese("This is an English sentence with 日本."));
        assert!(!looks_japanese("12345 !!!"));
    }
}
