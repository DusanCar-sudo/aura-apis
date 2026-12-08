use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use aura_core::status::Status;
use serde::{Deserialize, Serialize};

use crate::Pane;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Api {
    OpenAi,
    Anthropic,
}

pub struct Preset {
    pub name: &'static str,
    pub api: Api,
    pub endpoint: &'static str,
    pub model: &'static str,
}

pub const PRESETS: [Preset; 7] = [
    Preset {
        name: "Ollama",
        api: Api::OpenAi,
        endpoint: "http://localhost:11434/v1",
        model: "llama3.2",
    },
    Preset {
        name: "LM Studio",
        api: Api::OpenAi,
        endpoint: "http://localhost:1234/v1",
        model: "local-model",
    },
    Preset {
        name: "NVIDIA NIM",
        api: Api::OpenAi,
        endpoint: "https://integrate.api.nvidia.com/v1",
        model: "nvidia/nemotron-3.5-super-vl-120b-a12b",
    },
    Preset {
        name: "Kilo (free cloud)",
        api: Api::OpenAi,
        endpoint: "https://ai-gateway.kilo.ai/api/v1",
        model: "nvidia/nemotron-3.5-lightning:free",
    },
    Preset {
        name: "OpenAI",
        api: Api::OpenAi,
        endpoint: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
    },
    Preset {
        name: "Anthropic",
        api: Api::Anthropic,
        endpoint: "https://api.anthropic.com/v1",
        model: "claude-sonnet-5-5",
    },
    Preset {
        name: "Google Gemini",
        api: Api::OpenAi,
        endpoint: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-2.5-flash",
    },
];

const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const RESPONSE_TOKENS: u64 = 200;
const CHAT_RESPONSE_TOKENS: u64 = 600;
const MAX_CONTENT_CHARS: usize = 24_000;
const MAX_CHAT_MESSAGES: usize = 16;
const MAX_BACKOFF_SECS: u64 = 300;

fn shared_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| ureq::AgentBuilder::new().timeout(REQUEST_TIMEOUT).build())
}

fn is_auth_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("invalid_token")
        || lower.contains("authentication_required")
        || lower.contains("http 401:")
        || lower.contains("http 403:")
        || lower.contains("unauthorized")
}

const SYSTEM: &str = "You are the observer agent for AURA APIS, a terminal workspace. You are given the visible text of one terminal pane where a coding agent is running. Reply in one or two short plain sentences: what the agent is doing right now, and whether the person at the keyboard needs to act now (answer a question, approve a prompt, fix an error) or whether the work is finished. If the agent is waiting on the person, start with 'Needs you: '. No preamble, no markdown.";

const DIRECT_CHAT_SYSTEM: &str = "You are the Observer agent inside AURA APIS, a multi-pane terminal workspace. The user is writing directly to you from the sidebar. Answer directly, concisely, and accurately using the live pane states and terminal snapshots provided. When diagnosing an error or blocked prompt, name the exact pane and next step.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub api_key: String,
    pub notify_osd: bool,
    pub notify_telegram: bool,
    pub gateway_stats_url: String,
}

impl Default for Config {
    fn default() -> Self {
        let preset = &PRESETS[0];
        Self {
            enabled: false,
            provider: preset.name.to_owned(),
            endpoint: preset.endpoint.to_owned(),
            model: preset.model.to_owned(),
            api_key: String::new(),
            notify_osd: false,
            notify_telegram: false,
            gateway_stats_url: String::new(),
        }
    }
}

impl Config {
    pub fn path() -> Option<PathBuf> {
        crate::keybindings::config_dir().map(|dir| dir.join("observer.toml"))
    }

    pub fn load_from(path: &Path) -> io::Result<Self> {
        toml::from_str(&fs::read_to_string(path)?)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        let text = toml::to_string_pretty(self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        io::Write::write_all(&mut options.open(path)?, text.as_bytes())
    }

    fn api(&self) -> Api {
        PRESETS
            .iter()
            .find(|preset| preset.name == self.provider)
            .map_or(Api::OpenAi, |preset| preset.api)
    }

    fn url(&self) -> String {
        let route = match self.api() {
            Api::OpenAi => "chat/completions",
            Api::Anthropic => "messages",
        };
        format!("{}/{route}", self.endpoint.trim_end_matches('/'))
    }

    fn send_messages(
        &self,
        system: &str,
        messages: &[(&str, &str)],
        max_tokens: u64,
    ) -> Result<String, String> {
        let request = shared_agent().post(&self.url());
        let response = match self.api() {
            Api::OpenAi => {
                let mut wire = Vec::with_capacity(messages.len() + 1);
                wire.push(serde_json::json!({"role": "system", "content": system}));
                for (role, content) in messages {
                    wire.push(serde_json::json!({"role": role, "content": content}));
                }
                let request = if self.api_key.is_empty() {
                    request
                } else {
                    request.set("Authorization", &format!("Bearer {}", self.api_key))
                };
                request.send_json(serde_json::json!({
                    "model": self.model,
                    "messages": wire,
                    "temperature": 0.2,
                    "max_tokens": max_tokens,
                }))
            }
            Api::Anthropic => {
                let wire: Vec<_> = messages
                    .iter()
                    .map(|(role, content)| serde_json::json!({"role": role, "content": content}))
                    .collect();
                request
                    .set("x-api-key", &self.api_key)
                    .set("anthropic-version", "2023-06-01")
                    .send_json(serde_json::json!({
                        "model": self.model,
                        "max_tokens": max_tokens,
                        "system": system,
                        "messages": wire,
                    }))
            }
        };
        let response = response.map_err(|error| match error {
            ureq::Error::Status(code, response) => {
                let body = response.into_string().unwrap_or_default();
                if body.is_empty() {
                    format!("HTTP {code}")
                } else {
                    format!("HTTP {code}: {body}")
                }
            }
            other => other.to_string(),
        })?;
        let value: serde_json::Value = response.into_json().map_err(|error| error.to_string())?;
        let text = match self.api() {
            Api::OpenAi => &value["choices"][0]["message"]["content"],
            Api::Anthropic => &value["content"][0]["text"],
        };
        text.as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| head(&value.to_string(), 300))
    }

    pub fn observe(&self, pane: &str, status: Status, contents: &str) -> Result<String, String> {
        let user = format!(
            "Pane {pane:?} reports the agent state {status:?}.\n\nTerminal:\n{}",
            tail(contents, MAX_CONTENT_CHARS)
        );
        self.send_messages(SYSTEM, &[("user", &user)], RESPONSE_TOKENS)
    }

    pub fn ask_direct(
        &self,
        context: &str,
        history: &[(bool, String)],
    ) -> Result<String, String> {
        let mut owned: Vec<(String, String)> = Vec::new();
        for (idx, (from_user, text)) in history.iter().enumerate() {
            let role = if *from_user { "user" } else { "assistant" }.to_owned();
            let content = if idx + 1 == history.len() && *from_user {
                format!("{context}\n\nUser question:\n{text}")
            } else {
                text.clone()
            };
            owned.push((role, content));
        }
        let borrowed: Vec<(&str, &str)> = owned
            .iter()
            .map(|(r, c)| (r.as_str(), c.as_str()))
            .collect();
        self.send_messages(DIRECT_CHAT_SYSTEM, &borrowed, CHAT_RESPONSE_TOKENS)
    }
}

fn tail(text: &str, max_chars: usize) -> &str {
    let mut start = text.len().saturating_sub(max_chars);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

fn head(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((index, _)) => format!("{}…", &text[..index]),
        None => text.to_owned(),
    }
}

fn default_log_path() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("state"))
        })
        .map(|dir| dir.join("aura-apis").join("observer.log"))
}

fn timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let z = (secs / 86400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let clock = secs % 86400;
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        clock / 3600,
        (clock / 60) % 60,
        clock % 60
    )
}

fn needs_attention(note: &str) -> bool {
    let trimmed = note.trim_start();
    trimmed.starts_with("Needs you:")
        || trimmed.starts_with("RETRY STORM")
        || trimmed.starts_with("GOAL DRIFT")
        || trimmed.starts_with("BYTE BURN")
        || trimmed.starts_with("TOOL CHURN")
}

fn resolve_telegram_credentials() -> Option<(String, String)> {
    let mut token = std::env::var("OBSERVER_TELEGRAM_BOT_TOKEN")
        .or_else(|_| std::env::var("TELEGRAM_BOT_TOKEN"))
        .ok();
    let mut chat_id = std::env::var("OBSERVER_TELEGRAM_CHAT_ID")
        .or_else(|_| std::env::var("TELEGRAM_CHAT_ID"))
        .ok();
    if token.is_none() || chat_id.is_none() {
        if let Some(home) = std::env::var_os("HOME") {
            let path = PathBuf::from(home).join(".aura").join("keys.json");
            if let Ok(raw) = fs::read_to_string(path) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if token.is_none() {
                        token = val["TELEGRAM_BOT_TOKEN"].as_str().map(str::to_owned);
                    }
                    if chat_id.is_none() {
                        chat_id = val["TELEGRAM_CHAT_ID"].as_str().map(str::to_owned);
                    }
                }
            }
        }
    }
    Some((token?, chat_id?))
}

fn dispatch_notifications(config: &Config, pane: &str, text: &str) {
    if !config.notify_osd && !config.notify_telegram {
        return;
    }
    let osd = config.notify_osd;
    let telegram = config.notify_telegram;
    let title = format!("AURA APIS Observer · {pane}");
    let body = text.to_owned();
    std::thread::spawn(move || {
        if osd {
            let _ = std::process::Command::new("notify-send")
                .args(["-a", "AURA APIS", "-u", "normal", &title, &body])
                .status();
        }
        if telegram {
            if let Some((token, chat_id)) = resolve_telegram_credentials() {
                let url = format!("https://api.telegram.org/bot{token}/sendMessage");
                let _ = shared_agent().post(&url).send_json(serde_json::json!({
                    "chat_id": chat_id,
                    "text": format!("{title}\n{body}"),
                    "disable_web_page_preview": true,
                }));
            }
        }
    });
}

pub fn fetch_gateway_stats_summary(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let resp = shared_agent()
        .get(trimmed)
        .timeout(Duration::from_secs(2))
        .call()
        .ok()?;
    let val: serde_json::Value = resp.into_json().ok()?;
    let stats = &val["stats"];
    let exchanges = stats["exchanges"].as_u64().unwrap_or(0);
    let forwarded = stats["forwarded"].as_u64().unwrap_or(0);
    let complete = stats["responsesComplete"].as_u64().unwrap_or(0);
    let truncated = stats["responsesTruncated"].as_u64().unwrap_or(0);
    let capture_errors = stats["captureErrors"].as_u64().unwrap_or(0);
    Some(format!(
        "Gateway stats: exchanges={exchanges} forwarded={forwarded} complete={complete} truncated={truncated} captureErrors={capture_errors}"
    ))
}

pub struct Note {
    status: Status,
    revision: u64,
    hash: u64,
    is_error: bool,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub from_user: bool,
    pub text: String,
    pub is_error: bool,
}

pub struct Observer {
    pub config: Config,
    pub error: Option<String>,
    pub notes: HashMap<usize, Note>,
    pub chat: Vec<ChatMessage>,
    pub asking: bool,
    pending: HashSet<usize>,
    sender: mpsc::Sender<(usize, String, Note)>,
    results: Receiver<(usize, String, Note)>,
    chat_sender: mpsc::Sender<Result<String, String>>,
    chat_results: Receiver<Result<String, String>>,
    idle: Duration,
    checked: Option<Instant>,
    backoff_until: Option<Instant>,
    consecutive_errors: u32,
    /// Overrides where observations are logged; None means the default state file.
    pub log: Option<PathBuf>,
}

impl Default for Observer {
    fn default() -> Self {
        let (sender, results) = mpsc::channel();
        let (chat_sender, chat_results) = mpsc::channel();
        Self {
            config: Config::default(),
            error: None,
            notes: HashMap::new(),
            chat: Vec::new(),
            asking: false,
            pending: HashSet::new(),
            sender,
            results,
            chat_sender,
            chat_results,
            idle: Duration::from_secs(5),
            checked: None,
            backoff_until: None,
            consecutive_errors: 0,
            log: None,
        }
    }
}

impl Observer {
    pub fn load() -> Self {
        let mut observer = Self::default();
        if let Some(path) = Config::path() {
            match Config::load_from(&path) {
                Ok(config) => observer.config = config,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => observer.error = Some(format!("{}: {error}", path.display())),
            }
        }
        observer
    }

    pub fn save(&mut self) {
        let saved = Config::path()
            .ok_or_else(|| "No configuration directory".to_owned())
            .and_then(|path| {
                self.config
                    .save_to(&path)
                    .map_err(|error| format!("{}: {error}", path.display()))
            });
        match saved {
            Ok(()) => {
                self.error = None;
                self.notes.clear();
                self.backoff_until = None;
                self.consecutive_errors = 0;
            }
            Err(error) => self.error = Some(error),
        }
    }

    /// One line per finished observation, kept across sessions.
    fn append_log(&self, pane: &str, note: &Note) {
        let Some(path) = self.log.clone().or_else(default_log_path) else {
            return;
        };
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            let _ = fs::create_dir_all(parent);
        }
        let line = format!(
            "{}\t{}\t{:?}\t{}\n",
            timestamp(),
            pane,
            note.status,
            note.text.replace(['\t', '\n'], " ")
        );
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = io::Write::write_all(&mut file, line.as_bytes());
        }
    }

    pub fn clear_chat(&mut self) {
        self.chat.clear();
        self.asking = false;
    }

    pub fn ask(
        &mut self,
        question: &str,
        panes: &[Vec<Pane>],
        tab_names: &[String],
        active_tab: usize,
        active_pane: usize,
    ) {
        let q = question.trim();
        if q.is_empty() || self.asking {
            return;
        }
        self.chat.push(ChatMessage {
            from_user: true,
            text: q.to_owned(),
            is_error: false,
        });
        if self.chat.len() > MAX_CHAT_MESSAGES {
            let drop_n = self.chat.len() - MAX_CHAT_MESSAGES;
            self.chat.drain(..drop_n);
        }
        if self.config.endpoint.trim().is_empty() {
            self.chat.push(ChatMessage {
                from_user: false,
                text: "Configure an Observer endpoint in Observer settings first.".to_owned(),
                is_error: true,
            });
            return;
        }

        let mut ctx_parts = Vec::new();
        for (tab_idx, tab_panes) in panes.iter().enumerate() {
            let tab_label = tab_names
                .get(tab_idx)
                .map(String::as_str)
                .unwrap_or("Tab");
            for (pane_idx, pane) in tab_panes.iter().enumerate() {
                let status = pane.agent_status();
                let is_active = tab_idx == active_tab && pane_idx == active_pane;
                let has_agent = pane.agent.is_some() || status != Status::Unknown;
                if !is_active && !has_agent && !self.notes.contains_key(&pane.id) {
                    continue;
                }
                let mut header = format!(
                    "- {tab_label} · {} (id={}, status={status:?}{})",
                    pane.name,
                    pane.id,
                    if is_active { ", ACTIVE" } else { "" }
                );
                if let Some(agent) = &pane.agent {
                    header.push_str(&format!(", agent={agent}"));
                }
                if let Some(note) = self.notes.get(&pane.id) {
                    header.push_str(&format!("\n  Observer note: {}", note.text));
                }
                if let Some(term) = &pane.terminal {
                    let budget = if is_active { 6_000 } else { 2_200 };
                    let term_text = term.contents();
                    let snippet = tail(&term_text, budget);
                    if !snippet.trim().is_empty() {
                        header.push_str(&format!("\n  Terminal tail:\n{snippet}"));
                    }
                }
                ctx_parts.push(header);
            }
        }
        if let Some(gw_summary) = fetch_gateway_stats_summary(&self.config.gateway_stats_url) {
            ctx_parts.push(gw_summary);
        }
        let context = if ctx_parts.is_empty() {
            "Live workspace snapshot: no active agent panes.".to_owned()
        } else {
            format!(
                "Live workspace snapshot:\n{}",
                tail(&ctx_parts.join("\n\n"), MAX_CONTENT_CHARS)
            )
        };

        let history: Vec<(bool, String)> = self
            .chat
            .iter()
            .filter(|m| !m.is_error)
            .map(|m| (m.from_user, m.text.clone()))
            .collect();
        self.asking = true;
        let config = self.config.clone();
        let sender = self.chat_sender.clone();
        std::thread::spawn(move || {
            let res = config
                .ask_direct(&context, &history)
                .map_err(|e| format!("Observer error: {}", head(&e, 300)));
            let _ = sender.send(res);
        });
    }

    pub fn poll(&mut self, panes: &mut [Vec<Pane>]) {
        loop {
            match self.chat_results.try_recv() {
                Ok(Ok(reply)) => {
                    self.asking = false;
                    self.chat.push(ChatMessage {
                        from_user: false,
                        text: reply,
                        is_error: false,
                    });
                    if self.chat.len() > MAX_CHAT_MESSAGES {
                        let drop_n = self.chat.len() - MAX_CHAT_MESSAGES;
                        self.chat.drain(..drop_n);
                    }
                }
                Ok(Err(err)) => {
                    self.asking = false;
                    self.chat.push(ChatMessage {
                        from_user: false,
                        text: err,
                        is_error: true,
                    });
                }
                Err(_) => break,
            }
        }
        loop {
            match self.results.try_recv() {
                Ok((id, pane, note)) => {
                    self.pending.remove(&id);
                    if note.is_error {
                        self.consecutive_errors = self.consecutive_errors.saturating_add(1);
                        let secs = if is_auth_error(&note.text) {
                            MAX_BACKOFF_SECS
                        } else {
                            let shift = (self.consecutive_errors - 1).min(6);
                            (5u64 << shift).min(MAX_BACKOFF_SECS)
                        };
                        self.backoff_until = Some(Instant::now() + Duration::from_secs(secs));
                    } else {
                        self.consecutive_errors = 0;
                        self.backoff_until = None;
                    }
                    self.append_log(&pane, &note);
                    if !note.is_error && needs_attention(&note.text) {
                        dispatch_notifications(&self.config, &pane, &note.text);
                    }
                    self.notes.insert(id, note);
                }
                Err(_) => break,
            }
        }
        if self
            .checked
            .is_some_and(|checked| checked.elapsed() < Duration::from_millis(750))
        {
            return;
        }
        self.checked = Some(Instant::now());
        let live: HashSet<usize> = panes.iter().flatten().map(|pane| pane.id).collect();
        self.notes.retain(|id, _| live.contains(id));
        self.pending.retain(|id| live.contains(id));
        if !self.config.enabled {
            self.notes.clear();
        }
        let in_backoff = self
            .backoff_until
            .is_some_and(|until| Instant::now() < until);
        for pane in panes.iter_mut().flatten() {
            let status = pane.agent_status();
            let Some(terminal) = pane.terminal.as_mut() else {
                pane.agent = None;
                continue;
            };
            pane.agent = terminal.agent().map(str::to_owned);
            if !self.config.enabled
                || in_backoff
                || (pane.agent.is_none() && status == Status::Unknown)
            {
                continue;
            }
            if self.pending.contains(&pane.id) || terminal.idle_for() < self.idle {
                continue;
            }
            let revision = terminal.output_revision();
            if self
                .notes
                .get(&pane.id)
                .is_some_and(|note| note.status == status && note.revision == revision)
            {
                continue;
            }
            let contents = terminal.contents();
            let mut hasher = DefaultHasher::new();
            contents.hash(&mut hasher);
            let hash = hasher.finish();
            if let Some(note) = self.notes.get_mut(&pane.id) {
                if note.status == status && note.hash == hash {
                    note.revision = revision;
                    continue;
                }
            }
            self.pending.insert(pane.id);
            let (config, sender) = (self.config.clone(), self.sender.clone());
            let (id, name) = (pane.id, pane.name.clone());
            std::thread::spawn(move || {
                let (text, is_error) = match config.observe(&name, status, &contents) {
                    Ok(answer) => (answer, false),
                    Err(error) => (format!("Observer error: {}", head(&error, 300)), true),
                };
                let _ = sender.send((
                    id,
                    name,
                    Note {
                        status,
                        revision,
                        hash,
                        is_error,
                        text,
                    },
                ));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Terminal;
    use eframe::egui;
    use portable_pty::PtySize;

    fn live_pane(id: usize) -> Pane {
        let mut pane = Pane::new(id, "Agent pane".to_owned(), 0);
        pane.terminal = Some(
            Terminal::start(
                &egui::Context::default(),
                PtySize {
                    rows: 24,
                    cols: 80,
                    pixel_width: 0,
                    pixel_height: 0,
                },
            )
            .unwrap(),
        );
        // Reports the working state on the same OSC 7501 channel real agents use.
        pane.terminal
            .as_mut()
            .unwrap()
            .input(&[egui::Event::Text(
                "printf '\\033]7501;status=working\\007'\r".to_owned(),
            )])
            .unwrap();
        pane
    }

    fn observer_pointing_at(endpoint: String) -> Observer {
        Observer {
            config: Config {
                enabled: true,
                endpoint,
                ..Config::default()
            },
            idle: Duration::ZERO,
            ..Observer::default()
        }
    }

    fn wait_for_note(observer: &mut Observer, panes: &mut [Vec<Pane>], id: usize) -> String {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            observer.poll(panes);
            if let Some(note) = observer.notes.get(&id) {
                return note.text.clone();
            }
            assert!(Instant::now() < deadline, "no note arrived for pane {id}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    #[test]
    fn saved_config_keeps_the_key_private_and_round_trips() {
        let path =
            std::env::temp_dir().join(format!("aura-apis-observer-{}.toml", std::process::id()));
        let config = Config {
            enabled: true,
            api_key: "example-not-a-real-key".to_owned(),
            ..Config::default()
        };
        config.save_to(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(Config::load_from(&path).unwrap(), config);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn presets_pick_their_request_format_and_url() {
        let anthropic = PRESETS
            .iter()
            .find(|preset| preset.name == "Anthropic")
            .unwrap();
        let mut config = Config {
            provider: "Anthropic".to_owned(),
            endpoint: anthropic.endpoint.to_owned(),
            ..Config::default()
        };
        assert_eq!(config.api(), Api::Anthropic);
        assert_eq!(config.url(), "https://api.anthropic.com/v1/messages");
        config.provider = "Custom".to_owned();
        config.endpoint = "http://localhost:9999/v1/".to_owned();
        assert_eq!(config.api(), Api::OpenAi);
        assert_eq!(config.url(), "http://localhost:9999/v1/chat/completions");
        assert_eq!(tail("héllo wörld", 5), "örld");
        assert_eq!(head("abcdef", 3), "abc…");
    }

    #[cfg(unix)]
    #[test]
    fn observer_sends_the_pane_to_the_model_and_shows_its_answer() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            use std::io::Read;
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let count = stream.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..count]);
                if let Some(split) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let length = request[..split]
                        .split(|byte| *byte == b'\n')
                        .find_map(|line| {
                            std::str::from_utf8(line)
                                .ok()?
                                .to_ascii_lowercase()
                                .strip_prefix("content-length: ")?
                                .trim()
                                .parse::<usize>()
                                .ok()
                        })
                        .unwrap_or(0);
                    if request.len() >= split + 4 + length {
                        break;
                    }
                }
            }
            use std::io::Write;
            let body =
                serde_json::json!({"choices": [{"message": {"content": "AURA_NOTE"}}]}).to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            String::from_utf8(request).unwrap()
        });
        let mut observer = observer_pointing_at(endpoint);
        let log =
            std::env::temp_dir().join(format!("aura-apis-observer-log-{}.txt", std::process::id()));
        observer.log = Some(log.clone());
        let mut panes = vec![vec![live_pane(7)]];
        let note = wait_for_note(&mut observer, &mut panes, 7);
        assert_eq!(note, "AURA_NOTE");
        let logged = fs::read_to_string(&log).unwrap();
        assert_eq!(logged.lines().count(), 1, "{logged}");
        let line = logged.trim_end();
        assert!(line.contains("\tAgent pane\tWorking\tAURA_NOTE"), "{line}");
        assert!(timestamp().starts_with(&line[..10]), "{line}");
        fs::remove_file(log).unwrap();
        let request = server.join().unwrap();
        assert!(
            request.starts_with("POST /v1/chat/completions "),
            "{request}"
        );
        assert!(request.contains("Agent pane"), "{request}");
    }

    #[cfg(unix)]
    #[test]
    fn observer_turns_a_failed_request_into_an_error_note() {
        let mut observer = observer_pointing_at("http://127.0.0.1:9/v1".to_owned());
        observer.log = Some(std::env::temp_dir().join(format!(
            "aura-apis-observer-log-err-{}.txt",
            std::process::id()
        )));
        let mut panes = vec![vec![live_pane(1)]];
        assert!(wait_for_note(&mut observer, &mut panes, 1).starts_with("Observer error:"));
        assert_eq!(observer.consecutive_errors, 1);
        assert!(observer.backoff_until.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn failed_polls_back_off_instead_of_hammering_endpoint() {
        let mut observer = observer_pointing_at("http://127.0.0.1:9/v1".to_owned());
        let log = std::env::temp_dir().join(format!(
            "aura-apis-observer-backoff-{}.txt",
            std::process::id()
        ));
        let _ = fs::remove_file(&log);
        observer.log = Some(log.clone());
        let mut panes = vec![vec![live_pane(3)]];
        assert!(wait_for_note(&mut observer, &mut panes, 3).starts_with("Observer error:"));
        assert!(observer.backoff_until.is_some());

        // Even if the pane receives new terminal output while in backoff, poll must not spawn.
        panes[0][0]
            .terminal
            .as_mut()
            .unwrap()
            .input(&[egui::Event::Text("echo more\r".to_owned())])
            .unwrap();
        observer.checked = None;
        observer.poll(&mut panes);
        assert!(observer.pending.is_empty());
        assert!(is_auth_error("Observer error: HTTP 401: INVALID_TOKEN"));
        let _ = fs::remove_file(log);
    }

    #[cfg(unix)]
    #[test]
    fn disabled_observer_never_contacts_the_model() {
        let mut observer = observer_pointing_at("http://127.0.0.1:9/v1".to_owned());
        observer.config.enabled = false;
        let mut panes = vec![vec![live_pane(1)]];
        for _ in 0..3 {
            observer.poll(&mut panes);
        }
        assert!(observer.pending.is_empty());
        assert!(observer.notes.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn observer_direct_chat_answers_with_pane_context() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let count = stream.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..count]);
                if let Some(split) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let length = request[..split]
                        .split(|byte| *byte == b'\n')
                        .find_map(|line| {
                            std::str::from_utf8(line)
                                .ok()?
                                .to_ascii_lowercase()
                                .strip_prefix("content-length: ")?
                                .trim()
                                .parse::<usize>()
                                .ok()
                        })
                        .unwrap_or(0);
                    if request.len() >= split + 4 + length {
                        break;
                    }
                }
            }
            let body = serde_json::json!({
                "choices": [{"message": {"content": "Pane 7 is working normally."}}]
            })
            .to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            String::from_utf8(request).unwrap()
        });

        let mut observer = observer_pointing_at(endpoint);
        let mut panes = vec![vec![live_pane(7)]];
        let tabs = vec!["Terminal 1".to_owned()];
        observer.ask("What is pane 7 doing?", &panes, &tabs, 0, 0);
        assert!(observer.asking);

        let deadline = Instant::now() + Duration::from_secs(5);
        while observer.asking {
            observer.poll(&mut panes);
            assert!(Instant::now() < deadline, "direct chat reply timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(observer.chat.len(), 2);
        assert!(observer.chat[0].from_user);
        assert_eq!(observer.chat[1].text, "Pane 7 is working normally.");
        assert!(!observer.chat[1].is_error);

        let req = server.join().unwrap();
        assert!(req.contains("What is pane 7 doing?"), "{req}");
        assert!(req.contains("Agent pane"), "{req}");
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "needs a local Ollama serving granite4.1:3b"]
    fn live_local_ollama_answers_a_pane() {
        if std::net::TcpStream::connect_timeout(
            &"127.0.0.1:11434".parse().unwrap(),
            Duration::from_secs(2),
        )
        .is_err()
        {
            return;
        }
        let config = Config {
            model: "granite4.1:3b".to_owned(),
            ..Config::default()
        };
        let answer = config
            .observe(
                "Runtime",
                Status::Unknown,
                "$ claude\nClaude Code v2\n> fix the failing test in src/pay.rs\n\n● Bash(cargo test -p pay)\n  ⎿  test refunds_rejected_after_deadline FAILED\n\nDo you want to proceed? ❯ 1. Yes\n  2. No",
            )
            .unwrap();
        eprintln!("{answer}");
        assert!(!answer.is_empty());
    }
}
