use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use aura_core::status::{Parser as AgentParser, Status};
use base64::Engine as _;
use eframe::egui::{self, Color32, Key};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize};

const SCROLLBACK_LIMIT: usize = 10_000;
const DOUBLE_CLICK_MS: u128 = 420;
const AUTO_SCROLL_INTERVAL_MS: u128 = 32;

#[derive(Default)]
struct TerminalCallbacks {
    pending: Vec<u8>,
    window_title: Option<String>,
    clipboard_copy: Option<String>,
    bell_at: Option<Instant>,
}

impl vt100::Callbacks for TerminalCallbacks {
    fn audible_bell(&mut self, _: &mut vt100::Screen) {
        self.bell_at = Some(Instant::now());
    }

    fn visual_bell(&mut self, _: &mut vt100::Screen) {
        self.bell_at = Some(Instant::now());
    }

    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        let text = String::from_utf8_lossy(title).trim().to_owned();
        self.window_title = (!text.is_empty()).then_some(text);
    }

    fn copy_to_clipboard(&mut self, _: &mut vt100::Screen, _ty: &[u8], data: &[u8]) {
        if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(data) {
            if let Ok(text) = String::from_utf8(decoded) {
                if !text.is_empty() {
                    self.clipboard_copy = Some(text);
                }
            }
        }
    }

    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        prefix: Option<u8>,
        intermediate: Option<u8>,
        params: &[&[u16]],
        command: char,
    ) {
        let parameter = match params {
            [] => 0,
            [[value]] => *value,
            _ => return,
        };
        match (prefix, intermediate, parameter, command) {
            (None, None, 0, 'c') => self.pending.extend(b"\x1b[?1;2c"),
            (Some(b'>'), None, 0, 'c') => self.pending.extend(b"\x1b[>0;0;0c"),
            (None, None, 5, 'n') => self.pending.extend(b"\x1b[0n"),
            (None | Some(b'?'), None, 6, 'n') => {
                let (row, col) = screen.cursor_position();
                let (_, cols) = screen.size();
                let private = if prefix.is_some() { "?" } else { "" };
                let _ = write!(
                    self.pending,
                    "\x1b[{private}{};{}R",
                    row + 1,
                    col.saturating_add(1).min(cols)
                );
            }
            _ => {}
        }
    }
}

fn max_scrollback(vt: &mut vt100::Screen) -> usize {
    let saved = vt.scrollback();
    vt.set_scrollback(usize::MAX);
    let max = vt.scrollback();
    vt.set_scrollback(saved);
    max
}

fn process_preserving_scroll_count(
    parser: &mut vt100::Parser<TerminalCallbacks>,
    total_scrolled: &mut usize,
    bytes: &[u8],
) -> usize {
    let was_alt = parser.screen().alternate_screen();
    let was_sb = parser.screen().scrollback();
    let old_max = max_scrollback(parser.screen_mut());

    // When scrolled at 0 and the scrollback buffer is already saturated at SCROLLBACK_LIMIT,
    // probing temporarily at half-capacity lets vt100 tell us the exact number of lines pushed.
    let probing = !was_alt && was_sb == 0 && old_max >= SCROLLBACK_LIMIT;
    let probe_base = SCROLLBACK_LIMIT / 2;
    if probing {
        parser.screen_mut().set_scrollback(probe_base);
    }

    parser.process(bytes);

    let pushed = if was_alt || parser.screen().alternate_screen() {
        0
    } else if probing {
        let after = parser.screen().scrollback();
        parser.screen_mut().set_scrollback(0);
        after.saturating_sub(probe_base)
    } else if was_sb > 0 {
        let after_sb = parser.screen().scrollback();
        let after_max = max_scrollback(parser.screen_mut());
        if after_max > old_max {
            after_max - old_max
        } else {
            after_sb.saturating_sub(was_sb)
        }
    } else {
        let after_max = max_scrollback(parser.screen_mut());
        after_max.saturating_sub(old_max)
    };

    *total_scrolled = total_scrolled.saturating_add(pushed);
    max_scrollback(parser.screen_mut())
}

struct Screen {
    parser: vt100::Parser<TerminalCallbacks>,
    agent: AgentParser,
    exited: bool,
    last_output: Instant,
    revision: u64,
    total_scrolled: usize,
    cached_max_scrollback: usize,
    window_title: Option<String>,
    pending_clipboard: Option<String>,
    bell_at: Option<Instant>,
}

/// Absolute line-and-column coordinate anchored against scrollback history:
/// `abs_row = total_scrolled as isize - sb as isize + screen_row as isize`.
pub type CellPoint = (isize, u16);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SelectMode {
    #[default]
    Char,
    Word,
    Line,
}

#[derive(Default)]
struct Selection {
    anchor: Option<CellPoint>,
    head: Option<CellPoint>,
    dragging: bool,
    mode: SelectMode,
    last_click: Option<(Instant, CellPoint, u8)>,
    auto_scroll_at: Option<Instant>,
}

impl Selection {
    fn clear(&mut self) {
        self.anchor = None;
        self.head = None;
        self.dragging = false;
        self.mode = SelectMode::Char;
        self.auto_scroll_at = None;
    }

    fn ordered(&self) -> Option<(CellPoint, CellPoint)> {
        let (a, b) = (self.anchor?, self.head?);
        Some(if a <= b { (a, b) } else { (b, a) })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchMatch {
    pub abs_row: isize,
    pub col: u16,
    pub len: u16,
}

/// Wraps a path so the shell reads it as one argument even when it has spaces or quotes.
pub fn quote_path(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

#[cfg(target_os = "linux")]
pub(crate) fn classify_agent_token(raw: &str) -> Option<&'static str> {
    let token = raw.trim();
    if token.is_empty() || token.starts_with('-') {
        return None;
    }
    let stem_match = |part: &str| -> Option<&'static str> {
        let s = part
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(part)
            .to_ascii_lowercase();
        let s = s
            .strip_suffix(".exe")
            .or_else(|| s.strip_suffix(".mjs"))
            .or_else(|| s.strip_suffix(".cjs"))
            .or_else(|| s.strip_suffix(".js"))
            .unwrap_or(&s);
        match s {
            "agy" | "antigravity" | "antigravity-cli" => Some("antigravity"),
            "claude" => Some("claude"),
            "aura" | "aura-code" => Some("aura"),
            "codex" => Some("codex"),
            "gemini" | "gemini-cli" => Some("gemini"),
            "opencode" | "opencode-ai" => Some("opencode"),
            "aider" => Some("aider"),
            "goose" => Some("goose"),
            "qwen" => Some("qwen"),
            "iflow" => Some("iflow"),
            "copilot" => Some("copilot"),
            "cursor-agent" => Some("cursor-agent"),
            "droid" => Some("droid"),
            "kiro" | "kiro-cli" => Some("kiro"),
            "crush" => Some("crush"),
            "amp" => Some("amp"),
            "hermes" | "hermes-agent" | "hermes-acp" => Some("hermes"),
            _ => None,
        }
    };
    if let Some(found) = stem_match(token) {
        return Some(found);
    }
    // Handle node / python wrappers where argv[1] is e.g. .../aura-code/dist/cli/index.js
    for segment in token.split(['/', '\\']) {
        let lower = segment.to_ascii_lowercase();
        match lower.as_str() {
            "aura-code" => return Some("aura"),
            "claude-code" => return Some("claude"),
            "gemini-cli" => return Some("gemini"),
            "antigravity" | "antigravity-cli" => return Some("antigravity"),
            "hermes-agent" => return Some("hermes"),
            "opencode" | "opencode-ai" => return Some("opencode"),
            _ => {}
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SavedAgentSession {
    pub agent: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub resume_cmd: String,
}

#[cfg(target_os = "linux")]
#[derive(Clone)]
struct DetectedAgent {
    agent: String,
    pid: u32,
    argv: Vec<String>,
}

fn is_valid_session_id_token(token: &str) -> bool {
    token.len() >= 6
        && token.len() <= 128
        && !token.starts_with('-')
        && token
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        && (token.contains('-') || token.chars().any(|ch| ch.is_ascii_digit()))
}

fn parse_flag_value(argv: &[String], flags: &[&str]) -> Option<String> {
    for (idx, arg) in argv.iter().enumerate() {
        for flag in flags {
            if arg == flag {
                if let Some(next) = argv.get(idx + 1) {
                    if is_valid_session_id_token(next) {
                        return Some(next.clone());
                    }
                }
            } else if let Some(rest) = arg.strip_prefix(&format!("{flag}=")) {
                if is_valid_session_id_token(rest) {
                    return Some(rest.to_owned());
                }
            }
        }
    }
    None
}

pub(crate) fn extract_aura_chat_id(text: &str) -> Option<String> {
    for line in text.lines().rev() {
        for prefix in ["chat ", "ask aura "] {
            let mut search_from = 0;
            while let Some(pos) = line[search_from..].find(prefix) {
                let start = search_from + pos + prefix.len();
                let token = line[start..]
                    .split(|ch: char| ch.is_whitespace() || ch == '│' || ch == '─')
                    .next()
                    .unwrap_or("");
                if is_valid_session_id_token(token) && token.contains('-') {
                    return Some(token.to_owned());
                }
                search_from = start;
            }
        }
    }
    None
}

pub(crate) fn extract_session_id_from_fd_path(agent: &str, fd_path: &str) -> Option<String> {
    let norm = fd_path.replace('\\', "/");
    match agent {
        "antigravity" => {
            if let Some(rest) = norm
                .split("/antigravity-cli/presence/")
                .nth(1)
                .and_then(|s| s.strip_suffix(".lock"))
            {
                if is_valid_session_id_token(rest) {
                    return Some(rest.to_owned());
                }
            }
            if let Some(rest) = norm
                .split("/antigravity-cli/conversations/")
                .nth(1)
                .and_then(|s| s.strip_suffix(".db"))
            {
                if is_valid_session_id_token(rest) {
                    return Some(rest.to_owned());
                }
            }
            None
        }
        "claude" => {
            let marker = "/.claude/projects/";
            let tail = norm.split(marker).nth(1)?;
            let file = tail.rsplit('/').next()?.strip_suffix(".jsonl")?;
            is_valid_session_id_token(file).then(|| file.to_owned())
        }
        "aura" => {
            let marker = "/.aura/sessions/";
            let tail = norm.split(marker).nth(1)?;
            let file = tail.rsplit('/').next()?;
            if file.ends_with(".run.json") {
                return None;
            }
            let id = file.strip_suffix(".json")?;
            is_valid_session_id_token(id).then(|| id.to_owned())
        }
        "codex" => {
            let marker = "/.codex/sessions/";
            let tail = norm.split(marker).nth(1)?;
            let stem = tail.rsplit('/').next()?.strip_suffix(".jsonl")?;
            if stem.len() >= 36 {
                let candidate = &stem[stem.len() - 36..];
                if candidate.chars().filter(|c| *c == '-').count() == 4
                    && is_valid_session_id_token(candidate)
                {
                    return Some(candidate.to_owned());
                }
            }
            None
        }
        _ => None,
    }
}

pub(crate) fn build_agent_resume_command(agent: &str, session_id: Option<&str>) -> Option<String> {
    match agent {
        "antigravity" => Some(match session_id {
            Some(id) => format!("agy --resume {}", quote_path(id)),
            None => "agy --continue".to_owned(),
        }),
        "aura" => Some(match session_id {
            Some(id) => format!("aura --chat-id {}", quote_path(id)),
            None => "aura --resume".to_owned(),
        }),
        "claude" => Some(match session_id {
            Some(id) => format!("claude --resume {}", quote_path(id)),
            None => "claude --continue".to_owned(),
        }),
        "codex" => Some(match session_id {
            Some(id) => format!("codex resume {}", quote_path(id)),
            None => "codex resume --last".to_owned(),
        }),
        "gemini" => Some(match session_id {
            Some(id) => format!("gemini --resume {}", quote_path(id)),
            None => "gemini --resume latest".to_owned(),
        }),
        "opencode" => Some(match session_id {
            Some(id) => format!("opencode --session {}", quote_path(id)),
            None => "opencode --continue".to_owned(),
        }),
        "hermes" => Some(match session_id {
            Some(id) => format!("hermes --resume {}", quote_path(id)),
            None => "hermes --resume latest".to_owned(),
        }),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
fn scan_proc_fds_for_session(agent: &str, pid: u32) -> Option<String> {
    let entries = std::fs::read_dir(format!("/proc/{pid}/fd")).ok()?;
    for entry in entries.flatten() {
        let Ok(target) = std::fs::read_link(entry.path()) else {
            continue;
        };
        if let Some(id) = extract_session_id_from_fd_path(agent, &target.to_string_lossy()) {
            return Some(id);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn scan_claude_session_file(pid: u32) -> Option<String> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from)?;
    let path = home.join(".claude").join("sessions").join(format!("{pid}.json"));
    let raw = std::fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let id = val.get("sessionId").and_then(|v| v.as_str())?;
    is_valid_session_id_token(id).then(|| id.to_owned())
}

#[cfg(target_os = "linux")]
fn detect_agent_process(pid: u32) -> Option<DetectedAgent> {
    fn children(pid: u32) -> Vec<u32> {
        let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
            return Vec::new();
        };
        tasks
            .flatten()
            .filter_map(|task| std::fs::read_to_string(task.path().join("children")).ok())
            .flat_map(|text| {
                text.split_whitespace()
                    .filter_map(|id| id.parse().ok())
                    .collect::<Vec<u32>>()
            })
            .collect()
    }
    fn proc_info(pid: u32) -> (Vec<String>, Vec<String>) {
        let mut names = Vec::new();
        let mut argv = Vec::new();
        if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
            let trimmed = comm.trim();
            if !trimmed.is_empty() {
                names.push(trimmed.to_owned());
            }
        }
        if let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) {
            names.push(exe.to_string_lossy().into_owned());
        }
        if let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) {
            for arg in cmdline
                .split(|byte| *byte == 0)
                .filter_map(|arg| std::str::from_utf8(arg).ok())
            {
                if !arg.is_empty() {
                    if names.len() < 8 {
                        names.push(arg.to_owned());
                    }
                    if argv.len() < 24 {
                        argv.push(arg.to_owned());
                    }
                }
            }
        }
        (names, argv)
    }
    let (mut level, mut seen) = (vec![pid], HashSet::new());
    for _ in 0..8 {
        let mut next = Vec::new();
        for parent in &level {
            for child in children(*parent) {
                if !seen.insert(child) {
                    continue;
                }
                let (names, argv) = proc_info(child);
                for name in &names {
                    if let Some(found) = classify_agent_token(name) {
                        return Some(DetectedAgent {
                            agent: found.to_owned(),
                            pid: child,
                            argv,
                        });
                    }
                }
                next.push(child);
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    None
}

/// Name of the first known agent program running anywhere below `pid`, if there is one.
#[cfg(target_os = "linux")]
fn agent_program(pid: u32) -> Option<String> {
    detect_agent_process(pid).map(|detected| detected.agent)
}

pub struct Terminal {
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    input: mpsc::SyncSender<Vec<u8>>,
    screen: Arc<Mutex<Screen>>,
    size: PtySize,
    selection: Selection,
    scroll_remainder: f32,
    smooth_offset_px: f32,
    dragging_scrollbar: bool,
    hovered_url: Option<(isize, u16, u16, String)>,
    search_query: String,
    search_matches: Vec<SearchMatch>,
    search_index: usize,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pid: Option<u32>,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    agent_pid: Option<u32>,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    agent_argv: Vec<String>,
    initial_cwd: Option<PathBuf>,
    agent: Option<String>,
    agent_checked: Option<Instant>,
}

impl Terminal {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn start(ctx: &egui::Context, size: PtySize) -> Result<Self, String> {
        Self::start_in(ctx, size, None, None)
    }

    pub fn start_in(
        ctx: &egui::Context,
        size: PtySize,
        cwd: Option<&Path>,
        prior_transcript: Option<&str>,
    ) -> Result<Self, String> {
        Self::start_in_with_session(ctx, size, cwd, prior_transcript, None)
    }

    pub fn start_in_with_session(
        ctx: &egui::Context,
        size: PtySize,
        cwd: Option<&Path>,
        prior_transcript: Option<&str>,
        saved_agent: Option<&SavedAgentSession>,
    ) -> Result<Self, String> {
        let pair = portable_pty::native_pty_system()
            .openpty(size)
            .map_err(|error| error.to_string())?;
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| error.to_string())?;
        let mut writer = pair
            .master
            .take_writer()
            .map_err(|error| error.to_string())?;
        let mut parser = vt100::Parser::new_with_callbacks(
            size.rows,
            size.cols,
            SCROLLBACK_LIMIT,
            TerminalCallbacks::default(),
        );
        let mut total_scrolled = 0_usize;
        let mut cached_max_scrollback = 0_usize;
        let resume_cmd = saved_agent
            .map(|s| s.resume_cmd.trim())
            .filter(|c| !c.is_empty())
            .map(str::to_owned);
        if prior_transcript.is_some_and(|s| !s.trim().is_empty()) || resume_cmd.is_some() {
            let mut seeded = String::from("\x1b[38;2;120;142;162m");
            if let Some(transcript) = prior_transcript.filter(|s| !s.trim().is_empty()) {
                for line in transcript.lines() {
                    seeded.push_str(line);
                    seeded.push_str("\r\n");
                }
            }
            let dir_hint = cwd
                .map(|p| format!(" · {}", p.display()))
                .unwrap_or_default();
            if let Some(cmd) = &resume_cmd {
                seeded.push_str(&format!(
                    "\x1b[38;2;0;229;255m── resuming {cmd}{dir_hint} ──\x1b[0m\r\n"
                ));
            } else {
                seeded.push_str(&format!(
                    "\x1b[38;2;0;229;255m── restored session{dir_hint} ──\x1b[0m\r\n"
                ));
            }
            cached_max_scrollback = process_preserving_scroll_count(
                &mut parser,
                &mut total_scrolled,
                seeded.as_bytes(),
            );
        }
        let screen = Arc::new(Mutex::new(Screen {
            parser,
            agent: AgentParser::default(),
            exited: false,
            last_output: Instant::now(),
            revision: 0,
            total_scrolled,
            cached_max_scrollback,
            window_title: None,
            pending_clipboard: None,
            bell_at: None,
        }));
        let (input, pending) = mpsc::sync_channel::<Vec<u8>>(64);
        std::thread::spawn(move || {
            for bytes in pending {
                if writer.write_all(&bytes).is_err() {
                    break;
                }
            }
        });
        let reply_input = input.clone();
        let output = Arc::clone(&screen);
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let mut buffer = [0; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        let mut screen = output.lock().unwrap();
                        let mut total_scrolled = screen.total_scrolled;
                        let max_sb = process_preserving_scroll_count(
                            &mut screen.parser,
                            &mut total_scrolled,
                            &buffer[..count],
                        );
                        screen.total_scrolled = total_scrolled;
                        screen.cached_max_scrollback = max_sb;
                        screen.agent.feed(&buffer[..count]);
                        screen.last_output = Instant::now();
                        screen.revision = screen.revision.wrapping_add(1);
                        let (replies, new_title, new_clip, new_bell) = {
                            let cb = screen.parser.callbacks_mut();
                            (
                                std::mem::take(&mut cb.pending),
                                cb.window_title.take(),
                                cb.clipboard_copy.take(),
                                cb.bell_at.take(),
                            )
                        };
                        if let Some(title) = new_title {
                            screen.window_title = Some(title);
                        }
                        if let Some(clip) = new_clip {
                            screen.pending_clipboard = Some(clip);
                        }
                        if let Some(bell) = new_bell {
                            screen.bell_at = Some(bell);
                        }
                        drop(screen);
                        if !replies.is_empty() {
                            let _ = reply_input.try_send(replies);
                        }
                        repaint.request_repaint();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            output.lock().unwrap().exited = true;
            repaint.request_repaint();
        });
        // ConPTY can request VT replies while the shell is opening.
        let mut command = CommandBuilder::new_default_prog();
        command.env("TERM", "xterm-256color");
        if let Some(dir) = cwd.filter(|d| d.is_dir()) {
            command.cwd(dir);
        }
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| error.to_string())?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let pid = child.process_id();
        let child_state = Arc::clone(&screen);
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let _ = child.wait();
            child_state.lock().unwrap().exited = true;
            repaint.request_repaint();
        });
        if let Some(cmd) = resume_cmd {
            let launch_input = input.clone();
            let launch_state = Arc::clone(&screen);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(120));
                if !launch_state.lock().unwrap().exited {
                    let _ = launch_input.send(format!(" {cmd}\r").into_bytes());
                }
            });
        }
        Ok(Self {
            master: pair.master,
            killer,
            input,
            screen,
            size,
            selection: Selection::default(),
            scroll_remainder: 0.0,
            smooth_offset_px: 0.0,
            dragging_scrollbar: false,
            hovered_url: None,
            search_query: String::new(),
            search_matches: Vec::new(),
            search_index: 0,
            pid,
            agent_pid: None,
            agent_argv: Vec::new(),
            initial_cwd: cwd.map(Path::to_path_buf),
            agent: saved_agent.map(|s| s.agent.clone()),
            agent_checked: saved_agent.map(|_| Instant::now()),
        })
    }

    pub fn refresh_agent(&mut self) -> Option<&str> {
        self.agent_checked = Some(Instant::now());
        #[cfg(target_os = "linux")]
        {
            if let Some(detected) = self.pid.and_then(detect_agent_process) {
                self.agent = Some(detected.agent);
                self.agent_pid = Some(detected.pid);
                self.agent_argv = detected.argv;
            } else {
                self.agent = None;
                self.agent_pid = None;
                self.agent_argv.clear();
            }
        }
        self.agent.as_deref()
    }

    /// Agent program running in this pane, rescanned at most every 750ms.
    pub fn agent(&mut self) -> Option<&str> {
        if self
            .agent_checked
            .is_none_or(|checked| checked.elapsed() >= Duration::from_millis(750))
        {
            self.refresh_agent();
        }
        self.agent.as_deref()
    }

    pub fn agent_session(&mut self) -> Option<SavedAgentSession> {
        self.refresh_agent();
        let agent = self.agent.clone()?;
        #[cfg(target_os = "linux")]
        let child_pid = self.agent_pid;
        #[cfg(target_os = "linux")]
        let argv = &self.agent_argv;
        #[cfg(not(target_os = "linux"))]
        let (child_pid, argv): (Option<u32>, &[String]) = (None, &[]);

        let mut session_id = match agent.as_str() {
            "antigravity" => parse_flag_value(argv, &["--resume", "--conversation", "-r"]),
            "claude" => parse_flag_value(argv, &["--resume", "-r", "--session-id"]),
            "aura" => parse_flag_value(argv, &["--chat-id", "--resume", "-r"]),
            "gemini" => parse_flag_value(argv, &["--resume", "-r"]),
            "opencode" => parse_flag_value(argv, &["--session", "-s"]),
            "hermes" => parse_flag_value(argv, &["--resume", "-r", "--continue", "-c"]),
            "codex" => argv
                .windows(2)
                .find(|w| w[0] == "resume" && is_valid_session_id_token(&w[1]))
                .map(|w| w[1].clone()),
            _ => None,
        };
        #[cfg(target_os = "linux")]
        if session_id.is_none() {
            if let Some(cpid) = child_pid {
                session_id = scan_proc_fds_for_session(&agent, cpid);
                if session_id.is_none() && agent == "claude" {
                    session_id = scan_claude_session_file(cpid);
                }
            }
        }
        if session_id.is_none() && agent == "aura" {
            let transcript = self.recent_transcript(120);
            session_id = extract_aura_chat_id(&transcript);
        }
        let resume_cmd = build_agent_resume_command(&agent, session_id.as_deref())?;
        Some(SavedAgentSession {
            agent,
            session_id,
            resume_cmd,
        })
    }

    pub fn idle_for(&self) -> Duration {
        self.screen.lock().unwrap().last_output.elapsed()
    }

    /// Monotonic counter bumped whenever PTY output arrives, letting callers skip
    /// cloning and hashing the screen buffer when nothing has been written.
    pub fn output_revision(&self) -> u64 {
        self.screen.lock().unwrap().revision
    }

    pub fn status(&self) -> Status {
        self.screen.lock().unwrap().agent.status
    }

    pub fn exited(&self) -> bool {
        self.screen.lock().unwrap().exited
    }

    pub fn contents(&self) -> String {
        self.screen.lock().unwrap().parser.screen().contents()
    }

    pub fn cwd(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        for candidate in [self.agent_pid, self.pid].into_iter().flatten() {
            if let Ok(path) = std::fs::read_link(format!("/proc/{candidate}/cwd")) {
                if path.is_dir() {
                    return Some(path.to_string_lossy().into_owned());
                }
            }
        }
        self.initial_cwd
            .as_ref()
            .filter(|d| d.is_dir())
            .map(|d| d.to_string_lossy().into_owned())
    }

    pub fn recent_transcript(&self, max_lines: usize) -> String {
        let mut state = self.screen.lock().unwrap();
        let total = state.total_scrolled;
        let vt = state.parser.screen_mut();
        let (rows, cols) = vt.size();
        if rows == 0 || cols == 0 || max_lines == 0 {
            return String::new();
        }
        let max_sb = max_scrollback(vt);
        let min_abs = total as isize - max_sb as isize;
        let max_abs = total as isize + (rows as isize) - 1;
        let start_abs = (max_abs + 1 - (max_lines + rows as usize) as isize).max(min_abs);
        let saved_sb = vt.scrollback();
        let mut lines = Vec::new();
        let mut cur = start_abs;
        while cur <= max_abs {
            let needed_sb = (total as isize - cur).clamp(0, max_sb as isize) as usize;
            vt.set_scrollback(needed_sb);
            let actual_sb = vt.scrollback() as isize;
            let mut progressed = false;
            for sr in 0..rows {
                let row_abs = total as isize - actual_sb + (sr as isize);
                if row_abs < cur {
                    continue;
                }
                if row_abs > max_abs {
                    break;
                }
                let text = vt.contents_between(sr, 0, sr, cols);
                lines.push(text.trim_end().to_owned());
                cur = row_abs + 1;
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
        vt.set_scrollback(saved_sb);
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        while lines.first().is_some_and(|l| l.trim().is_empty()) {
            lines.remove(0);
        }
        if lines.len() > max_lines {
            lines.drain(..lines.len() - max_lines);
        }
        lines.join("\n")
    }

    pub fn size(&self) -> PtySize {
        self.size
    }

    pub fn window_title(&self) -> Option<String> {
        self.screen.lock().unwrap().window_title.clone()
    }

    pub fn take_clipboard_request(&mut self) -> Option<String> {
        self.screen.lock().unwrap().pending_clipboard.take()
    }

    pub fn bell_flash(&self) -> f32 {
        let Some(at) = self.screen.lock().unwrap().bell_at else {
            return 0.0;
        };
        let elapsed = at.elapsed().as_secs_f32();
        (1.0 - elapsed / 0.35).clamp(0.0, 1.0)
    }

    pub fn scrollback(&self) -> (usize, usize) {
        let state = self.screen.lock().unwrap();
        (
            state.parser.screen().scrollback(),
            state.cached_max_scrollback,
        )
    }

    pub fn jump_to_bottom(&mut self) {
        let mut state = self.screen.lock().unwrap();
        state.parser.screen_mut().set_scrollback(0);
        self.scroll_remainder = 0.0;
        self.smooth_offset_px = 0.0;
    }

    pub fn scroll_to_fraction(&mut self, top_fraction: f32) {
        let mut state = self.screen.lock().unwrap();
        if state.parser.screen().alternate_screen() {
            return;
        }
        let max_sb = max_scrollback(state.parser.screen_mut());
        state.cached_max_scrollback = max_sb;
        if max_sb == 0 {
            return;
        }
        // top_fraction = 0.0 -> oldest line (max_sb); 1.0 -> live bottom (0)
        let target = ((1.0 - top_fraction.clamp(0.0, 1.0)) * max_sb as f32).round() as usize;
        state.parser.screen_mut().set_scrollback(target);
        self.smooth_offset_px = 0.0;
    }

    pub fn hovered_url(&self) -> Option<&str> {
        self.hovered_url.as_ref().map(|(_, _, _, url)| url.as_str())
    }

    pub fn clear_screen(&mut self) {
        self.selection.clear();
        let _ = self.input.try_send(b"\x0c".to_vec());
    }

    pub fn is_dragging(&self) -> bool {
        self.selection.dragging
    }

    pub fn resize(&mut self, size: PtySize) {
        if self.size != size && self.master.resize(size).is_ok() {
            self.size = size;
            self.selection.clear();
            let mut state = self.screen.lock().unwrap();
            state
                .parser
                .screen_mut()
                .set_size(size.rows, size.cols);
            state.cached_max_scrollback = max_scrollback(state.parser.screen_mut());
        }
    }

    fn abs_row_bounds(state: &Screen) -> (isize, isize) {
        let min_row = state.total_scrolled as isize - state.cached_max_scrollback as isize;
        let max_row = state.total_scrolled as isize + (self_rows(state) as isize) - 1;
        (min_row, max_row.max(min_row))
    }

    fn clamp_abs_point(state: &Screen, pt: CellPoint) -> CellPoint {
        let (min_row, max_row) = Self::abs_row_bounds(state);
        (pt.0.clamp(min_row, max_row), pt.1.min(state.parser.screen().size().1))
    }

    fn screen_to_abs(state: &Screen, pos: egui::Pos2, area: egui::Rect, cell: egui::Vec2) -> CellPoint {
        let rows = state.parser.screen().size().0.max(1);
        let cols = state.parser.screen().size().1;
        let relative = pos - area.min;
        let screen_row = (relative.y / cell.y)
            .floor()
            .clamp(0.0, f32::from(rows - 1)) as isize;
        let col = (relative.x / cell.x)
            .round()
            .clamp(0.0, f32::from(cols)) as u16;
        let sb = state.parser.screen().scrollback() as isize;
        let abs_row = state.total_scrolled as isize - sb + screen_row;
        Self::clamp_abs_point(state, (abs_row, col))
    }

    fn row_text_at(vt: &mut vt100::Screen, total_scrolled: usize, abs_row: isize) -> Option<(String, bool)> {
        let (rows, cols) = vt.size();
        if rows == 0 || cols == 0 {
            return None;
        }
        let max_sb = max_scrollback(vt);
        let min_abs = total_scrolled as isize - max_sb as isize;
        let max_abs = total_scrolled as isize + (rows as isize) - 1;
        if abs_row < min_abs || abs_row > max_abs {
            return None;
        }
        let saved = vt.scrollback();
        // Choose a scrollback offset that keeps `abs_row` inside visible [0..rows).
        let needed_sb = (total_scrolled as isize - abs_row).clamp(0, max_sb as isize) as usize;
        vt.set_scrollback(needed_sb);
        let screen_row = (abs_row - total_scrolled as isize + vt.scrollback() as isize)
            .clamp(0, (rows - 1) as isize) as u16;
        let text = vt.contents_between(screen_row, 0, screen_row, cols);
        let wrapped = vt.row_wrapped(screen_row);
        vt.set_scrollback(saved);
        Some((text, wrapped))
    }

    fn word_bounds(line: &str, col: u16) -> (u16, u16) {
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        if chars.is_empty() {
            return (col, col);
        }
        let idx = usize::from(col).min(chars.len().saturating_sub(1));
        let is_word = |c: char| {
            c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | '~' | '?' | '=' | '&' | '%' | '#')
        };
        if !is_word(chars[idx].1) {
            return (idx as u16, (idx + 1) as u16);
        }
        let mut start = idx;
        while start > 0 && is_word(chars[start - 1].1) {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len() && is_word(chars[end].1) {
            end += 1;
        }
        (start as u16, end as u16)
    }

    fn detect_url_at(vt: &vt100::Screen, screen_row: u16, col: u16) -> Option<(u16, u16, String)> {
        let (_, cols) = vt.size();
        let row_str = vt.contents_between(screen_row, 0, screen_row, cols);
        let (start, end) = Self::word_bounds(&row_str, col);
        if start >= end {
            return None;
        }
        let chars: Vec<char> = row_str.chars().collect();
        let slice: String = chars[usize::from(start)..usize::from(end).min(chars.len())]
            .iter()
            .collect();
        let trimmed = slice.trim_end_matches(&['.', ',', ';', ')', ']', '>', '"', '\''][..]);
        if (trimmed.starts_with("https://") || trimmed.starts_with("http://")) && trimmed.len() > 10 {
            let trimmed_len = trimmed.chars().count() as u16;
            Some((start, start + trimmed_len, trimmed.to_owned()))
        } else {
            None
        }
    }

    fn expand_point_range(&self, anchor: CellPoint, head: CellPoint, mode: SelectMode) -> (CellPoint, CellPoint) {
        let (start, end) = if anchor <= head {
            (anchor, head)
        } else {
            (head, anchor)
        };
        match mode {
            SelectMode::Char => (start, end),
            SelectMode::Line => {
                let cols = self.size.cols;
                ((start.0, 0), (end.0, cols))
            }
            SelectMode::Word => {
                let mut state = self.screen.lock().unwrap();
                let total = state.total_scrolled;
                let s_col = Self::row_text_at(state.parser.screen_mut(), total, start.0)
                    .map(|(text, _)| Self::word_bounds(&text, start.1).0)
                    .unwrap_or(start.1);
                let e_col = Self::row_text_at(state.parser.screen_mut(), total, end.0)
                    .map(|(text, _)| Self::word_bounds(&text, end.1).1)
                    .unwrap_or(end.1);
                ((start.0, s_col), (end.0, e_col))
            }
        }
    }

    /// Updates search matches across the full scrollback + visible screen.
    pub fn update_search(&mut self, query: &str) {
        self.search_query = query.to_owned();
        self.search_matches.clear();
        self.search_index = 0;
        let q = query.trim();
        if q.is_empty() {
            return;
        }
        let q_lower = q.to_lowercase();
        let q_char_len = q.chars().count() as u16;
        let mut state = self.screen.lock().unwrap();
        let total = state.total_scrolled;
        let vt = state.parser.screen_mut();
        let (rows, cols) = vt.size();
        if rows == 0 || cols == 0 {
            return;
        }
        let max_sb = max_scrollback(vt);
        let saved = vt.scrollback();
        let min_abs = total as isize - max_sb as isize;
        let max_abs = total as isize + (rows as isize) - 1;

        let mut abs_r = min_abs;
        while abs_r <= max_abs {
            let needed_sb = (total as isize - abs_r).clamp(0, max_sb as isize) as usize;
            vt.set_scrollback(needed_sb);
            let actual_sb = vt.scrollback() as isize;
            for sr in 0..rows {
                let row_abs = total as isize - actual_sb + (sr as isize);
                if row_abs < abs_r {
                    continue;
                }
                if row_abs > max_abs {
                    break;
                }
                let line = vt.contents_between(sr, 0, sr, cols);
                let lower = line.to_lowercase();
                let mut byte_idx = 0;
                while let Some(pos) = lower[byte_idx..].find(&q_lower) {
                    let abs_byte = byte_idx + pos;
                    let col_char = lower[..abs_byte].chars().count() as u16;
                    self.search_matches.push(SearchMatch {
                        abs_row: row_abs,
                        col: col_char,
                        len: q_char_len,
                    });
                    byte_idx = abs_byte + q_lower.len().max(1);
                }
                abs_r = row_abs + 1;
            }
            if abs_r <= min_abs {
                break;
            }
        }
        vt.set_scrollback(saved);
        if !self.search_matches.is_empty() {
            self.search_index = self.search_matches.len() - 1;
            let target_row = self.search_matches[self.search_index].abs_row;
            drop(state);
            self.scroll_to_abs_row(target_row);
        }
    }

    pub fn step_search(&mut self, delta: isize) {
        if self.search_matches.is_empty() {
            return;
        }
        let len = self.search_matches.len() as isize;
        self.search_index = (self.search_index as isize + delta).rem_euclid(len) as usize;
        let target_row = self.search_matches[self.search_index].abs_row;
        self.scroll_to_abs_row(target_row);
    }

    pub fn search_status(&self) -> (usize, usize) {
        if self.search_matches.is_empty() {
            (0, 0)
        } else {
            (self.search_index + 1, self.search_matches.len())
        }
    }

    pub fn clear_search(&mut self) {
        self.search_query.clear();
        self.search_matches.clear();
        self.search_index = 0;
    }

    pub fn scroll_to_abs_row(&mut self, abs_row: isize) {
        let mut state = self.screen.lock().unwrap();
        if state.parser.screen().alternate_screen() {
            return;
        }
        let total = state.total_scrolled as isize;
        let rows = state.parser.screen().size().0.max(1) as isize;
        let desired_sb = (total + rows / 2 - abs_row).max(0) as usize;
        state.parser.screen_mut().set_scrollback(desired_sb);
        self.smooth_offset_px = 0.0;
    }

    /// Handles text selection (single/double/triple click, drag + edge auto-scroll),
    /// scrollbar scrubbing, and Ctrl+click URL launching. Returns `(focus_pane, middle_paste, copied_text)`.
    pub fn select(&mut self, ui: &egui::Ui, area: egui::Rect, cell: egui::Vec2) -> (bool, bool, bool) {
        let (interact_pos, latest_pos, pressed, down, released, middle, ctrl) = ui.input(|input| {
            (
                input.pointer.interact_pos(),
                input.pointer.latest_pos(),
                input.pointer.button_pressed(egui::PointerButton::Primary),
                input.pointer.button_down(egui::PointerButton::Primary),
                input.pointer.button_released(egui::PointerButton::Primary),
                input.pointer.button_pressed(egui::PointerButton::Middle),
                input.modifiers.ctrl && !input.modifiers.shift && !input.modifiers.alt,
            )
        });
        let pointer = interact_pos.or(latest_pos);
        let inside = area.is_positive() && ui.rect_contains_pointer(area);

        // Track Ctrl+hover URL detection inside the pane.
        self.hovered_url = None;
        if ctrl && inside && !self.dragging_scrollbar {
            if let Some(pos) = pointer {
                let state = self.screen.lock().unwrap();
                let vt = state.parser.screen();
                let rows = vt.size().0.max(1);
                let relative = pos - area.min;
                let sr = (relative.y / cell.y).floor().clamp(0.0, f32::from(rows - 1)) as u16;
                let col = (relative.x / cell.x).floor().max(0.0) as u16;
                if let Some((start_c, end_c, url)) = Self::detect_url_at(vt, sr, col) {
                    let abs_row = state.total_scrolled as isize - vt.scrollback() as isize + (sr as isize);
                    self.hovered_url = Some((abs_row, start_c, end_c, url));
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            }
        } else if inside && !self.dragging_scrollbar {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }

        // Handle Ctrl+Click URL open.
        if pressed && inside && ctrl {
            if let Some((_, _, _, url)) = &self.hovered_url {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                return (true, false, false);
            }
        }

        // Handle scrollbar strip interaction (rightmost 10px when scrollback exists).
        let (cur_sb, max_sb) = self.scrollback();
        let scrollbar_hit = max_sb > 0 && area.width() > 40.0;
        let sb_strip = egui::Rect::from_min_max(
            egui::pos2(area.max.x - 10.0, area.min.y),
            area.max,
        );
        if pressed && scrollbar_hit && pointer.is_some_and(|p| sb_strip.contains(p)) {
            self.dragging_scrollbar = true;
            if let Some(p) = pointer {
                let frac = ((p.y - area.min.y) / area.height()).clamp(0.0, 1.0);
                self.scroll_to_fraction(frac);
            }
            return (true, false, false);
        }
        if self.dragging_scrollbar {
            if down {
                if let Some(p) = pointer {
                    let frac = ((p.y - area.min.y) / area.height()).clamp(0.0, 1.0);
                    self.scroll_to_fraction(frac);
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                return (true, false, false);
            } else {
                self.dragging_scrollbar = false;
            }
        }
        let _ = cur_sb;

        // Primary selection click & drag.
        if pressed && inside {
            if let Some(position) = pointer {
                let state = self.screen.lock().unwrap();
                let pt = Self::screen_to_abs(&state, position, area, cell);
                let now = Instant::now();
                let click_count = match self.selection.last_click {
                    Some((prev_t, prev_pt, count))
                        if now.duration_since(prev_t).as_millis() <= DOUBLE_CLICK_MS
                            && prev_pt.0 == pt.0
                            && prev_pt.1.abs_diff(pt.1) <= 1 =>
                    {
                        (count % 3) + 1
                    }
                    _ => 1,
                };
                self.selection.last_click = Some((now, pt, click_count));
                self.selection.mode = match click_count {
                    2 => SelectMode::Word,
                    3 => SelectMode::Line,
                    _ => SelectMode::Char,
                };
                self.selection.dragging = true;
                self.selection.auto_scroll_at = None;
                let mode = self.selection.mode;
                drop(state);
                let (anchor, head) = match mode {
                    SelectMode::Char => (pt, pt),
                    SelectMode::Word | SelectMode::Line => {
                        self.expand_point_range(pt, pt, mode)
                    }
                };
                self.selection.anchor = Some(anchor);
                self.selection.head = Some(head);
            }
        }

        let mut copied = false;
        if self.selection.dragging && (down || released) {
            if let Some(position) = pointer {
                // Edge auto-scroll when dragging past top or bottom of pane.
                if down && area.is_positive() {
                    let overshoot = if position.y < area.min.y {
                        Some((area.min.y - position.y, 1_isize))
                    } else if position.y > area.max.y {
                        Some((position.y - area.max.y, -1_isize))
                    } else {
                        None
                    };
                    if let Some((dist, dir)) = overshoot {
                        let ready = self.selection.auto_scroll_at.is_none_or(|t| {
                            t.elapsed().as_millis() >= AUTO_SCROLL_INTERVAL_MS
                        });
                        if ready {
                            let step = ((dist / 14.0).floor() as isize).clamp(1, 6) * dir;
                            let mut state = self.screen.lock().unwrap();
                            let vt = state.parser.screen_mut();
                            if !vt.alternate_screen() {
                                let prev = vt.scrollback();
                                vt.set_scrollback(prev.saturating_add_signed(step));
                                let actual = vt.scrollback() as isize - prev as isize;
                                if actual != 0 {
                                    self.smooth_offset_px =
                                        (self.smooth_offset_px + actual as f32 * cell.y)
                                            .clamp(-3.0 * cell.y, 3.0 * cell.y);
                                }
                            }
                            self.selection.auto_scroll_at = Some(Instant::now());
                        }
                        ui.ctx()
                            .request_repaint_after(Duration::from_millis(24));
                    }
                }

                let pt = {
                    let state = self.screen.lock().unwrap();
                    Self::screen_to_abs(&state, position, area, cell)
                };
                if let Some(anchor) = self.selection.anchor {
                    match self.selection.mode {
                        SelectMode::Char => {
                            self.selection.head = Some(pt);
                        }
                        SelectMode::Word | SelectMode::Line => {
                            let (s, e) = self.expand_point_range(anchor, pt, self.selection.mode);
                            if pt >= anchor {
                                self.selection.anchor = Some(s);
                                self.selection.head = Some(e);
                            } else {
                                self.selection.anchor = Some(e);
                                self.selection.head = Some(s);
                            }
                        }
                    }
                }
            }
        }

        if self.selection.dragging && !down {
            self.selection.dragging = false;
            self.selection.auto_scroll_at = None;
            if released {
                if let Some(text) = self.selected_text() {
                    ui.ctx().copy_text(text);
                    copied = true;
                }
            }
        }

        (inside && (pressed || middle), inside && middle, copied)
    }

    pub fn selected_text(&self) -> Option<String> {
        let ((start_row, start_col), (end_row, end_col)) = self.selection.ordered()?;
        if (start_row, start_col) == (end_row, end_col) {
            return None;
        }
        let mut state = self.screen.lock().unwrap();
        let total = state.total_scrolled;
        let vt = state.parser.screen_mut();
        let (rows, cols) = vt.size();
        if rows == 0 || cols == 0 {
            return None;
        }
        let max_sb = max_scrollback(vt);
        let min_abs = total as isize - max_sb as isize;
        let max_abs = total as isize + (rows as isize) - 1;
        let s_row = start_row.clamp(min_abs, max_abs);
        let e_row = end_row.clamp(min_abs, max_abs);
        if s_row > e_row || (s_row == e_row && start_col >= end_col) {
            return None;
        }

        let saved_sb = vt.scrollback();
        let mut out = String::new();
        let mut cur_row = s_row;
        while cur_row <= e_row {
            let needed_sb = (total as isize - cur_row).clamp(0, max_sb as isize) as usize;
            vt.set_scrollback(needed_sb);
            let actual_sb = vt.scrollback() as isize;
            let mut progressed = false;
            for sr in 0..rows {
                let abs_r = total as isize - actual_sb + (sr as isize);
                if abs_r < cur_row {
                    continue;
                }
                if abs_r > e_row {
                    break;
                }
                let c_from = if abs_r == s_row { start_col.min(cols) } else { 0 };
                let c_to = if abs_r == e_row { end_col.min(cols) } else { cols };
                if c_from < c_to {
                    out.push_str(&vt.contents_between(sr, c_from, sr, c_to));
                }
                if abs_r < e_row && !vt.row_wrapped(sr) {
                    out.push('\n');
                }
                cur_row = abs_r + 1;
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
        vt.set_scrollback(saved_sb);
        (!out.is_empty()).then_some(out)
    }

    pub fn input(&mut self, events: &[egui::Event]) -> Result<(), &'static str> {
        let mut screen = self.screen.lock().unwrap();
        let mut bytes = Vec::new();
        let mut scrolled_by_key = false;
        for event in events {
            match event {
                egui::Event::Text(text) => bytes.extend(text.as_bytes()),
                egui::Event::Ime(egui::ImeEvent::Commit(text)) => bytes.extend(text.as_bytes()),
                egui::Event::Paste(text) => {
                    let vt = screen.parser.screen();
                    if vt.bracketed_paste() {
                        bytes.extend(b"\x1b[200~");
                        bytes.extend(text.replace('\x1b', "").as_bytes());
                        bytes.extend(b"\x1b[201~");
                    } else {
                        bytes.extend(text.replace("\r\n", "\r").replace('\n', "\r").as_bytes());
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if !bytes.is_empty() && bytes.len() >= 1024 * 1024 {
                        break;
                    }
                    if modifiers.shift
                        && !modifiers.ctrl
                        && !modifiers.alt
                        && matches!(key, Key::PageUp | Key::PageDown | Key::Home | Key::End)
                        && !screen.parser.screen().alternate_screen()
                    {
                        let vt = screen.parser.screen_mut();
                        let page = isize::from(vt.size().0 as i16).saturating_sub(1).max(1);
                        let target = match key {
                            Key::PageUp => vt.scrollback().saturating_add_signed(page),
                            Key::PageDown => vt.scrollback().saturating_add_signed(-page),
                            Key::Home => usize::MAX,
                            Key::End => 0,
                            _ => vt.scrollback(),
                        };
                        vt.set_scrollback(target);
                        scrolled_by_key = true;
                        continue;
                    }
                    if modifiers.ctrl && !modifiers.shift && !modifiers.alt {
                        if let Some(code) = control_key(*key) {
                            bytes.push(code);
                            continue;
                        }
                    }
                    if modifiers.alt && !modifiers.ctrl && !modifiers.mac_cmd {
                        if let Some(character) = alt_character(*key, modifiers.shift) {
                            bytes.extend([27, character]);
                            continue;
                        }
                    }
                    let app_cursor = screen.parser.screen().application_cursor();
                    if let Some(sequence) = key_sequence(*key, app_cursor, *modifiers) {
                        bytes.extend(sequence);
                    }
                }
                _ => {}
            }
        }
        let _ = scrolled_by_key;
        if bytes.is_empty() {
            return Ok(());
        }
        self.selection.clear();
        screen.parser.screen_mut().set_scrollback(0);
        self.smooth_offset_px = 0.0;
        drop(screen);
        self.input.try_send(bytes).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => "Terminal input queue is full",
            mpsc::TrySendError::Disconnected(_) => "Terminal shell has exited",
        })
    }

    pub fn wheel(&mut self, points: f32, area: egui::Rect, pointer: egui::Pos2, cell: egui::Vec2) {
        self.scroll_remainder += points / cell.y;
        let rows = self.scroll_remainder.trunc() as isize;
        self.scroll_remainder -= rows as f32;
        if rows == 0 {
            return;
        }
        let mut state = self.screen.lock().unwrap();
        let total = state.total_scrolled;
        let max_sb = max_scrollback(state.parser.screen_mut());
        state.cached_max_scrollback = max_sb;
        let vt = state.parser.screen_mut();
        if vt.mouse_protocol_mode() == vt100::MouseProtocolMode::None && !vt.alternate_screen() {
            let prev = vt.scrollback();
            vt.set_scrollback(prev.saturating_add_signed(rows));
            let actual = vt.scrollback() as isize - prev as isize;
            if actual != 0 {
                self.smooth_offset_px = (self.smooth_offset_px + actual as f32 * cell.y)
                    .clamp(-3.5 * cell.y, 3.5 * cell.y);
            }
            // Keep stationary-cursor drag-selection synchronized when scrolling via mouse wheel.
            if self.selection.dragging {
                let mut pt = Self::screen_to_abs(&state, pointer, area, cell);
                let min_r = total as isize - max_sb as isize;
                let max_r = total as isize + (state.parser.screen().size().0.max(1) as isize) - 1;
                pt.0 = pt.0.clamp(min_r, max_r);
                self.selection.head = Some(pt);
            }
            return;
        }
        let key = if rows > 0 {
            Key::ArrowUp
        } else {
            Key::ArrowDown
        };
        let mut bytes = Vec::new();
        let steps = rows.unsigned_abs().min(32);
        if vt.mouse_protocol_mode() == vt100::MouseProtocolMode::None {
            if let Some(sequence) =
                key_sequence(key, vt.application_cursor(), egui::Modifiers::NONE)
            {
                for _ in 0..steps {
                    bytes.extend(&sequence);
                }
            }
        } else {
            let (height, width) = vt.size();
            let col = ((pointer.x - area.min.x) / cell.x) as u16 + 1;
            let row = ((pointer.y - area.min.y) / cell.y) as u16 + 1;
            let button = if rows > 0 { 64 } else { 65 };
            for _ in 0..steps {
                mouse_wheel_report(
                    &mut bytes,
                    vt.mouse_protocol_encoding(),
                    button,
                    col.min(width),
                    row.min(height),
                );
            }
        }
        drop(state);
        if !bytes.is_empty() {
            let _ = self.input.try_send(bytes);
        }
    }

    pub fn tick_smooth_scroll(&mut self, ctx: &egui::Context) {
        if self.smooth_offset_px.abs() > 0.35 {
            self.smooth_offset_px *= 0.62;
            ctx.request_repaint();
        } else {
            self.smooth_offset_px = 0.0;
        }
        if self.bell_flash() > 0.0 {
            ctx.request_repaint();
        }
    }

    pub fn paint(
        &self,
        painter: &egui::Painter,
        area: egui::Rect,
        cell: egui::Vec2,
        style: &super::TileStyle,
        focused: bool,
    ) {
        let screen = self.screen.lock().unwrap();
        let vt = screen.parser.screen();
        let (rows, cols) = vt.size();
        let sb = vt.scrollback() as isize;
        let total = screen.total_scrolled as isize;
        let cursor = vt.cursor_position();
        let font = egui::FontId::new(style.size, style.font.clone());
        let selection = self.selection.ordered();
        let y_shift = -self.smooth_offset_px;
        let active_match = self.search_matches.get(self.search_index);

        for row in 0..rows {
            let abs_row = total - sb + (row as isize);
            for col in 0..cols {
                let Some(glyph) = vt.cell(row, col) else {
                    continue;
                };
                if glyph.is_wide_continuation() {
                    continue;
                }
                let pos = area.min
                    + egui::vec2(f32::from(col) * cell.x, f32::from(row) * cell.y + y_shift);
                if pos.x >= area.max.x || pos.y >= area.max.y || pos.y + cell.y <= area.min.y {
                    continue;
                }
                let width = if glyph.is_wide() {
                    2.0 * cell.x
                } else {
                    cell.x
                };
                let rect = egui::Rect::from_min_size(pos, egui::vec2(width, cell.y));
                let mut fg = ansi_color(glyph.fgcolor(), style.text);
                let mut bg = ansi_color(glyph.bgcolor(), style.background);
                if glyph.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if glyph.inverse() || glyph.bgcolor() != vt100::Color::Default {
                    painter.rect_filled(rect, 0.0, bg);
                }
                // Search highlights
                if !self.search_matches.is_empty() {
                    let is_active_hit = active_match.is_some_and(|m| {
                        m.abs_row == abs_row && col >= m.col && col < m.col.saturating_add(m.len)
                    });
                    let is_hit = is_active_hit
                        || self.search_matches.iter().any(|m| {
                            m.abs_row == abs_row
                                && col >= m.col
                                && col < m.col.saturating_add(m.len)
                        });
                    if is_active_hit {
                        painter.rect_filled(rect, 0.0, super::CYAN);
                        fg = Color32::BLACK;
                    } else if is_hit {
                        painter.rect_filled(
                            rect,
                            0.0,
                            Color32::from_rgb(104, 72, 28),
                        );
                    }
                }
                // Selection highlight across scrollback and viewport
                let selected = selection
                    .is_some_and(|(start, end)| start <= (abs_row, col) && (abs_row, col) < end);
                if selected {
                    painter.rect_filled(rect, 0.0, style.edge);
                    fg = super::label_text(style.edge);
                }
                if glyph.has_contents() {
                    painter.text(
                        pos,
                        egui::Align2::LEFT_TOP,
                        glyph.contents(),
                        font.clone(),
                        fg,
                    );
                }
                let url_underlined = self.hovered_url.as_ref().is_some_and(|(u_row, u_start, u_end, _)| {
                    *u_row == abs_row && col >= *u_start && col < *u_end
                });
                if glyph.underline() || url_underlined {
                    let line_color = if url_underlined { super::CYAN } else { fg };
                    painter.line_segment(
                        [rect.left_bottom(), rect.right_bottom()],
                        (1.0_f32, line_color),
                    );
                }
                if focused
                    && !screen.exited
                    && !vt.hide_cursor()
                    && vt.scrollback() == 0
                    && cursor == (row, col)
                {
                    painter.rect_stroke(rect.shrink(0.5), 0.0, (1.2_f32, style.edge));
                }
            }
        }

        // Minimal overlay scrollbar when scrollback history exists.
        let max_sb = screen.cached_max_scrollback;
        if max_sb > 0 && area.height() > 24.0 && area.width() > 30.0 {
            let total_lines = (max_sb + usize::from(rows)) as f32;
            let visible_frac = (f32::from(rows) / total_lines).clamp(0.08, 1.0);
            let thumb_h = (area.height() * visible_frac).max(18.0);
            let track_h = (area.height() - thumb_h).max(1.0);
            let top_frac = 1.0 - (sb as f32 / max_sb as f32).clamp(0.0, 1.0);
            let thumb_y = area.min.y + top_frac * track_h;
            let thumb_x = area.max.x - 5.0;
            let thumb = egui::Rect::from_min_size(
                egui::pos2(thumb_x, thumb_y),
                egui::vec2(3.5, thumb_h),
            );
            let thumb_color = if sb > 0 || self.dragging_scrollbar {
                style.edge
            } else {
                style.edge.gamma_multiply(0.35)
            };
            painter.rect_filled(thumb, 2.0, thumb_color);
        }
    }
}

fn self_rows(state: &Screen) -> u16 {
    state.parser.screen().size().0.max(1)
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if !self.exited() {
            let _ = self.killer.kill();
        }
    }
}

fn mouse_wheel_report(
    bytes: &mut Vec<u8>,
    encoding: vt100::MouseProtocolEncoding,
    button: u8,
    col: u16,
    row: u16,
) {
    match encoding {
        vt100::MouseProtocolEncoding::Sgr => {
            let _ = write!(bytes, "\x1b[<{button};{col};{row}M");
        }
        vt100::MouseProtocolEncoding::Utf8 => {
            bytes.extend(b"\x1b[M");
            for value in [u16::from(button), col, row] {
                let mut buffer = [0; 4];
                if let Some(character) = char::from_u32(u32::from(value) + 32) {
                    bytes.extend(character.encode_utf8(&mut buffer).as_bytes());
                }
            }
        }
        vt100::MouseProtocolEncoding::Default => {
            if col <= 223 && row <= 223 {
                bytes.extend([27, b'[', b'M', button + 32, col as u8 + 32, row as u8 + 32]);
            }
        }
    }
}

fn control_key(key: Key) -> Option<u8> {
    let letter = match key {
        Key::A => b'a',
        Key::B => b'b',
        Key::C => b'c',
        Key::D => b'd',
        Key::E => b'e',
        Key::F => b'f',
        Key::G => b'g',
        Key::H => b'h',
        Key::I => b'i',
        Key::J => b'j',
        Key::K => b'k',
        Key::L => b'l',
        Key::M => b'm',
        Key::N => b'n',
        Key::O => b'o',
        Key::P => b'p',
        Key::Q => b'q',
        Key::R => b'r',
        Key::S => b's',
        Key::T => b't',
        Key::U => b'u',
        Key::V => b'v',
        Key::W => b'w',
        Key::X => b'x',
        Key::Y => b'y',
        Key::Z => b'z',
        Key::OpenBracket => b'[',
        Key::Backslash => b'\\',
        Key::CloseBracket => b']',
        Key::Space => return Some(0),
        _ => return None,
    };
    Some(letter & 31)
}

/// Character a key stands for when combined with Alt, which terminals send as Escape plus that character.
fn alt_character(key: Key, shift: bool) -> Option<u8> {
    Some(match key {
        key if matches!(key.name().as_bytes(), [b'A'..=b'Z']) => {
            let letter = key.name().as_bytes()[0];
            if shift {
                letter
            } else {
                letter.to_ascii_lowercase()
            }
        }
        Key::Num0 if shift => b')',
        Key::Num1 if shift => b'!',
        Key::Num1 => b'1',
        Key::Num2 if shift => b'@',
        Key::Num2 => b'2',
        Key::Num3 if shift => b'#',
        Key::Num3 => b'3',
        Key::Num4 if shift => b'$',
        Key::Num4 => b'4',
        Key::Num5 if shift => b'%',
        Key::Num5 => b'5',
        Key::Num6 if shift => b'^',
        Key::Num6 => b'6',
        Key::Num7 if shift => b'&',
        Key::Num7 => b'7',
        Key::Num8 if shift => b'*',
        Key::Num8 => b'8',
        Key::Num9 if shift => b'(',
        Key::Num9 => b'9',
        Key::Num0 => b'0',
        Key::Space => b' ',
        Key::Colon => b':',
        Key::Comma => b',',
        Key::Backslash => b'\\',
        Key::Slash => b'/',
        Key::Pipe => b'|',
        Key::Questionmark => b'?',
        Key::OpenBracket => b'[',
        Key::CloseBracket => b']',
        Key::Backtick => b'`',
        Key::Minus => b'-',
        Key::Period => b'.',
        Key::Plus => b'+',
        Key::Equals => b'=',
        Key::Semicolon => b';',
        Key::Quote => b'\'',
        _ => return None,
    })
}

fn key_sequence(key: Key, application_cursor: bool, modifiers: egui::Modifiers) -> Option<Vec<u8>> {
    let code =
        1 + u8::from(modifiers.shift) + 2 * u8::from(modifiers.alt) + 4 * u8::from(modifiers.ctrl);
    let cursor = if application_cursor { b'O' } else { b'[' };
    let cursor_key = |cursor: u8, letter: u8| {
        Some(if code == 1 {
            vec![27, cursor, letter]
        } else {
            format!("\x1b[1;{code}{}", letter as char).into_bytes()
        })
    };
    let plain: &[u8] = match key {
        Key::ArrowUp => return cursor_key(cursor, b'A'),
        Key::ArrowDown => return cursor_key(cursor, b'B'),
        Key::ArrowRight => return cursor_key(cursor, b'C'),
        Key::ArrowLeft => return cursor_key(cursor, b'D'),
        Key::Home => return cursor_key(b'[', b'H'),
        Key::End => return cursor_key(b'[', b'F'),
        Key::Enter => b"\r",
        Key::Escape => b"\x1b",
        Key::Backspace => b"\x7f",
        Key::Tab if modifiers.shift => b"\x1b[Z",
        Key::Tab => b"\t",
        Key::Delete => b"\x1b[3~",
        Key::Insert => b"\x1b[2~",
        Key::PageUp => b"\x1b[5~",
        Key::PageDown => b"\x1b[6~",
        Key::F1 => b"\x1bOP",
        Key::F2 => b"\x1bOQ",
        Key::F3 => b"\x1bOR",
        Key::F4 => b"\x1bOS",
        Key::F5 => b"\x1b[15~",
        Key::F6 => b"\x1b[17~",
        Key::F7 => b"\x1b[18~",
        Key::F8 => b"\x1b[19~",
        Key::F9 => b"\x1b[20~",
        Key::F10 => b"\x1b[21~",
        Key::F11 => b"\x1b[23~",
        Key::F12 => b"\x1b[24~",
        _ => return None,
    };
    Some(if modifiers.alt {
        [&[27][..], plain].concat()
    } else {
        plain.to_vec()
    })
}

fn ansi_color(color: vt100::Color, default: Color32) -> Color32 {
    const ANSI: [[u8; 3]; 16] = [
        [20, 25, 32],
        [229, 88, 97],
        [114, 205, 144],
        [231, 184, 86],
        [106, 153, 255],
        [196, 126, 228],
        [77, 196, 205],
        [218, 222, 230],
        [119, 128, 142],
        [255, 128, 136],
        [145, 235, 164],
        [255, 216, 123],
        [146, 182, 255],
        [223, 166, 255],
        [120, 225, 230],
        [255, 255, 255],
    ];
    let [r, g, b] = match color {
        vt100::Color::Default => return default,
        vt100::Color::Rgb(r, g, b) => [r, g, b],
        vt100::Color::Idx(index @ 0..=15) => ANSI[index as usize],
        vt100::Color::Idx(index @ 16..=231) => {
            let index = index - 16;
            let level = |value| if value == 0 { 0 } else { 55 + 40 * value };
            [level(index / 36), level(index / 6 % 6), level(index % 6)]
        }
        vt100::Color::Idx(index) => [8 + 10 * (index - 232); 3],
    };
    Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_and_modified_keys_encode_like_a_terminal() {
        let alt = egui::Modifiers {
            alt: true,
            ..egui::Modifiers::NONE
        };
        let ctrl = egui::Modifiers::CTRL;
        assert_eq!(alt_character(Key::B, false), Some(b'b'));
        assert_eq!(alt_character(Key::B, true), Some(b'B'));
        assert_eq!(alt_character(Key::Num1, true), Some(b'!'));
        assert_eq!(alt_character(Key::Period, false), Some(b'.'));
        assert_eq!(
            key_sequence(Key::ArrowLeft, false, alt),
            Some(b"\x1b[1;3D".to_vec())
        );
        assert_eq!(
            key_sequence(Key::ArrowRight, true, ctrl),
            Some(b"\x1b[1;5C".to_vec())
        );
        assert_eq!(
            key_sequence(Key::ArrowUp, true, egui::Modifiers::NONE),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            key_sequence(Key::Enter, false, alt),
            Some(b"\x1b\r".to_vec())
        );
        assert_eq!(
            key_sequence(Key::Tab, false, egui::Modifiers::SHIFT),
            Some(b"\x1b[Z".to_vec())
        );
    }

    #[test]
    fn quoted_paths_stay_one_argument() {
        assert_eq!(quote_path("/tmp/a b.txt"), "'/tmp/a b.txt'");
        assert_eq!(quote_path("/tmp/it's.txt"), "'/tmp/it'\\''s.txt'");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn agent_program_is_found_below_the_shell_pid() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};
        let dir = std::env::temp_dir().join(format!("aura-apis-agent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let agent = dir.join("claude");
        std::fs::write(&agent, "#!/bin/sh\nread _\n").unwrap();
        std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
        let run = |script: String| {
            Command::new("sh")
                .args(["-c", &script])
                .stdin(Stdio::piped())
                .spawn()
                .unwrap()
        };
        let mut fake = run(format!("{}; :", agent.display()));
        let mut plain = run("read _".to_owned());
        let deadline = Instant::now() + Duration::from_secs(5);
        while agent_program(fake.id()).is_none() {
            assert!(
                Instant::now() < deadline,
                "agent script never appeared below sh"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(agent_program(fake.id()), Some("claude".to_owned()));
        assert_eq!(agent_program(plain.id()), None);
        fake.kill().unwrap();
        plain.kill().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn classifies_agy_claude_and_node_wrapped_aura() {
        assert_eq!(
            classify_agent_token("/home/dusan/.local/bin/agy"),
            Some("antigravity")
        );
        assert_eq!(classify_agent_token("agy"), Some("antigravity"));
        assert_eq!(
            classify_agent_token("/home/dusan/.local/lib/node_modules/@anthropic-ai/claude-code/bin/claude.exe"),
            Some("claude")
        );
        assert_eq!(
            classify_agent_token("/home/dusan/.local/lib/node_modules/aura-code/dist/cli/index.js"),
            Some("aura")
        );
        assert_eq!(
            classify_agent_token("/home/dusan/.local/lib/node_modules/@google/gemini-cli/bundle/gemini.js"),
            Some("gemini")
        );
        assert_eq!(
            classify_agent_token("/home/dusan/.local/libexec/aura-apis/aura-app"),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn start_in_restores_working_directory_and_transcript() {
        let dir = std::env::temp_dir().join(format!("aura-apis-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let canonical = std::fs::canonicalize(&dir).unwrap();
        let ctx = egui::Context::default();
        let term = Terminal::start_in(
            &ctx,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            Some(&canonical),
            Some("cargo build --release\nFinished release target"),
        )
        .unwrap();
        assert!(term.contents().contains("cargo build --release"));
        assert!(term.contents().contains("restored session"));
        term.input.send(b"pwd\r".to_vec()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let expected = canonical.to_string_lossy().into_owned();
        while !term.contents().contains(&expected) {
            assert!(Instant::now() < deadline, "{:?}", term.contents());
            std::thread::sleep(Duration::from_millis(20));
        }
        let detected = term.cwd().unwrap();
        assert_eq!(std::fs::canonicalize(detected).unwrap(), canonical);
        let snap = term.recent_transcript(20);
        assert!(snap.contains(&expected));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn wheel_scrolling_keeps_an_active_selection() {
        let ctx = egui::Context::default();
        let mut terminal = Terminal::start(
            &ctx,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
        )
        .unwrap();
        terminal.input.send(b"seq 1 200\r".to_vec()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !terminal.contents().lines().any(|line| line == "200") {
            assert!(
                Instant::now() < deadline,
                "{:?}",
                terminal.contents()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let bottom = terminal.contents();
        let origin = egui::pos2(16.0, 16.0);
        let area = egui::Rect::from_min_size(origin, egui::vec2(760.0, 330.0));
        let cell = egui::vec2(10.0, 13.0);
        let mut render = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        terminal.select(ui, area, cell);
                    });
                },
            )
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(vec![]);
        render(vec![button(origin + egui::vec2(0.5, 6.0), true)]);
        let end = origin + egui::vec2(150.0, 32.0);
        render(vec![egui::Event::PointerMoved(end), button(end, false)]);
        let selected_before = terminal.selected_text().unwrap();
        terminal.wheel(200.0, area, end, cell);
        let selected_after = terminal.selected_text().unwrap();
        assert_eq!(selected_after, selected_before);
        assert_ne!(terminal.contents(), bottom);
    }

    #[cfg(unix)]
    #[test]
    fn wheel_scrolling_while_dragging_extends_selection_across_scrollback() {
        let ctx = egui::Context::default();
        let mut terminal = Terminal::start(
            &ctx,
            PtySize {
                rows: 10,
                cols: 60,
                pixel_width: 0,
                pixel_height: 0,
            },
        )
        .unwrap();
        terminal.input.send(b"seq -f 'LINE_%03g' 1 80\r".to_vec()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !terminal.contents().contains("LINE_080") {
            assert!(Instant::now() < deadline, "{:?}", terminal.contents());
            std::thread::sleep(Duration::from_millis(20));
        }
        let origin = egui::pos2(16.0, 16.0);
        let area = egui::Rect::from_min_size(origin, egui::vec2(600.0, 130.0));
        let cell = egui::vec2(10.0, 13.0);
        let render = |terminal: &mut Terminal, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(700.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        terminal.select(ui, area, cell);
                    });
                },
            )
        };
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let start = origin + egui::vec2(0.5, 6.0 * 13.0 + 4.0);
        render(
            &mut terminal,
            vec![egui::Event::PointerMoved(start), press(start, true)],
        );
        // Scroll up 25 rows while still dragging
        let top_hover = origin + egui::vec2(120.0, 4.0);
        render(&mut terminal, vec![egui::Event::PointerMoved(top_hover)]);
        terminal.wheel(25.0 * 13.0, area, top_hover, cell);
        let spanned = terminal.selected_text().unwrap();
        assert!(spanned.contains("LINE_055"), "{spanned:?}");
        assert!(spanned.contains("LINE_076"), "{spanned:?}");
        let output = render(&mut terminal, vec![press(top_hover, false)]);
        assert!(output.platform_output.copied_text.contains("LINE_055"));
        assert!(output.platform_output.copied_text.contains("LINE_076"));
    }

    #[cfg(unix)]
    #[test]
    fn search_finds_matches_across_scrollback_and_jumps() {
        let ctx = egui::Context::default();
        let mut terminal = Terminal::start(
            &ctx,
            PtySize {
                rows: 10,
                cols: 60,
                pixel_width: 0,
                pixel_height: 0,
            },
        )
        .unwrap();
        terminal
            .input
            .send(b"printf 'HIT_ALPHA\\n'; seq 1 40; printf 'HIT_BETA\\n'\r".to_vec())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !terminal.contents().contains("HIT_BETA") {
            assert!(Instant::now() < deadline, "{:?}", terminal.contents());
            std::thread::sleep(Duration::from_millis(20));
        }
        terminal.update_search("HIT_");
        let (idx, total) = terminal.search_status();
        assert!(total >= 2, "matches: {total}");
        assert_eq!(idx, total);
        terminal.step_search(-1);
        assert!(terminal.contents().contains("HIT_ALPHA") || terminal.scrollback().0 > 0);
    }

    #[test]
    fn mouse_wheel_reports_use_one_based_terminal_coordinates() {
        let mut report = Vec::new();
        mouse_wheel_report(&mut report, vt100::MouseProtocolEncoding::Sgr, 64, 12, 3);
        assert_eq!(report, b"\x1b[<64;12;3M");
    }

    #[test]
    fn answers_conpty_startup_queries_split_across_reads() {
        let mut parser = vt100::Parser::new_with_callbacks(24, 80, 0, TerminalCallbacks::default());
        parser.process(b"\x1b[3;7H\x1b[");
        assert!(parser.callbacks().pending.is_empty());
        parser.process(b"6n\x1b[c\x1b[5n");
        assert_eq!(parser.callbacks().pending, b"\x1b[3;7R\x1b[?1;2c\x1b[0n");
    }

    #[cfg(unix)]
    #[test]
    fn pty_automatically_returns_a_cursor_report() {
        let ctx = egui::Context::default();
        let terminal = Terminal::start(
            &ctx,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
        )
        .unwrap();
        let mut command = br#"stty -icanon min 0 time 20 -echo; printf '\033[2J\033[H\033[6n'; reply=$(dd bs=1 count=6 2>/dev/null); if [ "$reply" = "$(printf '\033[1;1R')" ]; then printf 'REPORT_%s\n' OK; fi; stty sane"#.to_vec();
        command.push(b'\r');
        terminal.input.send(command).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if terminal.contents().contains("REPORT_OK") {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("live terminal output was {:?}", terminal.contents());
    }

    #[cfg(unix)]
    #[test]
    fn dragging_terminal_text_copies_only_the_selection() {
        let ctx = egui::Context::default();
        let mut terminal = Terminal::start(
            &ctx,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
        )
        .unwrap();
        terminal
            .input
            .send(b"printf '\\033[2J\\033[H%s %s\\n' FIRST SECOND\r".to_vec())
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !terminal.contents().starts_with("FIRST SECOND") {
            assert!(
                Instant::now() < deadline,
                "{:?}",
                terminal.contents()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let origin = egui::pos2(16.0, 16.0);
        let start = origin + egui::vec2(0.5, 6.0);
        let end = origin + egui::vec2(50.0, 6.0);
        let mut render = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        terminal.select(ui, egui::Rect::from_min_size(origin, egui::vec2(760.0, 330.0)), egui::vec2(10.0, 13.0));
                    });
                },
            )
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(vec![]);
        render(vec![egui::Event::PointerMoved(start), button(start, true)]);
        render(vec![egui::Event::PointerMoved(end)]);
        let output = render(vec![button(end, false)]);
        assert_eq!(output.platform_output.copied_text, "FIRST");
    }

    #[test]
    fn interactive_shell_runs_a_command_and_returns_output() {
        let ctx = egui::Context::default();
        let terminal = Terminal::start(
            &ctx,
            PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
        )
        .unwrap();
        #[cfg(unix)]
        let command = b"printf 'AURA_%s_%s\\n' LIVE TERMINAL\r".as_slice();
        #[cfg(windows)]
        let command = b"echo AURA_^LIVE_TERMINAL\r".as_slice();
        terminal.input.send(command.to_vec()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if terminal.contents().contains("AURA_LIVE_TERMINAL") {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("live terminal output was {:?}", terminal.contents());
    }

    #[test]
    fn agent_session_builds_verified_resume_commands() {
        assert_eq!(
            extract_aura_chat_id("  auto mode · JavaScript · chat 26690939-mwz6v1g2\n  dusan"),
            Some("26690939-mwz6v1g2".to_owned())
        );
        assert_eq!(
            extract_aura_chat_id("╭ ask aura 43b603c5-mwyv32bw ─────────╮"),
            Some("43b603c5-mwyv32bw".to_owned())
        );
        assert_eq!(
            extract_session_id_from_fd_path(
                "antigravity",
                "/home/dusan/.gemini/antigravity-cli/presence/c7ce51b3-d81d-4cf3-8026-87171306f255.lock"
            ),
            Some("c7ce51b3-d81d-4cf3-8026-87171306f255".to_owned())
        );
        assert_eq!(
            extract_session_id_from_fd_path(
                "claude",
                "/home/dusan/.claude/projects/-home-dusan/516b60e2-9141-4aa0-8d2c-c4289d3ecef4.jsonl"
            ),
            Some("516b60e2-9141-4aa0-8d2c-c4289d3ecef4".to_owned())
        );
        assert_eq!(
            extract_session_id_from_fd_path(
                "aura",
                "/home/dusan/.aura/sessions/_home_dusan/43b603c5-mwyv32bw.json"
            ),
            Some("43b603c5-mwyv32bw".to_owned())
        );
        assert_eq!(
            extract_session_id_from_fd_path(
                "aura",
                "/home/dusan/.aura/sessions/_home_dusan/43b603c5-mwyv32bw.run.json"
            ),
            None
        );
        assert_eq!(
            build_agent_resume_command("antigravity", Some("c7ce51b3-d81d-4cf3-8026-87171306f255")),
            Some("agy --resume 'c7ce51b3-d81d-4cf3-8026-87171306f255'".to_owned())
        );
        assert_eq!(
            build_agent_resume_command("aura", Some("26690939-mwz6v1g2")),
            Some("aura --chat-id '26690939-mwz6v1g2'".to_owned())
        );
        assert_eq!(
            build_agent_resume_command("claude", None),
            Some("claude --continue".to_owned())
        );
    }

    #[cfg(unix)]
    #[test]
    fn start_in_with_session_runs_resume_command_in_cwd() {
        let dir = std::env::temp_dir().join(format!("aura-apis-resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let canonical = std::fs::canonicalize(&dir).unwrap();
        let ctx = egui::Context::default();
        let sess = SavedAgentSession {
            agent: "aura".to_owned(),
            session_id: Some("chat-demo-1".to_owned()),
            resume_cmd: "printf 'AURA_AUTO_RESUMED:%s\\n' \"$PWD\"".to_owned(),
        };
        let term = Terminal::start_in_with_session(
            &ctx,
            PtySize {
                rows: 24,
                cols: 90,
                pixel_width: 0,
                pixel_height: 0,
            },
            Some(&canonical),
            Some("previous turn"),
            Some(&sess),
        )
        .unwrap();
        assert!(term.contents().contains("resuming printf"));
        let expected = format!("AURA_AUTO_RESUMED:{}", canonical.display());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !term.contents().contains(&expected) {
            assert!(Instant::now() < deadline, "{:?}", term.contents());
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
