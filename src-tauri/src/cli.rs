//! `stashling <command>`: answered before any of the app is built, then the
//! process exits. Requests reach the running app through the inbox (`inbox.rs`).
//! There is deliberately no command that reads the history: it holds whatever
//! was copied, passwords included, and agents should not be able to dump it.

use crate::inbox::{self, Action, Entry, Request};
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "\
Stashling command line

Usage:
  stashling add [--lines] [TEXT ...]
      Add TEXT (the arguments joined by spaces) to the clipboard history, or read the
      text from stdin. With --lines, every non-empty line of stdin becomes its own item.
  stashling revolver [--json] [--input FILE] [TEXT ...]
      Open the Revolver with one entry per TEXT argument, or per non-empty line of
      stdin / FILE. Each Cmd+B (configurable) then copies the next entry.
  stashling palette [--json] [--input FILE] [TEXT ...]
      Open the Palette: one copy button per entry (same inputs as revolver).
  stashling --help | --version
  stashling --license
      Print Stashling's license and the licenses of the libraries it bundles.

--json reads a JSON array of strings or of {\"label\": ..., \"text\": ...} objects.
The app picks the request up within a second; if it is not running, when it starts.
";

/// Data directory of the app (Tauri's app_data_dir for this identifier).
#[cfg(not(windows))]
pub fn data_dir() -> Option<PathBuf> {
    std::env::home_dir().map(|h| h.join("Library/Application Support/com.cyberneura.stashling"))
}

#[cfg(windows)]
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|roaming| PathBuf::from(roaming).join("com.cyberneura.stashling"))
}

/// The release build is a GUI program, which starts without the terminal's output streams;
/// this connects them so the command's messages show up. Redirected streams stay as they are.
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    // SAFETY: no pointers are involved; failing (no parent console) leaves the process as it was.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Writes the license text to stdout. `print!` would panic on a closed pipe; a reader that
/// stops early (`| head`) is not an error.
fn print_license() -> ExitCode {
    let mut out = std::io::stdout().lock();
    match out
        .write_all(crate::licenses::text().as_bytes())
        .and_then(|()| out.flush())
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("stashling: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Handles the command line. None means "no command: start the app".
pub fn run(args: &[String]) -> Option<ExitCode> {
    let first = args.first()?;
    #[cfg(windows)]
    attach_console();
    let result = match first.as_str() {
        "-h" | "--help" | "help" => {
            print!("{HELP}");
            return Some(ExitCode::SUCCESS);
        }
        "-V" | "--version" => {
            println!("stashling {}", env!("CARGO_PKG_VERSION"));
            return Some(ExitCode::SUCCESS);
        }
        "--license" => return Some(print_license()),
        "add" => parse(Action::Add, &args[1..]),
        "revolver" => parse(Action::Revolver, &args[1..]),
        "palette" => parse(Action::Palette, &args[1..]),
        // macOS passes -psn_... to apps opened from Finder; anything else starting
        // with a dash is not ours either.
        other if other.starts_with('-') => return None,
        other => Err(format!("unknown command: {other}\n\n{HELP}")),
    };
    Some(match result.and_then(|request| send(&request)) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("stashling: {e}");
            ExitCode::from(2)
        }
    })
}

#[derive(Default)]
struct Options {
    json: bool,
    lines: bool,
    input: Option<String>,
    texts: Vec<String>,
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args.iter();
    let mut only_texts = false;
    while let Some(a) = it.next() {
        if only_texts {
            o.texts.push(a.clone());
            continue;
        }
        match a.as_str() {
            "--" => only_texts = true,
            "--json" => o.json = true,
            "--lines" => o.lines = true,
            "--input" => o.input = Some(it.next().ok_or("--input needs a file")?.clone()),
            s if s.starts_with("--input=") => o.input = Some(s["--input=".len()..].to_string()),
            s if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option: {s}")),
            _ => o.texts.push(a.clone()),
        }
    }
    Ok(o)
}

fn read_input(o: &Options) -> Result<String, String> {
    let too_large = || format!("input too large (max {} MB)", inbox::MAX_BYTES / 1024 / 1024);
    let mut bytes = Vec::new();
    if let Some(path) = &o.input {
        let file = std::fs::File::open(path).map_err(|e| format!("cannot read {path}: {e}"))?;
        file.take(inbox::MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("cannot read {path}: {e}"))?;
    } else {
        if std::io::stdin().is_terminal() {
            return Err("give the text as arguments, with --input FILE, or on stdin".into());
        }
        std::io::stdin()
            .take(inbox::MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("cannot read stdin: {e}"))?;
    }
    // Reading stops one byte past the limit, so a longer input is refused
    // instead of being cut short silently.
    if bytes.len() as u64 > inbox::MAX_BYTES {
        return Err(too_large());
    }
    String::from_utf8(bytes).map_err(|_| "the input is not UTF-8 text".to_string())
}

/// Each command accepts only the inputs that mean something to it.
fn check_options(action: Action, o: &Options) -> Result<(), String> {
    if o.input.is_some() && !o.texts.is_empty() {
        return Err("give the text either as arguments or with --input, not both".into());
    }
    if o.json && action == Action::Add {
        return Err("--json is for revolver and palette".into());
    }
    if o.json && !o.texts.is_empty() {
        return Err("--json reads the JSON from --input or stdin, not from arguments".into());
    }
    if o.lines && action != Action::Add {
        return Err("--lines is for add (revolver and palette already use one entry per line)".into());
    }
    if o.lines && !o.texts.is_empty() {
        return Err("--lines reads from --input or stdin, not from arguments".into());
    }
    Ok(())
}

fn plain(texts: impl IntoIterator<Item = String>) -> Vec<Entry> {
    texts.into_iter().map(|text| Entry { label: None, text }).collect()
}

fn non_empty_lines(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// `["a", ...]` or `[{"label": "...", "text": "..."}, ...]`.
pub fn parse_json_entries(json: &str) -> Result<Vec<Entry>, String> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Item {
        Text(String),
        Entry(Entry),
    }
    let items: Vec<Item> = serde_json::from_str(json).map_err(|e| format!("invalid JSON: {e}"))?;
    Ok(items
        .into_iter()
        .map(|i| match i {
            Item::Text(text) => Entry { label: None, text },
            Item::Entry(e) => e,
        })
        .collect())
}

fn parse(action: Action, args: &[String]) -> Result<Request, String> {
    let o = parse_options(args)?;
    check_options(action, &o)?;
    let entries = match action {
        Action::Add if !o.texts.is_empty() => plain([o.texts.join(" ")]),
        Action::Add if o.lines => plain(non_empty_lines(&read_input(&o)?)),
        Action::Add => {
            let text = read_input(&o)?;
            // Shell pipelines end with a newline the user did not mean to keep.
            let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
            plain([text])
        }
        _ if !o.texts.is_empty() => plain(o.texts),
        _ if o.json => parse_json_entries(&read_input(&o)?)?,
        _ => plain(non_empty_lines(&read_input(&o)?)),
    };
    let request = Request { action, entries };
    request.validate()?;
    Ok(request)
}

fn send(request: &Request) -> Result<String, String> {
    let dir = data_dir().ok_or("cannot find the home directory")?;
    inbox::write_request(&dir, request)?;
    let n = request.entries.len();
    let what = match request.action {
        Action::Add => format!("Sent {n} item(s) for the history"),
        Action::Revolver => format!("Sent {n} entries for the Revolver"),
        Action::Palette => format!("Sent {n} entries for the Palette"),
    };
    Ok(if app_running(&dir) {
        format!("{what}.")
    } else {
        format!("{what}; Stashling is not running and picks it up when it starts.")
    })
}

pub const PID_FILE: &str = "app.pid";

fn app_running(dir: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join(PID_FILE)) else {
        return false;
    };
    let Ok(pid) = text.trim().parse::<i32>() else {
        return false;
    };
    pid > 0 && process_alive(pid)
}

#[cfg(unix)]
fn process_alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[cfg(windows)]
fn process_alive(pid: i32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: the handle is checked before use and closed; `code` outlives the call.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        let known = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        known && code == STILL_ACTIVE as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn add_joins_arguments_into_one_item() {
        let r = parse(Action::Add, &args(&["hello", "world"])).unwrap();
        assert_eq!(r.entries, plain(["hello world".to_string()]));
    }

    #[test]
    fn revolver_uses_one_entry_per_argument() {
        let r = parse(Action::Revolver, &args(&["a b", "c"])).unwrap();
        assert_eq!(r.entries, plain(["a b".to_string(), "c".to_string()]));
    }

    #[test]
    fn double_dash_lets_texts_start_with_a_dash() {
        let r = parse(Action::Palette, &args(&["--", "--json", "-x"])).unwrap();
        assert_eq!(r.entries, plain(["--json".to_string(), "-x".to_string()]));
    }

    #[test]
    fn options_that_do_not_fit_the_command_are_rejected() {
        assert!(parse(Action::Palette, &args(&["--json", "[\"a\"]"])).is_err());
        assert!(parse(Action::Add, &args(&["--json", "--input", "x.json"])).is_err());
        assert!(parse(Action::Revolver, &args(&["--lines", "a"])).is_err());
        assert!(parse(Action::Add, &args(&["--input", "x.txt", "extra"])).is_err());
    }

    #[test]
    fn oversized_input_file_is_refused() {
        // Arrange
        let path = std::env::temp_dir().join(format!("stashling-cli-big-{}.txt", std::process::id()));
        std::fs::write(&path, vec![b'x'; inbox::MAX_BYTES as usize + 1]).unwrap();
        // Act
        let r = parse(Action::Add, &args(&["--input", path.to_str().unwrap()]));
        // Assert
        assert!(r.unwrap_err().contains("too large"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn unknown_options_are_rejected() {
        assert!(parse(Action::Add, &args(&["--force"])).is_err());
    }

    #[test]
    fn json_entries_accept_strings_and_labelled_objects() {
        let entries = parse_json_entries(r#"["a", {"label": "B", "text": "b"}]"#).unwrap();
        assert_eq!(entries[0], Entry { label: None, text: "a".into() });
        assert_eq!(entries[1], Entry { label: Some("B".into()), text: "b".into() });
        assert!(parse_json_entries(r#"{"text": "x"}"#).is_err());
    }

    #[test]
    fn input_file_lines_become_entries() {
        // Arrange
        let path = std::env::temp_dir().join(format!("stashling-cli-{}.txt", std::process::id()));
        std::fs::write(&path, "one\n\n  \ntwo\n").unwrap();
        // Act
        let r = parse(Action::Palette, &args(&["--input", path.to_str().unwrap()])).unwrap();
        // Assert
        assert_eq!(r.entries, plain(["one".to_string(), "two".to_string()]));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn no_command_starts_the_app() {
        assert!(run(&[]).is_none());
        assert!(run(&args(&["-psn_0_12345"])).is_none());
    }
}
