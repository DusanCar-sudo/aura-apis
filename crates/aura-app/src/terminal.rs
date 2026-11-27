use std::collections::HashSet;
use std::io::{Read, Write};
use std::sync::{mpsc, Arc, Mutex};

use aura_core::status::{Parser as AgentParser, Status};
use eframe::egui::{self, Color32, Key};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize};

#[derive(Default)]
struct TerminalReplies {
    pending: Vec<u8>,
}

impl vt100::Callbacks for TerminalReplies {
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

struct Screen {
    parser: vt100::Parser<TerminalReplies>,
    agent: AgentParser,
    exited: bool,
    last_output: std::time::Instant,
}

type CellPoint = (u16, u16);

#[derive(Default)]
struct Selection {
    range: Option<(CellPoint, CellPoint)>,
    dragging: bool,
}

impl Selection {
    fn ordered(&self) -> Option<(CellPoint, CellPoint)> {
        let (start, end) = self.range?;
        Some((start.min(end), start.max(end)))
    }
}

/// Wraps a path so the shell reads it as one argument even when it has spaces or quotes.
pub fn quote_path(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

#[cfg(target_os = "linux")]
const AGENT_PROGRAMS: [&str; 15] = [
    "aura",
    "claude",
    "codex",
    "gemini",
    "opencode",
    "aider",
    "goose",
    "qwen",
    "iflow",
    "copilot",
    "cursor-agent",
    "droid",
    "kiro",
    "crush",
    "amp",
];

/// Name of the first known agent program running anywhere below `pid`, if there is one.
#[cfg(target_os = "linux")]
fn agent_program(pid: u32) -> Option<String> {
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
    fn names(pid: u32) -> Vec<String> {
        let mut names = Vec::new();
        if let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) {
            names.push(exe.to_string_lossy().into_owned());
        }
        if let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) {
            names.extend(
                cmdline
                    .split(|byte| *byte == 0)
                    .take(3)
                    .filter_map(|arg| std::str::from_utf8(arg).ok())
                    .map(str::to_owned),
            );
        }
        names
    }
    let (mut level, mut seen) = (vec![pid], HashSet::new());
    for _ in 0..6 {
        let mut next = Vec::new();
        for parent in &level {
            for child in children(*parent) {
                if !seen.insert(child) {
                    continue;
                }
                for name in names(child) {
                    let name = name.rsplit('/').next().unwrap_or(&name);
                    let name = name.trim_end_matches(".exe");
                    if AGENT_PROGRAMS.contains(&name) {
                        return Some(name.to_owned());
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

pub struct Terminal {
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    input: mpsc::SyncSender<Vec<u8>>,
    screen: Arc<Mutex<Screen>>,
    size: PtySize,
    selection: Selection,
    scroll_remainder: f32,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pid: Option<u32>,
    agent: Option<String>,
    agent_checked: Option<std::time::Instant>,
}

impl Terminal {
    pub fn start(ctx: &egui::Context, size: PtySize) -> Result<Self, String> {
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
        let screen = Arc::new(Mutex::new(Screen {
            parser: vt100::Parser::new_with_callbacks(
                size.rows,
                size.cols,
                2000,
                TerminalReplies::default(),
            ),
            agent: AgentParser::default(),
            exited: false,
            last_output: std::time::Instant::now(),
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
                        screen.parser.process(&buffer[..count]);
                        screen.agent.feed(&buffer[..count]);
                        screen.last_output = std::time::Instant::now();
                        let replies = std::mem::take(&mut screen.parser.callbacks_mut().pending);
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
        Ok(Self {
            master: pair.master,
            killer,
            input,
            screen,
            size,
            selection: Selection::default(),
            scroll_remainder: 0.0,
            pid,
            agent: None,
            agent_checked: None,
        })
    }

    /// Agent program running in this pane, rescanned at most once a second.
    pub fn agent(&mut self) -> Option<&str> {
        if self
            .agent_checked
            .is_none_or(|checked| checked.elapsed() >= std::time::Duration::from_secs(1))
        {
            self.agent_checked = Some(std::time::Instant::now());
            #[cfg(target_os = "linux")]
            {
                self.agent = self.pid.and_then(agent_program);
            }
        }
        self.agent.as_deref()
    }

    pub fn idle_for(&self) -> std::time::Duration {
        self.screen.lock().unwrap().last_output.elapsed()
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

    pub fn resize(&mut self, size: PtySize) {
        if self.size != size && self.master.resize(size).is_ok() {
            self.size = size;
            self.selection = Selection::default();
            self.screen
                .lock()
                .unwrap()
                .parser
                .screen_mut()
                .set_size(size.rows, size.cols);
        }
    }

    pub fn select(&mut self, ui: &egui::Ui, area: egui::Rect, cell: egui::Vec2) -> (bool, bool) {
        let (position, pressed, down, released, middle) = ui.input(|input| {
            (
                input.pointer.interact_pos(),
                input.pointer.button_pressed(egui::PointerButton::Primary),
                input.pointer.button_down(egui::PointerButton::Primary),
                input.pointer.button_released(egui::PointerButton::Primary),
                input.pointer.button_pressed(egui::PointerButton::Middle),
            )
        });
        let inside = area.is_positive() && ui.rect_contains_pointer(area);
        let point = |pos: egui::Pos2| {
            let relative = pos - area.min;
            let row = (relative.y / cell.y)
                .floor()
                .clamp(0.0, f32::from(self.size.rows - 1));
            let col = (relative.x / cell.x)
                .round()
                .clamp(0.0, f32::from(self.size.cols));
            (row as u16, col as u16)
        };
        if pressed && inside {
            if let Some(position) = position {
                let cell = point(position);
                self.selection.range = Some((cell, cell));
                self.selection.dragging = true;
            }
        }
        if self.selection.dragging && (down || released) {
            if let (Some(position), Some((_, end))) = (position, &mut self.selection.range) {
                *end = point(position);
            }
        }
        if self.selection.dragging && !down {
            self.selection.dragging = false;
            if released {
                if let Some(text) = self.selected_text() {
                    ui.ctx().copy_text(text);
                }
            }
        }
        (inside && (pressed || middle), inside && middle)
    }

    pub fn selected_text(&self) -> Option<String> {
        let ((start_row, start_col), (end_row, end_col)) = self.selection.ordered()?;
        if (start_row, start_col) == (end_row, end_col) {
            return None;
        }
        let screen = self.screen.lock().unwrap();
        let text = screen
            .parser
            .screen()
            .contents_between(start_row, start_col, end_row, end_col);
        (!text.is_empty()).then_some(text)
    }

    pub fn input(&mut self, events: &[egui::Event]) -> Result<(), &'static str> {
        let mut screen = self.screen.lock().unwrap();
        let vt = screen.parser.screen_mut();
        let mut bytes = Vec::new();
        for event in events {
            match event {
                egui::Event::Text(text) => bytes.extend(text.as_bytes()),
                egui::Event::Ime(egui::ImeEvent::Commit(text)) => bytes.extend(text.as_bytes()),
                egui::Event::Paste(text) => {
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
                        && matches!(key, Key::PageUp | Key::PageDown)
                        && !vt.alternate_screen()
                    {
                        let page = isize::from(vt.size().0 as i16).saturating_sub(1).max(1);
                        let offset = if *key == Key::PageUp { page } else { -page };
                        vt.set_scrollback(vt.scrollback().saturating_add_signed(offset));
                        self.selection = Selection::default();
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
                    if let Some(sequence) = key_sequence(*key, vt.application_cursor(), *modifiers)
                    {
                        bytes.extend(sequence);
                    }
                }
                _ => {}
            }
        }
        if bytes.is_empty() {
            return Ok(());
        }
        self.selection = Selection::default();
        vt.set_scrollback(0);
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
        let vt = state.parser.screen_mut();
        if vt.mouse_protocol_mode() == vt100::MouseProtocolMode::None && !vt.alternate_screen() {
            vt.set_scrollback(vt.scrollback().saturating_add_signed(rows));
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
        let cursor = vt.cursor_position();
        let font = egui::FontId::new(style.size, style.font.clone());
        let selection = self.selection.ordered();
        for row in 0..rows {
            for col in 0..cols {
                let Some(glyph) = vt.cell(row, col) else {
                    continue;
                };
                if glyph.is_wide_continuation() {
                    continue;
                }
                let pos = area.min + egui::vec2(f32::from(col) * cell.x, f32::from(row) * cell.y);
                if pos.x >= area.max.x || pos.y >= area.max.y {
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
                if selection.is_some_and(|(start, end)| start <= (row, col) && (row, col) < end) {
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
                if glyph.underline() {
                    painter.line_segment([rect.left_bottom(), rect.right_bottom()], (1.0_f32, fg));
                }
                if focused
                    && !screen.exited
                    && !vt.hide_cursor()
                    && vt.scrollback() == 0
                    && cursor == (row, col)
                {
                    painter.rect_stroke(rect.shrink(0.5), 0.0, (1.0_f32, style.edge));
                }
            }
        }
    }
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
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while agent_program(fake.id()).is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "agent script never appeared below sh"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(agent_program(fake.id()), Some("claude".to_owned()));
        assert_eq!(agent_program(plain.id()), None);
        fake.kill().unwrap();
        plain.kill().unwrap();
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
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !terminal.contents().lines().any(|line| line == "200") {
            assert!(
                std::time::Instant::now() < deadline,
                "{:?}",
                terminal.contents()
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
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
        render(vec![egui::Event::PointerMoved(end)]);
        let selected = terminal.selected_text();
        assert!(selected.is_some());
        terminal.wheel(1000.0, area, end, cell);
        assert_eq!(terminal.selected_text().map(|_| ()), selected.map(|_| ()));
        assert_ne!(terminal.contents(), bottom);
    }

    #[test]
    fn mouse_wheel_reports_use_one_based_terminal_coordinates() {
        let mut report = Vec::new();
        mouse_wheel_report(&mut report, vt100::MouseProtocolEncoding::Sgr, 64, 12, 3);
        assert_eq!(report, b"\x1b[<64;12;3M");
    }

    #[test]
    fn answers_conpty_startup_queries_split_across_reads() {
        let mut parser = vt100::Parser::new_with_callbacks(24, 80, 0, TerminalReplies::default());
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
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if terminal.contents().contains("REPORT_OK") {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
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
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !terminal.contents().starts_with("FIRST SECOND") {
            assert!(
                std::time::Instant::now() < deadline,
                "{:?}",
                terminal.contents()
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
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
                        terminal.select(
                            ui,
                            egui::Rect::from_min_size(origin, egui::vec2(760.0, 330.0)),
                            egui::vec2(10.0, 13.0),
                        );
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
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if terminal.contents().contains("AURA_LIVE_TERMINAL") {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("live terminal output was {:?}", terminal.contents());
    }
}
