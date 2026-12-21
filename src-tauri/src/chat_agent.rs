//! Starts the chat AI (Claude Code, Codex, fm) as a child process and relays its standard input and
//! output to and from the screen. It does not interpret the content of the output. Ported almost
//! unchanged from Kayoiji's textpad `agent.rs` (originally Astragal's `agent_process.rs`; both
//! Cyberneura, MIT). There is only one window to converse with (`CHAT_WINDOW`).
//!
//! Claude Code and Codex keep running for the whole conversation and exchange one line of JSON at a
//! time. fm is started for each message, and the conversation is carried over through the
//! transcript file that fm writes.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::CHAT_WINDOW as WINDOW;

/// Grace period between asking a process to exit and switching to a forced kill.
const EXIT_TIMEOUT: Duration = Duration::from_secs(2);

/// Settings passed to Claude Code. Bash runs only inside the sandbox, and startup is refused when
/// the sandbox is unavailable. Retrying outside the sandbox is not allowed either. Even inside the
/// sandbox, every command other than read-only ones asks for permission.
///
/// The folder it starts in (`cwd`) is Stashling's empty working folder. By default the sandbox lets
/// writes to the working folder through, and the permission rules in the user's settings
/// (`permissions.allow`) also apply as they are. So that neither can rewrite the working folder,
/// writes to it are forbidden both in the sandbox (`denyWrite`) and for the file tools (a deny on
/// `Edit`, which also covers Write). deny takes precedence over the permission rules.
fn claude_settings(cwd: &Path) -> String {
    let cwd = cwd.to_string_lossy();
    serde_json::json!({
        "sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": false,
            "filesystem": { "denyWrite": [cwd] },
        },
        // In permission rule paths, a leading `//` denotes an absolute path.
        "permissions": { "deny": [format!("Edit(/{cwd}/**)")] },
    })
    .to_string()
}

const EVENT_LINE: &str = "agent_event";
const EVENT_CHUNK: &str = "agent_chunk";
const EVENT_STDERR: &str = "agent_stderr";
const EVENT_EXIT: &str = "agent_exit";

/// An AI that keeps running for the whole conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

struct Process {
    child: Child,
    /// fm does not hold one, because standard input is closed after the prompt is written.
    stdin: Option<Arc<Mutex<ChildStdin>>>,
}

#[derive(Default)]
struct Processes {
    map: HashMap<u32, Process>,
    /// The highest ID accepted so far. The screen numbers from the next one so that IDs are not
    /// reused even after the screen reloads. If they were reused, leftover events from the previous
    /// process would mix into the new conversation.
    highest_id: u32,
    /// Advanced every time everything is stopped. Used to refuse pending start requests sent by the
    /// screen before it reloaded.
    generation: u64,
    /// Threads waiting for exit. Waited on when the app quits, so that forced kills are carried
    /// through.
    reaping: Vec<JoinHandle<()>>,
    /// IDs that were asked to stop. Start and stop requests arrive separately, so the stop request
    /// can arrive first. Unless a start that arrives later is refused, a process the screen
    /// believes it stopped keeps running. IDs are never reused.
    stopped: HashSet<u32>,
}

struct Shared {
    /// The directory the AI is started in (an empty working folder).
    cwd: PathBuf,
    /// The directory where fm's conversation transcripts are kept.
    transcripts: PathBuf,
    processes: Mutex<Processes>,
}

/// A started AI process. Shared with the thread that reads its output.
#[derive(Clone)]
pub struct Agents(Arc<Shared>);

/// Output and exit of a child process. Passed to the screen as events of the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    /// One line of standard output (JSON).
    Line { id: u32, line: String },
    /// A continuation of the text on standard output.
    Chunk { id: u32, text: String },
    Stderr { id: u32, line: String },
    Exit { id: u32, code: Option<i32> },
}

type Sink = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Clone, Serialize)]
struct Line {
    id: u32,
    line: String,
}

#[derive(Clone, Serialize)]
struct Chunk {
    id: u32,
    text: String,
}

#[derive(Clone, Serialize)]
struct Exit {
    id: u32,
    code: Option<i32>,
}

/// Forwards what happened to the editor window as events.
fn window_sink(app: &AppHandle) -> Sink {
    let app = app.clone();
    Arc::new(move |event| {
        let _ = match event {
            Event::Line { id, line } => app.emit_to(WINDOW, EVENT_LINE, Line { id, line }),
            Event::Chunk { id, text } => app.emit_to(WINDOW, EVENT_CHUNK, Chunk { id, text }),
            Event::Stderr { id, line } => app.emit_to(WINDOW, EVENT_STDERR, Line { id, line }),
            Event::Exit { id, code } => app.emit_to(WINDOW, EVENT_EXIT, Exit { id, code }),
        };
    })
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reset {
    highest_id: u32,
    generation: u64,
    /// The directory the AI is started in. Shown on screen.
    cwd: String,
}

fn send_sigterm(child: &Child) {
    #[cfg(unix)]
    // SAFETY: Only sends a signal to the process group of a child process we started and have not
    // finished waiting for. The child is started as the leader of its own process group (`launch`).
    // Sending to the group also stops the commands and MCP servers the AI started.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), libc::SIGTERM);
    }
    #[cfg(not(unix))]
    let _ = child;
}

fn wait_exit(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            _ => return None,
        }
    }
}

/// Cleans up a child process after SIGTERM has been sent. If it does not exit within the grace
/// period, it is sent SIGKILL. Killing only the CLI would leave the commands its tools are running
/// behind, so the whole process group is killed. App exit waits for this function, so every wait
/// has an upper bound.
fn reap(mut child: Child) {
    let group = child.id();
    let deadline = Instant::now() + EXIT_TIMEOUT;
    let leader_exited = wait_exit(&mut child, EXIT_TIMEOUT).is_some();
    // Even after the leading process (the CLI) exits, tools or MCP servers that ignore SIGTERM may
    // remain in the group. If they do not disappear within the grace period, the whole group is
    // killed.
    while group_alive(group) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    if group_alive(group) {
        kill_group(group);
    }
    if leader_exited {
        return;
    }
    let _ = child.kill();
    if wait_exit(&mut child, EXIT_TIMEOUT).is_some() {
        return;
    }
    thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Whether any process is still in the process group.
fn group_alive(group: u32) -> bool {
    #[cfg(unix)]
    // SAFETY: Signal 0 only checks whether it can be delivered and sends nothing.
    return unsafe { libc::kill(-(group as libc::pid_t), 0) } == 0;
    #[cfg(not(unix))]
    {
        let _ = group;
        false
    }
}

/// Cleans up the group after the leading process has exited. If SIGTERM does not end it, it is
/// killed after the grace period.
fn end_group(group: u32) {
    if !group_alive(group) {
        return;
    }
    #[cfg(unix)]
    // SAFETY: Only sends a signal asking the group of a process we started to exit.
    unsafe {
        libc::kill(-(group as libc::pid_t), libc::SIGTERM);
    }
    let deadline = Instant::now() + EXIT_TIMEOUT;
    while group_alive(group) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    if group_alive(group) {
        kill_group(group);
    }
}

fn kill_group(group: u32) {
    #[cfg(unix)]
    // SAFETY: Kills the group of a process we started (made the group leader in `launch`).
    unsafe {
        libc::kill(-(group as libc::pid_t), libc::SIGKILL);
    }
    #[cfg(not(unix))]
    let _ = group;
}

/// Ends a process that was removed from the list. Its exit is awaited on a separate thread so that
/// the caller does not wait.
fn terminate(processes: &mut Processes, process: Process) {
    send_sigterm(&process.child);
    processes.reaping.retain(|handle| !handle.is_finished());
    processes.reaping.push(thread::spawn(move || reap(process.child)));
}

fn stop_all(processes: &mut Processes) {
    processes.generation += 1;
    let drained: Vec<Process> = processes.map.drain().map(|(_, process)| process).collect();
    for process in drained {
        terminate(processes, process);
    }
}

impl Agents {
    pub fn new(cwd: PathBuf) -> Self {
        Self(Arc::new(Shared {
            cwd,
            transcripts: std::env::temp_dir().join(format!("stashling-chat-{}", std::process::id())),
            processes: Mutex::new(Processes::default()),
        }))
    }

    fn transcript(&self, conversation: u32) -> PathBuf {
        self.0.transcripts.join(format!("{conversation}.json"))
    }

    /// The resolved (link-free) path of the folder the AI is started in. Created if missing.
    fn working_directory(&self) -> Result<PathBuf, String> {
        fs::create_dir_all(&self.0.cwd)
            .and_then(|()| fs::canonicalize(&self.0.cwd))
            .map_err(|error| format!("Could not open the working folder: {error}"))
    }

    /// The command that sends one message to fm. If a transcript of the conversation exists, it
    /// continues from it.
    fn fm_command(&self, conversation: u32, instructions: &str) -> Result<Command, String> {
        fs::create_dir_all(&self.0.transcripts)
            .map_err(|error| format!("Could not create the folder for conversation transcripts: {error}"))?;
        let transcript = self.transcript(conversation);
        let mut command = Command::new("fm");
        command
            .args(fm_arguments(&transcript, transcript.exists(), instructions))
            .current_dir(&self.0.cwd);
        Ok(command)
    }

    /// Called when the app quits. If the app exits while threads waiting for exit remain, they
    /// never get to SIGKILL.
    pub fn stop_all_and_wait(&self) {
        let handles = {
            let mut processes = self.0.processes.lock().expect("agent lock");
            stop_all(&mut processes);
            std::mem::take(&mut processes.reaping)
        };
        for handle in handles {
            let _ = handle.join();
        }
        let _ = fs::remove_dir_all(&self.0.transcripts);
    }

    /// Called when the chat window is closed, so that processes do not keep running after it
    /// closes.
    pub fn close_all(&self) {
        let _ = self.reset();
    }

    /// Stops every running process and also deletes the conversation transcripts.
    fn reset(&self) -> Reset {
        let mut processes = self.0.processes.lock().expect("agent lock");
        stop_all(&mut processes);
        let _ = fs::remove_dir_all(&self.0.transcripts);
        Reset {
            highest_id: processes.highest_id,
            generation: processes.generation,
            cwd: self.0.cwd.to_string_lossy().into_owned(),
        }
    }

    fn write(&self, id: u32, line: &str) -> Result<(), String> {
        let stdin = {
            let processes = self.0.processes.lock().expect("agent lock");
            processes
                .map
                .get(&id)
                .and_then(|process| process.stdin.as_ref().map(Arc::clone))
                .ok_or(format!("agent process {id} not found"))?
        };
        let mut stdin = stdin.lock().expect("stdin lock");
        stdin
            .write_all(format!("{line}\n").as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|error| format!("Could not send to the AI: {error}"))
    }

    /// No exit notification is sent for processes stopped here. The side that stopped them (the
    /// screen) fixes its own state. Stop requests sent by the screen before it reloaded (with an
    /// old `generation`) are discarded. Otherwise they would hit a process the reloaded screen
    /// started with the same number.
    fn stop(&self, id: u32, generation: u64) {
        let mut processes = self.0.processes.lock().expect("agent lock");
        if generation != processes.generation {
            return;
        }
        processes.stopped.insert(id);
        // IDs stopped before they were started also count as used. Otherwise, after the screen
        // reloads, the ID would be used again and its start would be refused.
        processes.highest_id = processes.highest_id.max(id);
        if let Some(process) = processes.map.remove(&id) {
            terminate(&mut processes, process);
        }
    }
}

/// Called first by the screen. Ends any processes started by the screen before it reloaded.
#[tauri::command]
pub async fn agent_reset(app: AppHandle) -> Result<Reset, String> {
    Ok(app.state::<Agents>().reset())
}

/// Joins a UTF-8 character split at a read boundary with the next read before passing it on.
#[derive(Default)]
struct Utf8Chunks {
    pending: Vec<u8>,
}

impl Utf8Chunks {
    fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let complete = match std::str::from_utf8(&self.pending) {
            Ok(_) => self.pending.len(),
            // The end is cut off in the middle of a character. Wait for the rest.
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            // There is an invalid byte in the middle. Waiting will not fix it, so replace it and
            // pass it on.
            Err(_) => self.pending.len(),
        };
        let text = String::from_utf8_lossy(&self.pending[..complete]).into_owned();
        self.pending.drain(..complete);
        text
    }
}

/// Strips escape sequences such as colors. Both fm and Codex color their errors even when not
/// writing to a terminal.
fn strip_ansi(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            plain.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    plain
}

/// Reads line by line, replacing invalid UTF-8 per line so that a single bad line does not stop the
/// relay.
fn for_each_line(reader: impl Read, mut on_line: impl FnMut(String)) {
    let mut reader = BufReader::new(reader);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&buffer);
        let line = line.trim_end_matches(['\n', '\r']);
        if !line.trim().is_empty() {
            on_line(line.to_string());
        }
    }
}

fn for_each_chunk(mut reader: impl Read, mut on_chunk: impl FnMut(String)) {
    let mut chunks = Utf8Chunks::default();
    let mut buffer = [0u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let text = chunks.push(&buffer[..read]);
                if !text.is_empty() {
                    on_chunk(text);
                }
            }
        }
    }
}

/// Arguments that start Claude Code in a mode that exchanges one line of JSON at a time.
///
/// When `inherit` is false (the default), neither the user's settings (`--setting-sources ""`) nor
/// MCP servers (`--strict-mcp-config`) are loaded. The user's settings include things that run
/// outside the sandbox (MCP tools, hooks, commands excluded from the sandbox). If they were loaded,
/// the write ban in `claude_settings` would not reach them.
fn claude_arguments(instructions: &str, cwd: &Path, model: &str, inherit: bool) -> Vec<String> {
    let settings = claude_settings(cwd);
    let mut arguments: Vec<String> = [
        "claude",
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        // Tool permissions are asked of the screen over standard input and output.
        "--permission-prompt-tool",
        "stdio",
        "--settings",
        &settings,
        // Ask the screen for permission even if the user's default is auto or similar.
        "--permission-mode",
        "default",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    if !instructions.is_empty() {
        arguments.extend(["--append-system-prompt".to_string(), instructions.to_string()]);
    }
    // If empty, leave it to Claude Code's default model.
    if !model.is_empty() {
        arguments.extend(["--model".to_string(), model.to_string()]);
    }
    if !inherit {
        arguments.extend(["--setting-sources", "", "--strict-mcp-config"].map(String::from));
        // It only talks about a clipboard item, so no built-in tools are given. Bash judged
        // read-only runs without approval, and the sandbox does not restrict reads either, so
        // instructions planted in pasted text could make it read local files. The conversation is
        // not kept on disk (so the text sent does not remain on the CLI side).
        arguments.extend(["--tools", "", "--no-session-persistence"].map(String::from));
    }
    arguments
}

/// Codex features turned off when it is not run with the user's usual settings. app-server always
/// reads the user's config file and permission rules (`~/.codex/rules`); there is no way to prevent
/// it. Codex runs commands that match the permission rules outside the sandbox, even in a read-only
/// sandbox (confirmed with `git switch -c` on 0.171). So the command execution tool itself is
/// turned off. Hooks, plugins, app integrations, browser and computer use, and subagents also run
/// outside the sandbox, so they are turned off too. Codex refuses to start when given an unknown
/// name (in a version where a name changed, it fails toward not starting rather than toward
/// loosening).
const CODEX_ISOLATED_FEATURES: [&str; 12] = [
    "shell_tool",
    "unified_exec",
    "code_mode_host",
    "hooks",
    "plugins",
    "remote_plugin",
    "apps",
    "browser_use",
    "computer_use",
    "in_app_browser",
    "multi_agent",
    "multi_agent_v2",
];

/// Codex's sandbox, instructions and model are passed by the screen in `thread/start` after
/// startup. `mcp_servers` are the names of the MCP servers to stop when the user's settings are not
/// loaded.
fn codex_arguments(inherit: bool, mcp_servers: &[String]) -> Vec<String> {
    let mut arguments: Vec<String> = ["codex", "app-server"].into_iter().map(String::from).collect();
    if inherit {
        return arguments;
    }
    for feature in CODEX_ISOLATED_FEATURES {
        arguments.extend(["--disable".to_string(), feature.to_string()]);
    }
    // The `notify` program in the config file runs outside the sandbox at the end of every turn,
    // even with hooks turned off.
    arguments.extend(["-c".to_string(), "notify=[]".to_string()]);
    // MCP servers remain even with the feature turned off or overridden with `mcp_servers={}`. Stop
    // them one by one by name.
    for server in mcp_servers {
        arguments.extend(["-c".to_string(), format!("mcp_servers.{server}.enabled=false")]);
    }
    arguments
}

/// Names of the MCP servers registered in Codex's config file. Empty if there is no config file. If
/// it cannot be read, or a name cannot be written in `-c`, return an error so that it does not
/// start with a server left running.
///
/// The config Codex actually reads may differ from what is read here (for example when the login
/// shell changes `CODEX_HOME`). A server left running is checked for after startup by the screen,
/// which asks Codex for its list of MCP servers (`requireNoMcpTools`).
fn codex_mcp_servers(config: &Path) -> Result<Vec<String>, String> {
    let text = match fs::read_to_string(config) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("Could not read the Codex settings: {error}")),
    };
    let table: toml::Table = text.parse().map_err(|error| format!("Could not read the Codex settings: {error}"))?;
    let Some(servers) = table.get("mcp_servers").and_then(toml::Value::as_table) else {
        return Ok(Vec::new());
    };
    let mut names = Vec::new();
    for name in servers.keys() {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(format!("Cannot turn off the Codex MCP server \"{name}\". Turn on \"Use my CLI settings\"."));
        }
        names.push(name.clone());
    }
    Ok(names)
}

/// Location of Codex's config file.
fn codex_config() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex")))
        .unwrap_or_default()
        .join("config.toml")
}

fn fm_arguments(transcript: &Path, resume: bool, instructions: &str) -> Vec<String> {
    let transcript = transcript.to_string_lossy().into_owned();
    // The prompt is passed on standard input. If a prompt argument is combined with standard input,
    // fm silently discards standard input.
    let mut arguments = vec!["respond".to_string(), "--save-transcript".to_string(), transcript.clone()];
    if resume {
        arguments.extend(["--resume".to_string(), transcript]);
    } else if !instructions.is_empty() {
        arguments.extend(["--instructions".to_string(), instructions.to_string()]);
    }
    arguments
}

/// The user's login shell.
fn login_shell() -> PathBuf {
    std::env::var_os("SHELL").map_or_else(|| PathBuf::from("/bin/zsh"), PathBuf::from)
}

/// Claude Code and Codex run on node. The PATH of this app, started from the input method, does not
/// include where the user installed commands, so they are started through the login shell to be
/// found on the user's PATH. Standard input and output are set aside before the shell's config
/// files are loaded, so that anything they print does not mix into the JSON. The command and
/// arguments are passed as `"$@"`, so the shell does not interpret them.
///
/// The script below is written for sh, so zsh is used for shells it does not work in (fish and the
/// like). Started directly, the command would never be found on this app's PATH.
fn login_shell_command(shell: &Path, cwd: &Path, arguments: &[String]) -> Command {
    let known = matches!(shell.file_name().and_then(|name| name.to_str()), Some("zsh" | "bash" | "ksh" | "sh"));
    let shell = if known { shell } else { Path::new("/bin/zsh") };
    let mut command = Command::new("/bin/sh");
    command
        .args([
            "-c",
            concat!(
                "exec 3>&1 4>&2 5<&0 1>/dev/null 2>/dev/null </dev/null; ",
                "s=$1; shift; ",
                "if \"$s\" -lic ': >&3' </dev/null; then f=-lic; else f=-lc; fi; ",
                "exec \"$s\" \"$f\" 'cd -- \"$1\" 2>&4 || exit 1; shift; exec \"$@\" 0<&5 1>&3 2>&4 3>&- 4>&- 5<&-' stashling \"$@\""
            ),
            "stashling",
        ])
        .arg(shell)
        .arg(cwd)
        .args(arguments)
        .current_dir(cwd);
    command
}

enum Output {
    /// One line of JSON. Standard error is also passed to the screen as it arrives.
    Lines,
    /// The answer text as is. Standard error is passed to the screen only when it ends in failure.
    Text,
}

impl Agents {
    /// Starts a child process, adds it to the list, and starts relaying its output. If `input` is
    /// given, it is written to standard input, which is then closed.
    fn launch(
        &self,
        id: u32,
        generation: u64,
        mut command: Command,
        output: Output,
        input: Option<String>,
        sink: Sink,
    ) -> Result<(), String> {
        let state = &self.0;
        fs::create_dir_all(&state.cwd).map_err(|error| format!("Could not create the working folder: {error}"))?;
        // Hold the lock from checking the generation until the process is in the list. If stopping
        // everything ran between starting the process and adding it, the process, not yet in the
        // list, could not be stopped.
        let (stdin, stdout, stderr) = {
            let mut processes = state.processes.lock().expect("agent lock");
            if generation != processes.generation {
                return Err("The chat was restarted".into());
            }
            if processes.map.contains_key(&id) {
                return Err(format!("agent process {id} already exists"));
            }
            if processes.stopped.contains(&id) {
                return Err("Stopped before it started".into());
            }
            processes.highest_id = processes.highest_id.max(id);
            #[cfg(unix)]
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
            let mut child = command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|error| format!("Could not start the AI: {error}"))?;
            let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take())
            else {
                send_sigterm(&child);
                reap(child);
                return Err("Could not open the AI's standard input/output".into());
            };
            let stdin = Arc::new(Mutex::new(stdin));
            processes.map.insert(
                id,
                Process {
                    child,
                    stdin: input.is_none().then(|| Arc::clone(&stdin)),
                },
            );
            (stdin, stdout, stderr)
        };

        if let Some(input) = input {
            // Close it once written (drop `stdin`). Otherwise fm keeps waiting for the end of
            // input.
            thread::spawn(move || {
                let mut stdin = stdin.lock().expect("stdin lock");
                let _ = stdin.write_all(input.as_bytes());
            });
        }

        let live = matches!(output, Output::Lines);
        let report = Arc::clone(&sink);
        let errors = thread::spawn(move || {
            let mut kept = Vec::new();
            for_each_line(stderr, |line| {
                if live {
                    report(Event::Stderr {
                        id,
                        line: strip_ansi(&line),
                    });
                } else {
                    kept.push(line);
                }
            });
            kept
        });

        let state = Arc::clone(&self.0);
        thread::spawn(move || {
            match output {
                Output::Lines => for_each_line(stdout, |line| sink(Event::Line { id, line })),
                Output::Text => for_each_chunk(stdout, |text| sink(Event::Chunk { id, text })),
            }
            // The process may still be running after standard output closes. Keep it in the list,
            // so it can be stopped, until it is confirmed to have exited, and end it from here once
            // the grace period passes.
            let deadline = Instant::now() + EXIT_TIMEOUT;
            let code = loop {
                let mut processes = state.processes.lock().expect("agent lock");
                // If it is not in the list, the side that stopped it is cleaning up. Do not send an
                // exit notification either.
                let Some(process) = processes.map.get_mut(&id) else {
                    return;
                };
                match process.child.try_wait() {
                    Ok(Some(status)) => {
                        let group = process.child.id();
                        processes.map.remove(&id);
                        // Even a CLI that exited on its own may leave tools or MCP servers in the
                        // group. Removing it from the list leaves no way to stop them, so start
                        // cleaning up here.
                        processes.reaping.retain(|handle| !handle.is_finished());
                        processes.reaping.push(thread::spawn(move || end_group(group)));
                        break status.code();
                    }
                    Ok(None) if Instant::now() < deadline => {}
                    _ => {
                        if let Some(process) = processes.map.remove(&id) {
                            terminate(&mut processes, process);
                        }
                        break None;
                    }
                }
                drop(processes);
                thread::sleep(Duration::from_millis(50));
            };
            // Buffered standard error is passed only when a text exchange ends in failure. For JSON
            // exchanges it was already passed as it arrived, so do not wait for standard error to
            // close (it does not close while a grandchild process holds it).
            if !live && code != Some(0) {
                for line in errors.join().unwrap_or_default() {
                    sink(Event::Stderr {
                        id,
                        line: strip_ansi(&line),
                    });
                }
            }
            sink(Event::Exit { id, code });
        });
        Ok(())
    }
}

/// Starts Claude Code or Codex. `instructions` is appended to Claude Code's system prompt, and
/// `model` becomes Claude Code's model (for Codex, the screen passes both in `thread/start`). When
/// `inherit` is false (the default), it starts isolated from the user's CLI settings: Claude Code
/// does not load them, and Codex reads its config file but the features that come from it are off.
#[tauri::command]
pub async fn agent_start(
    app: AppHandle,
    id: u32,
    generation: u64,
    agent: Agent,
    instructions: String,
    model: String,
    inherit: bool,
) -> Result<(), String> {
    let agents = app.state::<Agents>();
    let arguments = match agent {
        // The settings get the real path. With a path through a link, the sandbox's ban does not
        // apply.
        Agent::Claude => claude_arguments(&instructions, &agents.working_directory()?, model.trim(), inherit),
        Agent::Codex if inherit => codex_arguments(true, &[]),
        Agent::Codex => codex_arguments(false, &codex_mcp_servers(&codex_config())?),
    };
    let command = login_shell_command(&login_shell(), &agents.0.cwd, &arguments);
    agents.launch(id, generation, command, Output::Lines, None, window_sink(&app))
}

/// Sends one message to fm. The answer arrives as `agent_chunk`, and `agent_exit` arrives when it
/// ends. While `conversation` stays the same, it continues the previous conversation.
#[tauri::command]
pub async fn agent_respond(
    app: AppHandle,
    id: u32,
    generation: u64,
    conversation: u32,
    prompt: String,
    instructions: String,
) -> Result<(), String> {
    let agents = app.state::<Agents>();
    let command = agents.fm_command(conversation, &instructions)?;
    agents.launch(id, generation, command, Output::Text, Some(prompt), window_sink(&app))
}

/// Writes one line of JSON to standard input. The JSON is built by the screen.
#[tauri::command]
pub async fn agent_write(app: AppHandle, id: u32, line: String) -> Result<(), String> {
    app.state::<Agents>().write(id, &line)
}

#[tauri::command]
pub async fn agent_stop(app: AppHandle, id: u32, generation: u64) -> Result<(), String> {
    app.state::<Agents>().stop(id, generation);
    Ok(())
}

// The chat is off on Windows, and these start the processes through /bin/sh.
#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn claude_runs_sandboxed_and_asks_for_permissions() {
        // Arrange / Act
        let arguments =
            claude_arguments("指示", Path::new("/Users/me/Application Support/textpad"), "claude-sonnet-5-5", false);
        let default_model = claude_arguments("指示", Path::new("/tmp"), "", false);

        // Assert
        let settings = arguments
            .windows(2)
            .find(|pair| pair[0] == "--settings")
            .map(|pair| serde_json::from_str::<serde_json::Value>(&pair[1]).expect("settings are JSON"))
            .expect("settings are passed");
        assert_eq!(settings["sandbox"]["enabled"], true);
        assert_eq!(settings["sandbox"]["failIfUnavailable"], true);
        assert_eq!(settings["sandbox"]["allowUnsandboxedCommands"], false);
        assert_eq!(settings["sandbox"]["autoAllowBashIfSandboxed"], false);
        // The backup folder cannot be rewritten even with the user's permission rules.
        assert_eq!(
            settings["sandbox"]["filesystem"]["denyWrite"],
            serde_json::json!(["/Users/me/Application Support/textpad"])
        );
        assert_eq!(
            settings["permissions"]["deny"],
            serde_json::json!(["Edit(//Users/me/Application Support/textpad/**)"])
        );
        assert!(arguments.windows(2).any(|pair| pair == ["--permission-prompt-tool", "stdio"]));
        assert!(arguments.windows(2).any(|pair| pair == ["--permission-mode", "default"]));
        assert!(arguments.windows(2).any(|pair| pair == ["--append-system-prompt", "指示"]));
        assert!(arguments.windows(2).any(|pair| pair == ["--model", "claude-sonnet-5-5"]));
        assert!(!default_model.iter().any(|argument| argument == "--model"));
        assert!(!arguments.iter().any(|argument| argument.contains("dangerously")));
    }

    #[cfg(unix)]
    #[test]
    fn terminating_kills_group_members_that_ignore_sigterm_after_the_leader_exits() {
        // Arrange: the leader exits on SIGTERM; its child ignores SIGTERM (and passes that to sleep)
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "sh -c 'trap \"\" TERM; sleep 30' & wait"]);
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let child = command.spawn().expect("sh starts");
        let group = child.id();
        thread::sleep(Duration::from_millis(300));

        // Act
        send_sigterm(&child);
        reap(child);

        // Assert: killed members can linger as zombies until launchd reaps them
        let deadline = Instant::now() + Duration::from_secs(2);
        while group_alive(group) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!group_alive(group), "the SIGTERM-ignoring member was left running");
    }

    #[cfg(unix)]
    #[test]
    fn ending_a_group_stops_what_a_cli_left_behind_when_it_exited_on_its_own() {
        // Arrange: the leader exits at once, leaving a SIGTERM-ignoring background process
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "sh -c 'trap \"\" TERM; sleep 30' >/dev/null 2>&1 & exit 0"]);
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn().expect("sh starts");
        let group = child.id();
        child.wait().expect("the leader exits");
        thread::sleep(Duration::from_millis(200));
        assert!(group_alive(group), "the background process should still be running");

        // Act
        end_group(group);

        // Assert: killed members can linger as zombies until launchd reaps them
        let deadline = Instant::now() + Duration::from_secs(2);
        while group_alive(group) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!group_alive(group), "the left-behind process was not stopped");
    }

    #[test]
    fn claude_reads_the_users_settings_and_mcp_servers_only_when_asked_to() {
        let has = |arguments: &[String], flag: &str| arguments.iter().any(|argument| argument == flag);

        let isolated = claude_arguments("", Path::new("/tmp"), "", false);
        let inherited = claude_arguments("", Path::new("/tmp"), "", true);

        assert!(isolated.windows(2).any(|pair| pair == ["--setting-sources", ""]));
        assert!(has(&isolated, "--strict-mcp-config"));
        assert!(!has(&inherited, "--setting-sources") && !has(&inherited, "--strict-mcp-config"));
        // By default, it gets no tools and the conversation is not saved.
        assert!(isolated.windows(2).any(|pair| pair == ["--tools", ""]));
        assert!(has(&isolated, "--no-session-persistence"));
        assert!(!has(&inherited, "--tools") && !has(&inherited, "--no-session-persistence"));
        // Either way, the write ban on the backup folder is passed.
        assert!(has(&isolated, "--settings") && has(&inherited, "--settings"));
    }

    #[test]
    fn codex_runs_no_commands_and_no_mcp_servers_unless_the_users_settings_are_asked_for() {
        // Arrange
        let servers = vec!["node_repl".to_string(), "memento-mcp".to_string()];

        // Act
        let isolated = codex_arguments(false, &servers);
        let inherited = codex_arguments(true, &servers);

        // Assert
        for feature in ["shell_tool", "unified_exec", "code_mode_host", "hooks", "plugins", "multi_agent_v2"] {
            assert!(isolated.windows(2).any(|pair| pair == ["--disable", feature]), "{feature}");
        }
        assert!(isolated.windows(2).any(|pair| pair == ["-c", "notify=[]"]));
        assert!(isolated.windows(2).any(|pair| pair == ["-c", "mcp_servers.node_repl.enabled=false"]));
        assert!(isolated.windows(2).any(|pair| pair == ["-c", "mcp_servers.memento-mcp.enabled=false"]));
        assert_eq!(inherited, ["codex", "app-server"]);
    }

    #[test]
    fn the_mcp_servers_of_codex_are_read_from_its_config() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("stashling-codex-config-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("directory");
        let config = dir.join("config.toml");
        fs::write(
            &config,
            "model = \"gpt\"\n[mcp_servers.node_repl]\ncommand = \"node\"\n[mcp_servers.node_repl.env]\nA = \"1\"\n[mcp_servers.memento-mcp]\ncommand = \"x\"\n",
        )
        .expect("written");
        let odd = dir.join("odd.toml");
        fs::write(&odd, "[mcp_servers.\"a b\"]\ncommand = \"x\"\n").expect("written");
        let broken = dir.join("broken.toml");
        fs::write(&broken, "[mcp_servers").expect("written");

        // Act / Assert
        let mut names = codex_mcp_servers(&config).expect("parsed");
        names.sort();
        assert_eq!(names, ["memento-mcp", "node_repl"]);
        assert_eq!(codex_mcp_servers(&dir.join("missing.toml")), Ok(Vec::new()));
        // With a name that cannot be stopped or a config that cannot be read, do not start with a
        // server left running.
        assert!(codex_mcp_servers(&odd).is_err());
        assert!(codex_mcp_servers(&broken).is_err());
    }

    #[test]
    fn fm_takes_instructions_only_when_the_conversation_starts() {
        let transcript = Path::new("/tmp/chat/3.json");

        let first = fm_arguments(transcript, false, "指示");
        let later = fm_arguments(transcript, true, "指示");

        assert_eq!(first, ["respond", "--save-transcript", "/tmp/chat/3.json", "--instructions", "指示"]);
        assert_eq!(later, ["respond", "--save-transcript", "/tmp/chat/3.json", "--resume", "/tmp/chat/3.json"]);
    }

    #[test]
    fn a_character_split_between_reads_is_joined() {
        // Arrange
        let bytes = "猫は静か".as_bytes();
        let mut chunks = Utf8Chunks::default();

        // Act: cut in the middle of "は" (at the 4th byte).
        let first = chunks.push(&bytes[..4]);
        let second = chunks.push(&bytes[4..]);

        // Assert
        assert_eq!(first, "猫");
        assert_eq!(second, "は静か");
    }

    #[test]
    fn invalid_bytes_do_not_hold_back_the_text_after_them() {
        let mut chunks = Utf8Chunks::default();

        let text = chunks.push(b"a\xffb");

        assert_eq!(text, "a\u{fffd}b");
    }

    #[test]
    fn colors_are_removed_from_error_lines() {
        assert_eq!(strip_ansi("\u{1b}[38;2;255;107;128mfailed\u{1b}[0m"), "failed");
    }

    #[test]
    fn the_agent_starts_through_the_login_shell_without_shell_parsing() {
        // Arrange
        let arguments = vec!["claude".to_string(), "a b; rm -rf /".to_string()];

        // Act
        let command = login_shell_command(Path::new("/bin/zsh"), Path::new("/tmp/work dir"), &arguments);

        // Assert: the arguments are not embedded in the shell string and are passed as positional
        // arguments.
        let passed: Vec<String> = command.get_args().map(|argument| argument.to_string_lossy().into_owned()).collect();
        assert_eq!(&passed[passed.len() - 3..], ["/tmp/work dir", "claude", "a b; rm -rf /"]);
        assert!(!passed[1].contains("rm -rf"));
    }

    /// A receiver that collects events.
    fn collector() -> (Sink, Arc<Mutex<Vec<Event>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let collected = Arc::clone(&events);
        let sink: Sink = Arc::new(move |event| collected.lock().expect("events lock").push(event));
        (sink, events)
    }

    /// Waits until an event matching the condition arrives and returns the events received until
    /// then.
    fn wait_for(events: &Arc<Mutex<Vec<Event>>>, found: impl Fn(&Event) -> bool) -> Vec<Event> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let seen = events.lock().expect("events lock").clone();
            if seen.iter().any(&found) {
                return seen;
            }
            assert!(Instant::now() < deadline, "the event did not arrive: {seen:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn exited(event: &Event) -> bool {
        matches!(event, Event::Exit { .. })
    }

    fn agents(name: &str) -> (Agents, PathBuf) {
        let dir = std::env::temp_dir().join(format!("stashling-agent-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        (Agents::new(dir.clone()), dir)
    }

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_line_written_to_the_process_comes_back_as_an_event() {
        // Arrange: start a process that echoes back the lines written to it, through the login
        // shell.
        let (agents, dir) = agents("lines");
        let (sink, events) = collector();
        let command = login_shell_command(Path::new("/bin/sh"), &dir, &["cat".to_string()]);
        agents.launch(1, 0, command, Output::Lines, None, sink).expect("launched");

        // Act
        agents.write(1, r#"{"type":"user"}"#).expect("written");
        let seen = wait_for(&events, |event| matches!(event, Event::Line { .. }));
        agents.stop(1, 0);

        // Assert
        assert_eq!(
            seen,
            [Event::Line {
                id: 1,
                line: r#"{"type":"user"}"#.to_string()
            }]
        );
        assert!(agents.write(1, "{}").is_err(), "a stopped process takes no more input");
        agents.stop_all_and_wait();
        assert!(!events.lock().expect("events lock").iter().any(exited), "a stopped process reports no exit");
    }

    #[test]
    fn the_process_starts_in_the_working_directory() {
        let (agents, dir) = agents("cwd");
        let (sink, events) = collector();
        let command = login_shell_command(Path::new("/bin/sh"), &dir, &["pwd".to_string()]);

        agents.launch(1, 0, command, Output::Lines, None, sink).expect("launched");
        let seen = wait_for(&events, exited);

        // Output from the shell's config files does not mix in; only the command's output arrives.
        let [Event::Line { line, .. }, Event::Exit { code: Some(0), .. }] = seen.as_slice() else {
            panic!("unexpected events: {seen:?}");
        };
        assert_eq!(
            fs::canonicalize(line).expect("printed directory"),
            fs::canonicalize(&dir).expect("working directory")
        );
    }

    #[test]
    fn text_output_is_passed_on_and_errors_are_reported_when_the_process_fails() {
        // Arrange: a process that writes its standard input back as the answer, writes an error,
        // and fails.
        let (agents, _) = agents("text-failure");
        let (sink, events) = collector();
        let command = shell("cat; echo 'model unavailable' >&2; exit 3");

        // Act
        agents
            .launch(1, 0, command, Output::Text, Some("猫は静か".to_string()), sink)
            .expect("launched");
        let seen = wait_for(&events, exited);

        // Assert: input is closed so cat ends, and the error arrives before the exit notification.
        assert_eq!(
            seen,
            [
                Event::Chunk {
                    id: 1,
                    text: "猫は静か".to_string()
                },
                Event::Stderr {
                    id: 1,
                    line: "model unavailable".to_string()
                },
                Event::Exit { id: 1, code: Some(3) },
            ]
        );
    }

    #[test]
    fn stderr_of_a_successful_text_run_is_not_shown() {
        let (agents, _) = agents("text-success");
        let (sink, events) = collector();
        let command = shell("printf answer; echo 'Transcript saved' >&2");

        agents.launch(1, 0, command, Output::Text, Some(String::new()), sink).expect("launched");
        let seen = wait_for(&events, exited);

        assert_eq!(
            seen,
            [
                Event::Chunk {
                    id: 1,
                    text: "answer".to_string()
                },
                Event::Exit { id: 1, code: Some(0) },
            ]
        );
    }

    #[test]
    fn a_start_that_arrives_after_its_stop_is_refused() {
        // Arrange: the stop request arrives before the start request.
        let (agents, _) = agents("stop-first");
        let (sink, events) = collector();
        agents.stop(1, 0);
        let counted = agents.0.processes.lock().expect("agent lock").highest_id;

        // Act
        let late = agents.launch(1, 0, shell("echo started"), Output::Lines, None, Arc::clone(&sink));
        let other = agents.launch(2, 0, shell("echo started"), Output::Lines, None, sink);

        // Assert: the stopped number is not started and the other numbers are. The stopped number
        // also counts as used.
        assert!(late.is_err());
        assert!(other.is_ok());
        assert_eq!(counted, 1);
        let seen = wait_for(&events, exited);
        assert!(seen.iter().all(|event| !matches!(event, Event::Line { id: 1, .. })), "{seen:?}");
    }

    #[test]
    fn an_unknown_login_shell_is_replaced_by_zsh() {
        let arguments = vec!["claude".to_string()];

        let command = login_shell_command(Path::new("/opt/homebrew/bin/fish"), Path::new("/tmp"), &arguments);

        let passed: Vec<String> = command.get_args().map(|argument| argument.to_string_lossy().into_owned()).collect();
        assert_eq!(&passed[passed.len() - 3..], ["/bin/zsh", "/tmp", "claude"]);
    }

    #[test]
    fn colors_are_removed_from_the_errors_of_a_json_process() {
        let (agents, _) = agents("stderr-colors");
        let (sink, events) = collector();
        let command = shell("printf '\\033[31mERROR\\033[0m tool disabled\\n' >&2");

        agents.launch(1, 0, command, Output::Lines, None, sink).expect("launched");
        let seen = wait_for(&events, exited);

        assert_eq!(
            seen.first(),
            Some(&Event::Stderr {
                id: 1,
                line: "ERROR tool disabled".to_string()
            })
        );
    }

    #[test]
    fn a_json_process_reports_its_exit_while_a_grandchild_keeps_stderr_open() {
        // Arrange: exit with a failure, leaving a grandchild process that holds standard error.
        // Standard output is not passed to the grandchild.
        let (agents, _) = agents("grandchild");
        let (sink, events) = collector();
        let command = shell("(sleep 5 >/dev/null) & exit 3");

        // Act
        let started = Instant::now();
        agents.launch(1, 0, command, Output::Lines, None, sink).expect("launched");
        let seen = wait_for(&events, exited);

        // Assert: the exit arrives without waiting for the grandchild to end.
        assert_eq!(seen, [Event::Exit { id: 1, code: Some(3) }]);
        assert!(started.elapsed() < Duration::from_secs(4));
        agents.stop_all_and_wait();
    }

    #[test]
    fn a_start_requested_before_a_reset_is_refused() {
        // Arrange
        let (agents, _) = agents("reset");
        let (sink, events) = collector();
        agents
            .launch(1, 0, shell("sleep 30"), Output::Lines, None, Arc::clone(&sink))
            .expect("launched");

        // Act: the screen reloads. A start request sent by the previous screen arrives afterwards.
        let reset = agents.reset();
        let late = agents.launch(2, 0, shell("sleep 30"), Output::Lines, None, sink);

        // Assert
        assert_eq!((reset.highest_id, reset.generation), (1, 1));
        assert!(late.is_err());
        agents.stop_all_and_wait();
        assert!(events.lock().expect("events lock").is_empty());
    }

    #[test]
    fn a_stop_sent_before_a_reset_does_not_reach_a_process_started_after_it() {
        // Arrange: a process started after the screen reloaded.
        let (agents, _) = agents("stale-stop");
        let (sink, _) = collector();
        let generation = agents.reset().generation;
        agents
            .launch(1, generation, shell("cat"), Output::Lines, None, sink)
            .expect("launched");

        // Act: a stop request sent by the screen before it reloaded arrives late.
        agents.stop(1, generation - 1);
        let after_stale_stop = agents.write(1, "{}");
        agents.stop(1, generation);
        let after_stop = agents.write(1, "{}");

        // Assert
        assert!(after_stale_stop.is_ok());
        assert!(after_stop.is_err());
        agents.stop_all_and_wait();
    }

    #[test]
    fn quitting_does_not_wait_for_a_process_that_ignores_the_request_to_stop() {
        let (agents, _) = agents("quit");
        let (sink, _) = collector();
        agents
            .launch(1, 0, shell("trap '' TERM; sleep 30"), Output::Lines, None, sink)
            .expect("launched");
        // Wait until the trap takes effect.
        thread::sleep(Duration::from_millis(300));

        let started = Instant::now();
        agents.stop_all_and_wait();

        assert!(started.elapsed() < EXIT_TIMEOUT * 2 + Duration::from_secs(1));
    }

    /// Checks with a real shell that output from config files does not mix in, even through the
    /// user's login shell.
    #[test]
    #[ignore = "reads the login shell's startup files"]
    fn the_real_login_shell_adds_nothing_to_the_output() {
        let (agents, dir) = agents("login-shell");
        let (sink, events) = collector();
        let command = login_shell_command(&login_shell(), &dir, &["pwd".to_string()]);

        agents.launch(1, 0, command, Output::Lines, None, sink).expect("launched");
        let seen = wait_for(&events, exited);

        assert!(
            matches!(seen.as_slice(), [Event::Line { .. }, Event::Exit { code: Some(0), .. }]),
            "unexpected events: {seen:?}"
        );
    }

    /// Checks with the real fm that the second message continues the first.
    #[test]
    #[ignore = "runs Apple's on-device model through the fm command"]
    fn fm_continues_the_conversation_from_its_transcript() {
        // Arrange
        let (agents, _) = agents("fm");
        let answer = |id: u32, prompt: &str| {
            let (sink, events) = collector();
            let command = agents.fm_command(7, "Answer with the single word only.").expect("command");
            agents
                .launch(id, 0, command, Output::Text, Some(prompt.to_string()), sink)
                .expect("launched");
            let seen = wait_for(&events, exited);
            assert_eq!(seen.last(), Some(&Event::Exit { id, code: Some(0) }), "{seen:?}");
            seen.iter()
                .filter_map(|event| match event {
                    Event::Chunk { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<String>()
        };

        // Act
        let first = answer(1, "Remember this code word: zebra. Reply with OK.");
        let second = answer(2, "What was the code word?");

        // Assert
        assert!(!first.trim().is_empty());
        assert!(second.to_lowercase().contains("zebra"), "second answer: {second}");
        agents.stop_all_and_wait();
        assert!(!agents.transcript(7).exists(), "the transcript is removed on quit");
    }
}
