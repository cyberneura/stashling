//! "Send via SSH": puts an item on another machine's clipboard by running a command there
//! over `ssh`, with the item on its standard input. Nothing is installed on the other machine:
//! macOS uses `osascript` (JXA), Linux `wl-copy` / `xclip` / `xsel`.
//!
//! `ssh` runs with `BatchMode=yes` (keys or an agent only): the app has no terminal to answer
//! a password or host key prompt, and a prompt would only hang until the timeout.

use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct SshTarget {
    pub name: String,
    /// Anything `ssh` takes as the destination: `host`, `user@host`, or a `~/.ssh/config` alias.
    pub host: String,
    /// `macos` or `linux`; picks the built-in commands. Not needed when both commands are given.
    pub os: Option<String>,
    /// Command run there for text, replacing the built-in one. The text comes on stdin (UTF-8).
    pub command: Option<String>,
    /// Command run there for images, replacing the built-in one. The PNG comes on stdin.
    pub image_command: Option<String>,
}

/// What the panel lists. The commands stay in Rust; the panel only needs to tell targets apart.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TargetSummary {
    pub name: String,
    pub host: String,
}

impl From<&SshTarget> for TargetSummary {
    fn from(t: &SshTarget) -> Self {
        Self {
            name: t.name.clone(),
            host: t.host.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Text,
    Png,
}

const TIMEOUT: Duration = Duration::from_secs(60);

// The remote command goes through the login shell there, which may be zsh, bash or fish. The
// built-in commands therefore use only words and single-quoted strings that every one of them
// reads the same way: no backslashes or single quotes inside the quotes, no `VAR=value cmd`
// (fish before 3.1 refuses it; `env` is used instead).

/// Both read stdin with JXA (JavaScript for Automation, built into macOS) and put it on the
/// pasteboard. pbcopy is not used for text: it decodes stdin by the locale, which a
/// non-interactive ssh session usually lacks, and it files text that starts like RTF or EPS as
/// that format. JXA reads straight from stdin, so no temporary file is left behind if the
/// connection drops.
const MACOS_TEXT: &str = "osascript -l JavaScript -e 'ObjC.import(\"AppKit\"); \
var d = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile; \
var s = $.NSString.alloc.initWithDataEncoding(d, $.NSUTF8StringEncoding); \
if (s.isNil()) throw new Error(\"the text is not UTF-8\"); \
var p = $.NSPasteboard.generalPasteboard; p.clearContents; \
if (!p.setStringForType(s, $.NSPasteboardTypeString)) throw new Error(\"cannot set the clipboard\")' >/dev/null";

const MACOS_IMAGE: &str = "osascript -l JavaScript -e 'ObjC.import(\"AppKit\"); \
var d = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile; \
var p = $.NSPasteboard.generalPasteboard; p.clearContents; \
if (!p.setDataForType(d, $.NSPasteboardTypePNG)) throw new Error(\"cannot set the clipboard\")' >/dev/null";

/// An ssh session has neither `WAYLAND_DISPLAY` nor `DISPLAY`, so they are found: the first
/// Wayland socket in the runtime dir, otherwise X display :0.
/// wl-copy and xclip stay in the background to serve the clipboard. Their output goes to
/// /dev/null because a background process holding the session's stdout or stderr keeps ssh
/// waiting until another app takes the clipboard.
/// xclip gets no type for text: then it offers every text target (`UTF8_STRING`, `STRING`, ...),
/// while `-t` would offer only the one named, which many apps do not ask for. wl-copy gets
/// `text/plain;charset=utf-8`, to which it adds the other text types itself; without a type it
/// guesses one from the content.
fn linux_script(image: bool) -> String {
    let (wl_type, x_type, xsel) = if image {
        (" --type image/png", " -t image/png", "")
    } else {
        (
            " --type \"text/plain;charset=utf-8\"",
            "",
            "elif command -v xsel >/dev/null 2>&1; then xsel --clipboard --input >/dev/null 2>&1 || fail xsel; ",
        )
    };
    format!(
        "fail() {{ echo \"$1 could not set the clipboard\" >&2; exit 1; }}; \
export XDG_RUNTIME_DIR=\"${{XDG_RUNTIME_DIR:-/run/user/$(id -u)}}\"; \
if [ -z \"$WAYLAND_DISPLAY\" ] && [ -z \"$DISPLAY\" ]; then \
for s in \"$XDG_RUNTIME_DIR\"/wayland-*; do \
case \"$s\" in *.lock) ;; *) if [ -S \"$s\" ]; then WAYLAND_DISPLAY=\"${{s##*/}}\"; export WAYLAND_DISPLAY; break; fi ;; esac; \
done; fi; \
[ -n \"$WAYLAND_DISPLAY\" ] || export DISPLAY=\"${{DISPLAY:-:0}}\"; \
if [ -n \"$WAYLAND_DISPLAY\" ] && command -v wl-copy >/dev/null 2>&1; then wl-copy{wl_type} >/dev/null 2>&1 || fail wl-copy; \
elif command -v xclip >/dev/null 2>&1; then xclip -selection clipboard{x_type} -i >/dev/null 2>&1 || fail xclip; \
{xsel}else echo \"No clipboard command found there: install wl-clipboard or xclip\" >&2; exit 127; fi"
    )
}

/// `sh -c '<script>'` so the script does not depend on the login shell there.
fn via_sh(script: &str) -> String {
    debug_assert!(!script.contains('\'') && !script.contains('\\'));
    format!("sh -c '{script}'")
}

/// The command to run on the target for this kind of item.
pub fn remote_command(target: &SshTarget, kind: Kind) -> Result<String, String> {
    let custom = match kind {
        Kind::Text => &target.command,
        Kind::Png => &target.image_command,
    };
    if let Some(c) = custom.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        return Ok(c.to_string());
    }
    let os = target.os.as_deref().unwrap_or("").trim().to_ascii_lowercase();
    match (os.as_str(), kind) {
        ("macos" | "mac", Kind::Text) => Ok(MACOS_TEXT.to_string()),
        ("macos" | "mac", Kind::Png) => Ok(MACOS_IMAGE.to_string()),
        ("linux", Kind::Text) => Ok(via_sh(&linux_script(false))),
        ("linux", Kind::Png) => Ok(via_sh(&linux_script(true))),
        ("", _) => Err(format!(
            "\"{}\" has no os: set os: macos or os: linux in ssh_targets",
            target.name
        )),
        _ => Err(format!(
            "\"{}\": os must be macos or linux (or give command / image_command)",
            target.name
        )),
    }
}

/// Refuses a destination that `ssh` would read as an option (`-oProxyCommand=...`) or that
/// would split into several arguments.
pub fn check_host(host: &str) -> Result<(), String> {
    if host.is_empty() {
        return Err("The target has no host".into());
    }
    if host.starts_with('-') || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("The target's host is not a valid ssh destination".into());
    }
    Ok(())
}

/// `max` 0 means no limit.
pub fn check_size(len: usize, max: u64) -> Result<(), String> {
    if max > 0 && len as u64 > max {
        return Err(format!(
            "Not sent: {} is over the limit of {} (ssh_send_max_bytes)",
            human_size(len as u64),
            human_size(max)
        ));
    }
    Ok(())
}

fn human_size(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{n} bytes")
    }
}

/// The target at `index`, if it still has the name and host the panel showed (config.yaml may
/// have been reloaded since the panel listed the targets; the item must not go to a host the
/// user did not pick).
pub fn pick<'a>(targets: &'a [SshTarget], index: usize, name: &str, host: &str) -> Result<&'a SshTarget, String> {
    targets
        .get(index)
        .filter(|t| t.name == name && t.host == host)
        .ok_or_else(|| "The SSH target list changed. Reopen the panel and try again.".to_string())
}

fn ssh_program() -> &'static str {
    // A GUI app on macOS has a minimal PATH; the system ssh is always here. Windows ships
    // OpenSSH in System32, which is on PATH.
    if cfg!(target_os = "macos") {
        "/usr/bin/ssh"
    } else {
        "ssh"
    }
}

/// Keeps the end of ssh's stderr, where the reason is, short enough for a notice.
fn error_text(stderr: &[u8], code: Option<i32>) -> String {
    let text = String::from_utf8_lossy(stderr);
    let text = text.trim();
    if text.is_empty() {
        return match code {
            Some(c) => format!("ssh failed (exit {c})"),
            None => "ssh was stopped".into(),
        };
    }
    let tail: String = {
        let chars: Vec<char> = text.chars().collect();
        let start = chars.len().saturating_sub(300);
        chars[start..].iter().collect()
    };
    format!("ssh failed: {tail}")
}

/// Options that keep the user's `~/.ssh/config` for the host from doing more than connecting:
/// no X11 forwarding (`DISPLAY` there would point back at this machine, and the built-in Linux
/// command would set this machine's clipboard), no agent forwarding, no port forwards.
const SSH_OPTIONS: [&str; 9] = [
    "-T",
    "-x",
    "-a",
    "-o",
    "BatchMode=yes",
    "-o",
    "ConnectTimeout=10",
    "-o",
    "ClearAllForwardings=yes",
];

pub async fn send(target: &SshTarget, kind: Kind, data: Vec<u8>) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    check_host(&target.host)?;
    let command = remote_command(target, kind)?;
    let mut cmd = tokio::process::Command::new(ssh_program());
    cmd.args(SSH_OPTIONS)
        .arg("--")
        .arg(&target.host)
        .arg(command)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("Cannot start ssh: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("ssh has no stdin")?;
    // Written from a task while stderr is read here: ssh blocked on a full stderr pipe would
    // otherwise stop reading stdin, and both sides would wait for each other until the timeout.
    let writer = tokio::spawn(async move {
        stdin.write_all(&data).await?;
        stdin.shutdown().await
    });
    let abort = writer.abort_handle();
    let out = match tokio::time::timeout(TIMEOUT, child.wait_with_output()).await {
        Ok(out) => out.map_err(|e| format!("ssh failed: {e}"))?,
        Err(_) => {
            abort.abort();
            return Err(format!("ssh timed out after {} s", TIMEOUT.as_secs()));
        }
    };
    if !out.status.success() {
        // ssh's own exit status and stderr say why, which is more useful than the broken pipe
        // the writer may have seen.
        return Err(error_text(&out.stderr, out.status.code()));
    }
    // ssh has exited, so its end of the pipe is closed and the writer has finished.
    match writer.await {
        Ok(Ok(())) => Ok(()),
        // The command there closed its input early and still succeeded: only part was sent.
        _ => Err("Not everything was sent: the command on the other machine stopped reading".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(os: Option<&str>) -> SshTarget {
        SshTarget {
            name: "box".into(),
            host: "box".into(),
            os: os.map(String::from),
            ..Default::default()
        }
    }

    #[test]
    fn builtin_commands_follow_the_os() {
        assert_eq!(remote_command(&target(Some("macos")), Kind::Text).unwrap(), MACOS_TEXT);
        assert_eq!(remote_command(&target(Some("MacOS")), Kind::Png).unwrap(), MACOS_IMAGE);
        let text = remote_command(&target(Some("linux")), Kind::Text).unwrap();
        assert!(text.starts_with("sh -c '") && text.ends_with('\''));
        assert!(text.contains("wl-copy --type \"text/plain;charset=utf-8\" >") && text.contains("xclip -selection clipboard -i"));
        assert!(text.contains("xsel --clipboard --input"));
        let image = remote_command(&target(Some("linux")), Kind::Png).unwrap();
        assert!(image.contains("wl-copy --type image/png") && image.contains("xclip -selection clipboard -t image/png -i"));
        assert!(!image.contains("xsel"), "xsel cannot hold images");
    }

    #[test]
    fn missing_or_unknown_os_is_an_error_unless_a_command_is_given() {
        assert!(remote_command(&target(None), Kind::Text).unwrap_err().contains("os: macos"));
        assert!(remote_command(&target(Some("windows")), Kind::Text).is_err());
        let mut t = target(Some("windows"));
        t.command = Some("  my-copy  ".into());
        assert_eq!(remote_command(&t, Kind::Text).unwrap(), "my-copy");
        assert!(remote_command(&t, Kind::Png).is_err(), "image_command is separate");
        t.command = Some("   ".into());
        assert!(remote_command(&t, Kind::Text).is_err(), "a blank command is no command");
    }

    #[test]
    fn builtin_quoted_parts_read_the_same_in_every_shell() {
        // Inside the single quotes there must be no single quote or backslash (fish reads
        // backslashes there differently from sh).
        for os in ["macos", "linux"] {
            for kind in [Kind::Text, Kind::Png] {
                let cmd = remote_command(&target(Some(os)), kind).unwrap();
                assert!(!cmd.contains('\\'), "{os} {kind:?}");
                assert_eq!(cmd.matches('\'').count() % 2, 0, "{os} {kind:?}");
            }
        }
    }

    #[test]
    fn linux_script_is_valid_sh() {
        // `sh -n` parses without running; skipped where there is no sh.
        let Ok(sh) = which_sh() else { return };
        for image in [false, true] {
            let script = linux_script(image);
            let status = std::process::Command::new(sh).args(["-n", "-c", &script]).status().unwrap();
            assert!(status.success(), "image: {image}");
        }
    }

    fn which_sh() -> Result<&'static str, ()> {
        if std::path::Path::new("/bin/sh").exists() {
            Ok("/bin/sh")
        } else {
            Err(())
        }
    }

    #[test]
    fn host_that_ssh_would_take_as_an_option_is_refused() {
        assert!(check_host("me@box").is_ok());
        assert!(check_host("office-mac").is_ok());
        assert!(check_host("").is_err());
        assert!(check_host("-oProxyCommand=touch /tmp/x").is_err());
        assert!(check_host("box extra").is_err());
        assert!(check_host("box\n").is_err());
    }

    #[test]
    fn size_limit_zero_means_none() {
        assert!(check_size(1024 * 1024, 1024 * 1024).is_ok());
        let e = check_size(1024 * 1024 + 1, 1024 * 1024).unwrap_err();
        assert!(e.contains("1.0 MB"), "{e}");
        assert!(check_size(usize::MAX / 2, 0).is_ok());
    }

    #[test]
    fn pick_checks_the_name_the_panel_showed() {
        let ts = vec![target(Some("macos"))];
        assert!(pick(&ts, 0, "box", "box").is_ok());
        assert!(pick(&ts, 0, "other", "box").is_err());
        assert!(pick(&ts, 0, "box", "elsewhere").is_err(), "host changed under the same name");
        assert!(pick(&ts, 1, "box", "box").is_err());
    }

    #[test]
    fn error_text_keeps_the_end_of_stderr() {
        assert_eq!(error_text(b"", Some(255)), "ssh failed (exit 255)");
        let long = format!("{}Permission denied (publickey).", "x".repeat(1000));
        let e = error_text(long.as_bytes(), Some(255));
        assert!(e.ends_with("Permission denied (publickey)."));
        assert!(e.chars().count() < 330);
    }

    #[test]
    fn targets_parse_from_yaml() {
        let ts: Vec<SshTarget> = serde_yaml::from_str(
            "- name: Office Mac\n  host: me@office\n  os: macos\n- name: Win\n  host: pc\n  command: clip\n",
        )
        .unwrap();
        assert_eq!(ts[0].os.as_deref(), Some("macos"));
        assert_eq!(ts[1].command.as_deref(), Some("clip"));
        assert_eq!(TargetSummary::from(&ts[0]), TargetSummary { name: "Office Mac".into(), host: "me@office".into() });
    }
}
