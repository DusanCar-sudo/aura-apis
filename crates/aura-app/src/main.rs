#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod keybindings;
mod observer;
mod terminal;
mod image_gen;
mod image_gen_ui;

use keybindings::{Action, Keybindings};
use observer::{Config as ObserverSettings, Observer, PRESETS};
use image_gen::{GenerationTarget, ImageGenConfig, ImageGenerator};
use image_gen_ui::{ImageGenDialog, ImageGallery};

use aura_core::status::Status;
use eframe::egui::{self, Color32, Frame, RichText, Stroke};

const BACKGROUND: Color32 = Color32::from_rgb(4, 7, 12);
const BORDER: Color32 = Color32::from_rgb(24, 45, 62);
const CYAN: Color32 = Color32::from_rgb(0, 229, 255);
const MUTED: Color32 = Color32::from_rgb(133, 158, 178);
const AMBER: Color32 = Color32::from_rgb(255, 188, 89);
const GREEN: Color32 = Color32::from_rgb(102, 229, 170);

const TABS: [&str; 3] = ["Runtime", "Integration", "Release"];

#[derive(Clone)]
struct Toast {
    message: String,
    color: Color32,
    until: std::time::Instant,
}

#[derive(Default, Clone)]
struct AgentIcons {
    antigravity: Option<egui::TextureHandle>,
    claude: Option<egui::TextureHandle>,
    aura: Option<egui::TextureHandle>,
}

impl AgentIcons {
    fn texture(&self, agent: &str) -> Option<&egui::TextureHandle> {
        match agent {
            "antigravity" | "agy" => self.antigravity.as_ref(),
            "claude" => self.claude.as_ref(),
            "aura" => self.aura.as_ref(),
            _ => None,
        }
    }
}

fn agent_display(agent: &str) -> (&str, Color32) {
    match agent {
        "antigravity" | "agy" => ("Antigravity", Color32::from_rgb(56, 189, 248)),
        "claude" => ("Claude", Color32::from_rgb(217, 119, 87)),
        "aura" => ("Aura", CYAN),
        "gemini" => ("Gemini", Color32::from_rgb(139, 92, 246)),
        "codex" => ("Codex", GREEN),
        "opencode" => ("OpenCode", Color32::from_rgb(163, 230, 53)),
        "hermes" => ("Hermes", AMBER),
        other => (other, CYAN),
    }
}

fn pane_effective_status(pane: &Pane) -> (&'static str, Color32) {
    let status = pane.agent_status();
    if status == Status::Unknown && pane.agent.is_some() {
        ("Active", GREEN)
    } else {
        status_label(status)
    }
}

fn paint_agent_icon(ui: &mut egui::Ui, icons: &AgentIcons, agent: &str, size: f32) {
    if let Some(tex) = icons.texture(agent) {
        ui.add(egui::Image::new((tex.id(), egui::vec2(size, size))).rounding(4.0));
        return;
    }
    let (label, color) = agent_display(agent);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    ui.painter().rect(
        rect,
        4.0,
        color.gamma_multiply(0.18),
        Stroke::new(1.0_f32, color.gamma_multiply(0.7)),
    );
    let ch = label.chars().next().unwrap_or('A').to_ascii_uppercase();
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        ch,
        egui::FontId::monospace((size * 0.62).max(9.0)),
        color,
    );
}

fn detect_hostname() -> String {
    for var in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(val) = std::env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    #[cfg(target_os = "linux")]
    if let Ok(name) = std::fs::read_to_string("/etc/hostname") {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    "local-host".to_owned()
}

fn os_label() -> &'static str {
    #[cfg(target_os = "linux")]
    {
        if std::path::Path::new("/etc/arch-release").exists() {
            "Arch Linux"
        } else {
            "Linux"
        }
    }
    #[cfg(target_os = "macos")]
    {
        "macOS"
    }
    #[cfg(target_os = "windows")]
    {
        "Windows"
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        "Desktop"
    }
}

fn configure_visuals(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = egui::Visuals::dark();
    visuals.dark_mode = true;
    visuals.panel_fill = Color32::from_rgb(7, 11, 18);
    visuals.window_fill = Color32::from_rgb(10, 16, 26);
    visuals.extreme_bg_color = Color32::from_rgb(5, 9, 15);
    visuals.faint_bg_color = Color32::from_rgb(13, 21, 33);
    visuals.window_rounding = egui::Rounding::same(10.0);
    visuals.menu_rounding = egui::Rounding::same(8.0);
    visuals.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(30, 54, 74));
    visuals.window_shadow = egui::epaint::Shadow {
        offset: egui::vec2(0.0, 10.0),
        blur: 26.0,
        spread: 0.0,
        color: Color32::from_black_alpha(150),
    };
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: egui::vec2(0.0, 6.0),
        blur: 18.0,
        spread: 0.0,
        color: Color32::from_black_alpha(135),
    };

    let card_stroke = Stroke::new(1.0_f32, Color32::from_rgb(26, 48, 67));
    visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(10, 16, 26);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(202, 216, 230));
    visuals.widgets.noninteractive.bg_stroke = card_stroke;
    visuals.widgets.noninteractive.rounding = egui::Rounding::same(6.0);

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(14, 23, 36);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(12, 20, 32);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(222, 233, 244));
    visuals.widgets.inactive.bg_stroke = card_stroke;
    visuals.widgets.inactive.rounding = egui::Rounding::same(6.0);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(20, 33, 52);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(18, 30, 47);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, CYAN.gamma_multiply(0.55));
    visuals.widgets.hovered.rounding = egui::Rounding::same(6.0);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = Color32::from_rgb(24, 41, 64);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(22, 37, 58);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, CYAN);
    visuals.widgets.active.rounding = egui::Rounding::same(6.0);

    visuals.widgets.open.bg_fill = Color32::from_rgb(20, 33, 52);
    visuals.widgets.open.weak_bg_fill = Color32::from_rgb(18, 30, 47);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, CYAN.gamma_multiply(0.75));
    visuals.widgets.open.rounding = egui::Rounding::same(6.0);

    visuals.selection.bg_fill = Color32::from_rgb(14, 48, 66);
    visuals.selection.stroke = Stroke::new(1.0_f32, CYAN);

    style.visuals = visuals;
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    style.spacing.window_margin = egui::Margin::same(14.0);
    ctx.set_style(style);
}

fn status_label(status: Status) -> (&'static str, Color32) {
    match status {
        Status::Working => ("Working", CYAN),
        Status::Blocked => ("Blocked", AMBER),
        Status::Done => ("Done", GREEN),
        Status::Idle => ("Idle", MUTED),
        Status::Unknown => ("Shell", MUTED),
    }
}

struct Palette {
    name: &'static str,
    background: Color32,
    text: Color32,
    edge: Color32,
}

const fn palette(name: &'static str, bg: [u8; 3], fg: [u8; 3], edge: [u8; 3]) -> Palette {
    Palette {
        name,
        background: Color32::from_rgb(bg[0], bg[1], bg[2]),
        text: Color32::from_rgb(fg[0], fg[1], fg[2]),
        edge: Color32::from_rgb(edge[0], edge[1], edge[2]),
    }
}

const LOGO_PALETTE: usize = 9;

const PALETTES: [Palette; 10] = [
    palette("Aura Obsidian", [7, 13, 22], [210, 224, 234], [0, 229, 255]),
    palette("Nord", [46, 52, 64], [236, 239, 244], [136, 192, 208]),
    palette("Aura Energy", [17, 9, 29], [241, 225, 255], [212, 125, 255]),
    palette(
        "Catppuccin Mocha",
        [30, 30, 46],
        [205, 214, 244],
        [203, 166, 247],
    ),
    palette(
        "Gruvbox Dark",
        [40, 40, 40],
        [235, 219, 178],
        [250, 189, 47],
    ),
    palette(
        "Tokyo Night",
        [26, 27, 38],
        [192, 202, 245],
        [122, 162, 247],
    ),
    palette("Warm Paper", [251, 244, 227], [58, 44, 31], [153, 76, 37]),
    palette(
        "Mono High-Contrast",
        [0, 0, 0],
        [255, 255, 255],
        [255, 255, 255],
    ),
    palette("Aura Emerald", [7, 20, 16], [209, 247, 226], [71, 255, 160]),
    palette(
        "Aura Signature",
        [13, 12, 18],
        [255, 247, 253],
        [255, 101, 194],
    ),
];

struct PaneImage {
    texture: egui::TextureHandle,
    opacity: f32,
}

impl PaneImage {
    fn load(
        ctx: &egui::Context,
        path: impl AsRef<std::path::Path>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
        let max_side = ctx.input(|input| input.max_texture_side).min(4096) as u32;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(max_side);
        limits.max_image_height = Some(max_side);
        limits.max_alloc = Some(80 * 1024 * 1024);
        reader.limits(limits);
        let pixels = reader.decode()?.into_rgba8();
        let texture = ctx.load_texture(
            "pane-background",
            egui::ColorImage::from_rgba_unmultiplied(
                [pixels.width() as usize, pixels.height() as usize],
                pixels.as_raw(),
            ),
            egui::TextureOptions::LINEAR,
        );
        Ok(Self {
            texture,
            opacity: 0.3,
        })
    }

    fn paint(&self, painter: &egui::Painter, rect: egui::Rect) {
        if !rect.is_positive() {
            return;
        }
        let scale = (rect.size() / self.texture.size_vec2()).max_elem();
        let visible = rect.size() / (self.texture.size_vec2() * scale);
        painter.image(
            self.texture.id(),
            rect,
            egui::Rect::from_center_size(egui::pos2(0.5, 0.5), visible),
            Color32::from_white_alpha((self.opacity * 255.0).round() as u8),
        );
    }
}

fn choose_background() -> std::io::Result<Option<std::path::PathBuf>> {
    #[cfg(target_os = "linux")]
    {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        Ok(runtime.block_on(async {
            rfd::AsyncFileDialog::new()
                .set_title("Choose a background image")
                .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                .pick_file()
                .await
                .map(|file| file.path().to_path_buf())
        }))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Ok(rfd::FileDialog::new()
            .set_title("Choose a background image")
            .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
            .pick_file())
    }
}

#[derive(Default)]
struct ImageSettings {
    image: Option<PaneImage>,
    path: String,
    error: Option<String>,
}

impl ImageSettings {
    fn load(&mut self, ctx: &egui::Context, path: &std::path::Path, default_opacity: f32) {
        match PaneImage::load(ctx, path) {
            Ok(mut image) => {
                image.opacity = self
                    .image
                    .as_ref()
                    .map_or(default_opacity, |current| current.opacity);
                self.image = Some(image);
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui, default_opacity: f32) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Browse…").clicked() {
                match choose_background() {
                    Ok(Some(path)) => {
                        self.path = path.to_string_lossy().into_owned();
                        self.load(ui.ctx(), &path, default_opacity);
                    }
                    Ok(None) => {}
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.path)
                    .hint_text("Local image path")
                    .desired_width(200.0),
            );
            if ui
                .add_enabled(
                    !self.path.trim().is_empty(),
                    egui::Button::new("Load image"),
                )
                .clicked()
            {
                let path = std::path::PathBuf::from(self.path.trim());
                self.load(ui.ctx(), &path, default_opacity);
            }
            if ui
                .add_enabled(self.image.is_some(), egui::Button::new("Remove image"))
                .clicked()
            {
                self.image = None;
                self.error = None;
            }
        });
        if let Some(image) = &mut self.image {
            ui.add(egui::Slider::new(&mut image.opacity, 0.0..=1.0).text("Image opacity"));
        }
        if let Some(error) = &self.error {
            ui.colored_label(AMBER, error);
        }
    }
}

#[derive(Clone, PartialEq)]
struct TileStyle {
    background: Color32,
    text: Color32,
    edge: Color32,
    font: egui::FontFamily,
    size: f32,
}

impl TileStyle {
    fn preset(index: usize) -> Self {
        Self {
            background: PALETTES[index].background,
            text: PALETTES[index].text,
            edge: PALETTES[index].edge,
            font: egui::FontFamily::Monospace,
            size: 13.0,
        }
    }
}

struct Pane {
    id: usize,
    name: String,
    label_color: Option<Color32>,
    terminal: Option<terminal::Terminal>,
    terminal_error: Option<String>,
    preset: usize,
    style: Option<TileStyle>,
    background_image: ImageSettings,
    agent: Option<String>,
    search_open: bool,
    search_query: String,
    search_focus: bool,
    saved_cwd: Option<String>,
    saved_transcript: Option<String>,
    saved_agent: Option<terminal::SavedAgentSession>,
    resumed_agent_grace_until: Option<std::time::Instant>,
    is_harness: bool,
    harness: Option<harness_app::App>,
}

impl Pane {
    fn new(id: usize, name: String, preset: usize) -> Self {
        Self {
            id,
            name,
            preset,
            label_color: None,
            terminal: None,
            terminal_error: None,
            style: None,
            background_image: ImageSettings::default(),
            agent: None,
            search_open: false,
            search_query: String::new(),
            search_focus: false,
            saved_cwd: None,
            saved_transcript: None,
            saved_agent: None,
            resumed_agent_grace_until: None,
            is_harness: false,
            harness: None,
        }
    }

    fn resolved_cwd(&self) -> Option<String> {
        self.terminal
            .as_ref()
            .and_then(terminal::Terminal::cwd)
            .or_else(|| self.saved_cwd.clone())
    }

    fn agent_status(&self) -> Status {
        self.terminal
            .as_ref()
            .map_or(Status::Unknown, terminal::Terminal::status)
    }

    fn label_draft(&self, tab: usize) -> PaneLabelDraft {
        PaneLabelDraft {
            tab,
            id: self.id,
            name: self.name.clone(),
            color: self.label_color,
            default_color: self
                .style
                .as_ref()
                .map_or(PALETTES[self.preset].edge, |style| style.edge),
        }
    }

    fn contents(&self) -> String {
        self.terminal
            .as_ref()
            .map_or_else(String::new, terminal::Terminal::contents)
    }
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
enum Direction {
    Right,
    Down,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
enum Layout {
    Leaf(usize),
    Split {
        id: usize,
        direction: Direction,
        ratio: f32,
        first: Box<Layout>,
        second: Box<Layout>,
    },
}

impl Layout {
    fn split(&mut self, target: usize, added: usize, direction: Direction) -> bool {
mod harness_app {
    use eframe::egui;

    pub struct App;

    impl App {
        pub fn new_embedded(_ctx: &egui::Context) -> Self {
            Self
        }

        pub fn update_inside(&mut self, ui: &mut egui::Ui) {
            ui.centered_and_justified(|ui| {
                ui.label("Embedded Aura Harness is not linked in this build.");
            });
        }
    }
}

        match self {
            Self::Leaf(id) if *id == target => {
                *self = Self::Split {
                    id: added,
                    direction,
                    ratio: 0.5,
                    first: Box::new(Self::Leaf(target)),
                    second: Box::new(Self::Leaf(added)),
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => {
                first.split(target, added, direction) || second.split(target, added, direction)
            }
        }
    }

    fn remove(&mut self, target: usize) {
        if let Self::Split { first, second, .. } = self {
            if matches!(**first, Self::Leaf(id) if id == target) {
                *self = std::mem::replace(second.as_mut(), Self::Leaf(target));
            } else if matches!(**second, Self::Leaf(id) if id == target) {
                *self = std::mem::replace(first.as_mut(), Self::Leaf(target));
            } else {
                first.remove(target);
                second.remove(target);
            }
        }
    }

    fn rectangles(
        &mut self,
        area: egui::Rect,
        tiles: &mut Vec<(usize, egui::Rect)>,
        ui: Option<&egui::Ui>,
    ) {
        match self {
            Self::Leaf(id) => tiles.push((*id, area)),
            Self::Split {
                id,
                direction,
                ratio,
                first,
                second,
            } => {
                let (extent, min_size, cursor) = match direction {
                    Direction::Right => {
                        (area.width(), 144.0_f32, egui::CursorIcon::ResizeHorizontal)
                    }
                    Direction::Down => (area.height(), 96.0_f32, egui::CursorIcon::ResizeVertical),
                };
                let gap = (extent / 6.0).clamp(0.0, 4.0);
                let usable = (extent - 2.0 * gap).max(0.0);
                let min_ratio = if usable > 0.0 {
                    (min_size / usable).min(0.5)
                } else {
                    0.5
                };
                let geometry = |ratio: f32| {
                    let mut a = area;
                    let mut b = area;
                    let mut divider = area;
                    let offset = usable * ratio.clamp(min_ratio, 1.0 - min_ratio);
                    match direction {
                        Direction::Right => {
                            a.max.x = area.min.x + offset;
                            b.min.x = a.max.x + 2.0 * gap;
                            divider.min.x = a.max.x;
                            divider.max.x = b.min.x;
                        }
                        Direction::Down => {
                            a.max.y = area.min.y + offset;
                            b.min.y = a.max.y + 2.0 * gap;
                            divider.min.y = a.max.y;
                            divider.max.y = b.min.y;
                        }
                    }
                    (a, b, divider)
                };
                if let Some(ui) = ui {
                    let (_, _, divider) = geometry(*ratio);
                    let response = ui
                        .interact(
                            divider,
                            ui.id().with(("pane-divider", *id)),
                            egui::Sense::drag(),
                        )
                        .on_hover_and_drag_cursor(cursor);
                    if response.dragged() && usable > 0.0 {
                        if let Some(pointer) = response.interact_pointer_pos() {
                            let offset = match direction {
                                Direction::Right => pointer.x - area.min.x,
                                Direction::Down => pointer.y - area.min.y,
                            };
                            *ratio = ((offset - gap) / usable).clamp(min_ratio, 1.0 - min_ratio);
                        }
                    }
                    if response.double_clicked() {
                        *ratio = 0.5;
                    }
                    let (_, _, divider) = geometry(*ratio);
                    let color = if response.hovered() || response.dragged() {
                        CYAN
                    } else {
                        BORDER
                    };
                    let center = divider.center();
                    let thickness = if response.hovered() || response.dragged() {
                        3.0
                    } else {
                        2.0
                    };
                    let handle = match direction {
                        Direction::Right => egui::vec2(thickness, divider.height().min(36.0)),
                        Direction::Down => egui::vec2(divider.width().min(36.0), thickness),
                    };
                    ui.painter().rect_filled(
                        egui::Rect::from_center_size(center, handle),
                        1.0,
                        color,
                    );
                }
                let (a, b, _) = geometry(*ratio);
                first.rectangles(a, tiles, ui);
                second.rectangles(b, tiles, ui);
            }
        }
    }
}

struct PaneLabelDraft {
    tab: usize,
    id: usize,
    name: String,
    color: Option<Color32>,
    default_color: Color32,
}

fn palette_choice(ui: &mut egui::Ui) -> Option<usize> {
    for (index, palette) in PALETTES.iter().enumerate() {
        if ui
            .add(
                egui::Button::new(RichText::new(palette.name).color(label_text(palette.edge)))
                    .fill(palette.edge),
            )
            .clicked()
        {
            ui.close_menu();
            return Some(index);
        }
    }
    None
}

fn apply_palette(pane: &mut Pane, preset: usize, with_label: bool) {
    pane.preset = preset;
    if let Some(previous) = &pane.style {
        let mut style = TileStyle::preset(preset);
        style.font = previous.font.clone();
        style.size = previous.size;
        pane.style = (style != TileStyle::preset(preset)).then_some(style);
    }
    if with_label {
        pane.label_color = Some(PALETTES[preset].edge);
    }
}

fn label_text(color: Color32) -> Color32 {
    let linear = egui::Rgba::from(color);
    let luminance = 0.2126 * linear.r() + 0.7152 * linear.g() + 0.0722 * linear.b();
    let black_contrast = (luminance + 0.05) / 0.05;
    let white_contrast = 1.05 / (luminance + 0.05);
    if black_contrast >= white_contrast {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedPane {
    id: usize,
    name: String,
    preset: usize,
    #[serde(default)]
    label_color: Option<[u8; 3]>,
    #[serde(default = "default_true")]
    font_mono: bool,
    #[serde(default = "default_font_size")]
    font_size: f32,
    #[serde(default)]
    custom_bg: Option<[u8; 3]>,
    #[serde(default)]
    custom_text: Option<[u8; 3]>,
    #[serde(default)]
    custom_edge: Option<[u8; 3]>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    bg_path: Option<String>,
    #[serde(default = "default_pane_opacity")]
    bg_opacity: f32,
    #[serde(default)]
    agent_session: Option<terminal::SavedAgentSession>,
}

fn default_true() -> bool {
    true
}

fn default_font_size() -> f32 {
    13.0
}

fn default_pane_opacity() -> f32 {
    0.3
}

fn default_wallpaper_opacity() -> f32 {
    0.8
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedTab {
    name: String,
    #[serde(default)]
    color: Option<[u8; 3]>,
    #[serde(default)]
    active_pane: usize,
    #[serde(default)]
    zoomed_pane_id: Option<usize>,
    layout: Layout,
    panes: Vec<SavedPane>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedWorkspace {
    #[serde(default)]
    tab: usize,
    #[serde(default)]
    compact: bool,
    #[serde(default)]
    studio: bool,
    #[serde(default)]
    sidebar_width: Option<f32>,
    #[serde(default)]
    window_size: Option<[f32; 2]>,
    #[serde(default)]
    window_pos: Option<[f32; 2]>,
    #[serde(default)]
    maximized: bool,
    #[serde(default)]
    wallpaper_path: Option<String>,
    #[serde(default = "default_wallpaper_opacity")]
    wallpaper_opacity: f32,
    tabs: Vec<SavedTab>,
}

impl SavedWorkspace {
    fn path() -> Option<std::path::PathBuf> {
        if let Some(path) = std::env::var_os("AURA_APIS_WORKSPACE") {
            return Some(path.into());
        }
        keybindings::config_dir().map(|dir| dir.join("workspace.toml"))
    }

    fn panes_dir() -> Option<std::path::PathBuf> {
        Self::path()?
            .parent()
            .map(|parent| parent.join("panes"))
    }

    fn load_raw() -> Option<Self> {
        let path = Self::path()?;
        let text = std::fs::read_to_string(path).ok()?;
        toml::from_str::<Self>(&text).ok()
    }
}

struct Preview {
    tab: usize,
    tab_names: Vec<String>,
    tab_colors: Vec<Option<Color32>>,
    tab_actives: Vec<usize>,
    tab_rename: Option<(usize, String)>,
    logo: Option<egui::TextureHandle>,
    icon: Option<egui::TextureHandle>,
    agent_icons: AgentIcons,
    active: usize,
    compact: bool,
    studio: bool,
    harness_view: bool,
    embedded_harness: Option<harness_app::App>,
    sidebar_width: f32,
    window_size: Option<[f32; 2]>,
    window_pos: Option<[f32; 2]>,
    window_maximized: bool,
    panes: Vec<Vec<Pane>>,
    next_pane_id: usize,
    layouts: Vec<Layout>,
    zoom: Vec<Option<usize>>,
    rename: Option<PaneLabelDraft>,
    wallpaper: ImageSettings,
    wallpaper_open: bool,
    keybindings: Keybindings,
    keybindings_open: bool,
    keybindings_error: Option<String>,
    pending_paste: Option<(usize, usize, std::time::Instant)>,
    pending_media_paste: Option<PendingMediaPaste>,
    live: bool,
    observer: Observer,
    observer_open: bool,
    observer_draft: String,
    // Image generation
    image_generator: Option<ImageGenerator>,
    image_gen_config: ImageGenConfig,
    image_gen_output_dir: std::path::PathBuf,
    image_gen_dialog: ImageGenDialog,
    image_gallery: ImageGallery,
    show_image_gen_settings: bool,
    // Workspace polish & navigation
    palette_open: bool,
    palette_query: String,
    palette_selected: usize,
    palette_focus: bool,
    toast: Option<Toast>,
    hostname: String,
    os_name: &'static str,
    persist_workspace: bool,
    last_saved_toml: String,
    last_save_check: Option<std::time::Instant>,
    pending_bg_loads: Vec<(Option<usize>, String, f32)>,
}

impl Default for Preview {
    fn default() -> Self {
        let panes = TABS
            .iter()
            .map(|_| {
                ["Shell 1", "Shell 2"]
                    .into_iter()
                    .enumerate()
                    .map(|(id, name)| {
                        Pane::new(id, name.to_owned(), if id == 0 { LOGO_PALETTE } else { 1 })
                    })
                    .collect()
            })
            .collect();

        // Image generation output directory
        let image_gen_output_dir = std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".local").join("share"))
            })
            .map(|dir| dir.join("aura-apis").join("generated"))
            .unwrap_or_else(|| std::path::PathBuf::from("/tmp/aura-apis/generated"));

        let image_gen_config = ImageGenConfig::load();

        Self {
            tab: 0,
            tab_names: TABS.map(str::to_owned).to_vec(),
            tab_colors: vec![None; TABS.len()],
            tab_actives: vec![0; TABS.len()],
            tab_rename: None,
            logo: None,
            icon: None,
            agent_icons: AgentIcons::default(),
            active: 0,
            compact: false,
            studio: false,
            harness_view: false,
            embedded_harness: None,
            sidebar_width: 240.0,
            window_size: None,
            window_pos: None,
            window_maximized: false,
            panes,
            next_pane_id: 2,
            layouts: TABS
                .iter()
                .map(|_| Layout::Split {
                    id: 1,
                    direction: Direction::Right,
                    ratio: 0.5,
                    first: Box::new(Layout::Leaf(0)),
                    second: Box::new(Layout::Leaf(1)),
                })
                .collect(),
            zoom: vec![None; TABS.len()],
            rename: None,
            wallpaper: ImageSettings::default(),
            wallpaper_open: false,
            keybindings: Keybindings::default(),
            keybindings_open: false,
            keybindings_error: None,
            pending_paste: None,
            pending_media_paste: None,
            live: false,
            observer: Observer::default(),
            observer_open: false,
            observer_draft: String::new(),
            image_generator: if image_gen_config.enabled {
                Some(ImageGenerator::new(image_gen_config.clone()))
            } else {
                None
            },
            image_gen_config,
            image_gen_output_dir,
            image_gen_dialog: ImageGenDialog::new(),
            image_gallery: ImageGallery::new(),
            show_image_gen_settings: false,
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            palette_focus: false,
            toast: None,
            hostname: detect_hostname(),
            os_name: os_label(),
            persist_workspace: false,
            last_saved_toml: String::new(),
            last_save_check: None,
            pending_bg_loads: Vec::new(),
        }
    }
}

enum PaneAction {
    Add(usize, Direction),
    AddHarness(usize, Direction),
    Remove(usize),
}

fn caption(ui: &mut egui::Ui, label: &str) {
    ui.label(RichText::new(label).monospace().size(11.0).color(MUTED));
}

/// Where a new user gets the API key for a cloud observer provider.
fn key_hint(provider: &str) -> Option<(&'static str, String)> {
    let (url, hint) = match provider {
        "Kilo (free cloud)" => (
            "https://kilo.ai",
            "Free: sign up at kilo.ai, open Settings → API keys, create a token, paste it here",
        ),
        "NVIDIA NIM" => (
            "https://build.nvidia.com",
            "Free tier available: create an nvapi-... key at build.nvidia.com",
        ),
        "OpenAI" => (
            "https://platform.openai.com/api-keys",
            "Create a key at platform.openai.com → API keys (paid account required)",
        ),
        "Anthropic" => (
            "https://console.anthropic.com/settings/keys",
            "Create a key at console.anthropic.com → Settings → API keys",
        ),
        "Google Gemini" => (
            "https://aistudio.google.com/apikey",
            "Free tier available: create a key at aistudio.google.com → Get API key",
        ),
        _ => return None,
    };
    Some((url, hint.to_owned()))
}

enum ClipboardMediaKind {
    Image,
    FilePaths,
}

struct ClipboardMediaResult {
    tab: usize,
    pane_id: usize,
    paths: Vec<String>,
    kind: ClipboardMediaKind,
}

struct PendingMediaPaste {
    rx: std::sync::mpsc::Receiver<Option<ClipboardMediaResult>>,
}

fn clipboard_cache_dir() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".cache")))
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(std::path::PathBuf::from)
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("aura-apis").join("pasted")
}

fn percent_decode_uri_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                decoded.push(value);
                i += 3;
                continue;
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    let text = String::from_utf8_lossy(&decoded).into_owned();
    #[cfg(windows)]
    if text.as_bytes().get(0) == Some(&b'/')
        && text.as_bytes().get(2) == Some(&b':')
        && text.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic)
    {
        return text[1..].to_owned();
    }
    text
}

fn parse_clipboard_uri_list(raw: &str) -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.eq_ignore_ascii_case("copy")
            || trimmed.eq_ignore_ascii_case("cut")
        {
            continue;
        }
        let Some(rest) = trimmed
            .strip_prefix("file://localhost")
            .or_else(|| trimmed.strip_prefix("file://"))
        else {
            continue;
        };
        if !rest.is_empty() {
            paths.push(std::path::PathBuf::from(percent_decode_uri_path(rest)));
        }
    }
    paths
}

fn normalize_pasted_file_uris(text: &str) -> Option<String> {
    let non_empty: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    if non_empty.is_empty() || !non_empty.iter().all(|line| line.starts_with("file://")) {
        return None;
    }
    let paths = parse_clipboard_uri_list(text);
    if paths.is_empty() || !paths.iter().all(|path| path.exists()) {
        return None;
    }
    Some(
        paths
            .iter()
            .map(|path| terminal::quote_path(&path.to_string_lossy()))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn image_ext_from_bytes(bytes: &[u8], hint: &str) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return "png";
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return "jpg";
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return "gif";
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "webp";
    }
    if bytes.starts_with(b"BM") {
        return "bmp";
    }
    let lower = hint.to_ascii_lowercase();
    if lower.contains("webp") {
        "webp"
    } else if lower.contains("jpeg") || lower.contains("jpg") {
        "jpg"
    } else if lower.contains("gif") {
        "gif"
    } else if lower.contains("bmp") {
        "bmp"
    } else {
        "png"
    }
}

fn save_clipboard_bytes_to_dir(
    bytes: &[u8],
    ext: &str,
    dir: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    if bytes.is_empty() {
        return Err("empty clipboard payload".to_owned());
    }
    std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let clean_ext: String = ext
        .trim_start_matches('.')
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    let final_ext = if clean_ext.is_empty() {
        "png"
    } else {
        clean_ext.as_str()
    };
    let path = dir.join(format!("paste-{stamp}-{}-{seq}.{final_ext}", std::process::id()));
    std::fs::write(&path, bytes).map_err(|err| err.to_string())?;
    Ok(path)
}

fn resolve_dropped_file_paths(
    dropped: &[egui::DroppedFile],
    fallback_dir: &std::path::Path,
) -> Vec<String> {
    let mut quoted = Vec::new();
    for file in dropped {
        if let Some(path) = &file.path {
            quoted.push(terminal::quote_path(&path.to_string_lossy()));
        } else if let Some(bytes) = &file.bytes {
            let ext = std::path::Path::new(&file.name)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or_else(|| image_ext_from_bytes(bytes, &file.name));
            if let Ok(saved) = save_clipboard_bytes_to_dir(bytes, ext, fallback_dir) {
                quoted.push(terminal::quote_path(&saved.to_string_lossy()));
            }
        }
    }
    quoted
}

fn read_clipboard_media_paths() -> Option<(Vec<String>, ClipboardMediaKind)> {
    #[cfg(target_os = "linux")]
    {
        let query_cmd = |program: &str, args: &[&str]| -> Option<Vec<u8>> {
            let out = std::process::Command::new(program).args(args).output().ok()?;
            (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
        };
        let try_backend = |targets: Vec<String>, read_mime: &dyn Fn(&str) -> Option<Vec<u8>>| {
            for mime in ["x-special/gnome-copied-files", "text/uri-list"] {
                if let Some(actual) = targets
                    .iter()
                    .find(|t| t.eq_ignore_ascii_case(mime))
                {
                    if let Some(raw) = read_mime(actual) {
                        let text = String::from_utf8_lossy(&raw);
                        let paths: Vec<_> = parse_clipboard_uri_list(&text)
                            .into_iter()
                            .filter(|p| p.exists())
                            .map(|p| terminal::quote_path(&p.to_string_lossy()))
                            .collect();
                        if !paths.is_empty() {
                            return Some((paths, ClipboardMediaKind::FilePaths));
                        }
                    }
                }
            }
            for mime in ["image/png", "image/webp", "image/jpeg", "image/gif", "image/bmp"] {
                if let Some(actual) = targets.iter().find(|t| {
                    let lower = t.trim().to_ascii_lowercase();
                    lower == mime || lower.starts_with(&format!("{mime};"))
                }) {
                    if let Some(bytes) = read_mime(actual) {
                        let ext = image_ext_from_bytes(&bytes, actual);
                        if let Ok(saved) =
                            save_clipboard_bytes_to_dir(&bytes, ext, &clipboard_cache_dir())
                        {
                            return Some((
                                vec![terminal::quote_path(&saved.to_string_lossy())],
                                ClipboardMediaKind::Image,
                            ));
                        }
                    }
                }
            }
            None
        };

        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Some(raw_types) = query_cmd("wl-paste", &["--list-types"]) {
                let targets: Vec<String> = String::from_utf8_lossy(&raw_types)
                    .lines()
                    .map(|l| l.trim().to_owned())
                    .filter(|l| !l.is_empty())
                    .collect();
                if let Some(found) = try_backend(targets, &|mime| {
                    query_cmd("wl-paste", &["--no-newline", "--type", mime])
                }) {
                    return Some(found);
                }
            }
        }
        if std::env::var_os("DISPLAY").is_some() {
            if let Some(raw_targets) =
                query_cmd("xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"])
            {
                let targets: Vec<String> = String::from_utf8_lossy(&raw_targets)
                    .lines()
                    .map(|l| l.trim().to_owned())
                    .filter(|l| !l.is_empty())
                    .collect();
                if let Some(found) = try_backend(targets, &|mime| {
                    query_cmd("xclip", &["-selection", "clipboard", "-t", mime, "-o"])
                }) {
                    return Some(found);
                }
            }
        }
    }
    None
}

impl eframe::App for Preview {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.render(ctx);
    }

    fn on_exit(&mut self) {
        self.save_session(true);
    }
}

impl Preview {
    fn notify(&mut self, message: impl Into<String>, color: Color32) {
        self.toast = Some(Toast {
            message: message.into(),
            color,
            until: std::time::Instant::now() + std::time::Duration::from_millis(2400),
        });
    }

    fn modal_open(&self) -> bool {
        self.rename.is_some()
            || self.tab_rename.is_some()
            || self.wallpaper_open
            || self.keybindings_open
            || self.observer_open
            || self.show_image_gen_settings
            || self.palette_open
            || self.image_gen_dialog.open
            || self.image_gallery.open
    }

    fn write_atomic(path: &std::path::Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        } else {
            let _ = std::fs::write(path, bytes);
        }
    }

    fn save_workspace(&mut self) {
        self.save_session(false);
    }

    fn save_session(&mut self, flush_transcripts: bool) {
        if !self.persist_workspace {
            return;
        }
        let Some(path) = SavedWorkspace::path() else {
            return;
        };
        if self.tab < self.tab_actives.len() {
            self.tab_actives[self.tab] = self.active;
        }
        let now = std::time::Instant::now();
        for tab_panes in &mut self.panes {
            for p in tab_panes {
                if let Some(cwd) = p.resolved_cwd() {
                    p.saved_cwd = Some(cwd);
                }
                if let Some(term) = p.terminal.as_mut() {
                    if let Some(sess) = term.agent_session() {
                        p.saved_agent = Some(sess);
                        p.resumed_agent_grace_until = None;
                    } else if p
                        .resumed_agent_grace_until
                        .is_none_or(|deadline| now >= deadline)
                    {
                        p.saved_agent = None;
                        p.resumed_agent_grace_until = None;
                    }
                }
            }
        }
        let to_rgb = |c: Color32| [c.r(), c.g(), c.b()];
        let tabs = self
            .tab_names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let panes = self.panes[i]
                    .iter()
                    .map(|p| {
                        let base = TileStyle::preset(p.preset);
                        let style = p.style.as_ref();
                        let bg_path = p
                            .background_image
                            .image
                            .is_some()
                            .then(|| p.background_image.path.trim().to_owned())
                            .filter(|s| !s.is_empty());
                        let bg_opacity = p
                            .background_image
                            .image
                            .as_ref()
                            .map_or(default_pane_opacity(), |img| img.opacity);
                        SavedPane {
                            id: p.id,
                            name: p.name.clone(),
                            preset: p.preset,
                            label_color: p.label_color.map(to_rgb),
                            font_mono: style.is_none_or(|s| s.font == egui::FontFamily::Monospace),
                            font_size: style.map_or(base.size, |s| s.size),
                            custom_bg: style
                                .filter(|s| s.background != base.background)
                                .map(|s| to_rgb(s.background)),
                            custom_text: style
                                .filter(|s| s.text != base.text)
                                .map(|s| to_rgb(s.text)),
                            custom_edge: style
                                .filter(|s| s.edge != base.edge)
                                .map(|s| to_rgb(s.edge)),
                            cwd: p.saved_cwd.clone(),
                            bg_path,
                            bg_opacity,
                            agent_session: p.saved_agent.clone(),
                        }
                    })
                    .collect();
                SavedTab {
                    name: name.clone(),
                    color: self.tab_colors[i].map(to_rgb),
                    active_pane: self.tab_actives.get(i).copied().unwrap_or(0),
                    zoomed_pane_id: self.zoom.get(i).copied().flatten(),
                    layout: self.layouts[i].clone(),
                    panes,
                }
            })
            .collect();
        let wallpaper_path = self
            .wallpaper
            .image
            .is_some()
            .then(|| self.wallpaper.path.trim().to_owned())
            .filter(|s| !s.is_empty());
        let wallpaper_opacity = self
            .wallpaper
            .image
            .as_ref()
            .map_or(default_wallpaper_opacity(), |img| img.opacity);
        let saved = SavedWorkspace {
            tab: self.tab,
            compact: self.compact,
            studio: self.studio,
            sidebar_width: Some(self.sidebar_width.clamp(190.0, 330.0)),
            window_size: self.window_size,
            window_pos: self.window_pos,
            maximized: self.window_maximized,
            wallpaper_path,
            wallpaper_opacity,
            tabs,
        };
        if let Ok(text) = toml::to_string_pretty(&saved) {
            if text != self.last_saved_toml {
                Self::write_atomic(&path, text.as_bytes());
                self.last_saved_toml = text;
            }
        }
        if flush_transcripts {
            if let Some(dir) = SavedWorkspace::panes_dir() {
                let _ = std::fs::create_dir_all(&dir);
                let mut live_files = std::collections::HashSet::new();
                for (tab_idx, tab_panes) in self.panes.iter().enumerate() {
                    for p in tab_panes {
                        let fname = format!("tab-{tab_idx}-pane-{}.txt", p.id);
                        live_files.insert(fname.clone());
                        if let Some(term) = &p.terminal {
                            let snap = term.recent_transcript(120);
                            if !snap.is_empty() {
                                let pfile = dir.join(&fname);
                                if std::fs::read_to_string(&pfile).ok().as_deref() != Some(snap.as_str()) {
                                    Self::write_atomic(&pfile, snap.as_bytes());
                                }
                            }
                        }
                    }
                }
                if let Ok(entries) = std::fs::read_dir(&dir) {
                    for entry in entries.flatten() {
                        if let Some(name) = entry.file_name().to_str() {
                            if name.ends_with(".txt") && !live_files.contains(name) {
                                let _ = std::fs::remove_file(entry.path());
                            }
                        }
                    }
                }
            }
        }
    }

    fn load_workspace(&mut self) {
        let Some(saved) = SavedWorkspace::load_raw() else {
            return;
        };
        if saved.tabs.is_empty() {
            return;
        }
        let from_rgb = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
        let mut max_id = 0_usize;
        let mut tab_names = Vec::with_capacity(saved.tabs.len());
        let mut tab_colors = Vec::with_capacity(saved.tabs.len());
        let mut tab_actives = Vec::with_capacity(saved.tabs.len());
        let mut zoom = Vec::with_capacity(saved.tabs.len());
        let mut panes_all = Vec::with_capacity(saved.tabs.len());
        let mut layouts = Vec::with_capacity(saved.tabs.len());
        let panes_dir = SavedWorkspace::panes_dir();
        let mut pending_bg_loads = Vec::new();
        for (tab_idx, t) in saved.tabs.into_iter().enumerate() {
            if t.panes.is_empty() {
                continue;
            }
            let mut tab_panes = Vec::with_capacity(t.panes.len());
            for sp in t.panes {
                max_id = max_id.max(sp.id + 1);
                let preset = sp.preset.min(PALETTES.len() - 1);
                let mut pane = Pane::new(sp.id, sp.name, preset);
                pane.label_color = sp.label_color.map(from_rgb);
                pane.saved_cwd = sp.cwd.filter(|d| std::path::Path::new(d).is_dir());
                pane.saved_agent = sp
                    .agent_session
                    .filter(|s| !s.resume_cmd.trim().is_empty());
                if let Some(saved_agent) = &pane.saved_agent {
                    pane.agent = Some(saved_agent.agent.clone());
                }
                if let Some(dir) = &panes_dir {
                    let pfile = dir.join(format!("tab-{tab_idx}-pane-{}.txt", sp.id));
                    if let Ok(text) = std::fs::read_to_string(pfile) {
                        if !text.trim().is_empty() {
                            pane.saved_transcript = Some(text);
                        }
                    }
                }
                if let Some(bg_path) = sp.bg_path.filter(|p| !p.trim().is_empty()) {
                    pane.background_image.path = bg_path.clone();
                    pending_bg_loads.push((Some(sp.id), bg_path, sp.bg_opacity));
                }
                let base = TileStyle::preset(preset);
                let mut style = base.clone();
                style.font = if sp.font_mono {
                    egui::FontFamily::Monospace
                } else {
                    egui::FontFamily::Proportional
                };
                style.size = sp.font_size.clamp(9.0, 28.0);
                if let Some(bg) = sp.custom_bg {
                    style.background = from_rgb(bg);
                }
                if let Some(fg) = sp.custom_text {
                    style.text = from_rgb(fg);
                }
                if let Some(ed) = sp.custom_edge {
                    style.edge = from_rgb(ed);
                }
                pane.style = (style != base).then_some(style);
                tab_panes.push(pane);
            }
            let active_pane = t.active_pane.min(tab_panes.len() - 1);
            let valid_zoom = t
                .zoomed_pane_id
                .filter(|zid| tab_panes.iter().any(|p| p.id == *zid));
            tab_names.push(t.name);
            tab_colors.push(t.color.map(from_rgb));
            tab_actives.push(active_pane);
            zoom.push(valid_zoom);
            panes_all.push(tab_panes);
            layouts.push(t.layout);
        }
        if !tab_names.is_empty() {
            let tab_len = tab_names.len();
            self.tab_names = tab_names;
            self.tab_colors = tab_colors;
            self.tab_actives = tab_actives;
            self.panes = panes_all;
            self.layouts = layouts;
            self.zoom = zoom;
            self.tab = saved.tab.min(tab_len - 1);
            self.active = self.tab_actives[self.tab];
            self.compact = saved.compact;
            self.studio = saved.studio;
            if let Some(w) = saved.sidebar_width {
                self.sidebar_width = w.clamp(190.0, 330.0);
            }
            self.window_size = saved.window_size;
            self.window_pos = saved.window_pos;
            self.window_maximized = saved.maximized;
            if let Some(wp_path) = saved.wallpaper_path.filter(|p| !p.trim().is_empty()) {
                self.wallpaper.path = wp_path.clone();
                pending_bg_loads.push((None, wp_path, saved.wallpaper_opacity));
            }
            self.pending_bg_loads = pending_bg_loads;
            self.next_pane_id = self.next_pane_id.max(max_id);
        }
    }

    fn restore_images(&mut self, ctx: &egui::Context) {
        let items = std::mem::take(&mut self.pending_bg_loads);
        for (target_pane, path, opacity) in items {
            let pb = std::path::PathBuf::from(&path);
            if !pb.is_file() {
                continue;
            }
            match target_pane {
                None => {
                    self.wallpaper.load(ctx, &pb, opacity);
                    if let Some(img) = &mut self.wallpaper.image {
                        img.opacity = opacity.clamp(0.0, 1.0);
                    }
                }
                Some(pane_id) => {
                    for tab_panes in &mut self.panes {
                        if let Some(pane) = tab_panes.iter_mut().find(|p| p.id == pane_id) {
                            pane.background_image.load(ctx, &pb, opacity);
                            if let Some(img) = &mut pane.background_image.image {
                                img.opacity = opacity.clamp(0.0, 1.0);
                            }
                            break;
                        }
                    }
                }
            }
        }
    }

    fn switch_tab(&mut self, next_tab: usize) {
        if next_tab >= self.tab_names.len() {
            return;
        }
        if self.tab < self.tab_actives.len() {
            self.tab_actives[self.tab] = self.active;
        }
        self.tab = next_tab;
        self.active = self
            .tab_actives
            .get(next_tab)
            .copied()
            .unwrap_or(0)
            .min(self.panes[next_tab].len() - 1);
        self.studio = false;
        self.save_workspace();
    }

    fn cycle_tab(&mut self, delta: isize) {
        if self.tab_names.len() <= 1 {
            return;
        }
        let len = self.tab_names.len() as isize;
        let next = (self.tab as isize + delta).rem_euclid(len) as usize;
        self.switch_tab(next);
    }

    fn cycle_pane(&mut self, delta: isize) {
        let len = self.panes[self.tab].len();
        if len <= 1 {
            return;
        }
        self.active = (self.active as isize + delta).rem_euclid(len as isize) as usize;
        if self.tab < self.tab_actives.len() {
            self.tab_actives[self.tab] = self.active;
        }
        self.zoom[self.tab] = self.zoom[self.tab].map(|_| self.panes[self.tab][self.active].id);
        self.studio = false;
        self.save_workspace();
    }

    fn close_tab(&mut self, index: usize) {
        if self.tab_names.len() <= 1 || index >= self.tab_names.len() {
            return;
        }
        self.tab_names.remove(index);
        self.tab_colors.remove(index);
        if index < self.tab_actives.len() {
            self.tab_actives.remove(index);
        }
        self.panes.remove(index);
        self.layouts.remove(index);
        self.zoom.remove(index);
        if self.tab >= self.tab_names.len() {
            self.tab = self.tab_names.len() - 1;
        } else if self.tab > index {
            self.tab -= 1;
        }
        self.active = self
            .tab_actives
            .get(self.tab)
            .copied()
            .unwrap_or(0)
            .min(self.panes[self.tab].len() - 1);
        self.save_workspace();
    }

    fn update_panes(&mut self, action: PaneAction) {
        let panes = &mut self.panes[self.tab];
        match action {
            PaneAction::Add(index, direction) => {
                let id = self.next_pane_id;
                let cwd = panes[index].resolved_cwd();
                self.next_pane_id += 1;
                self.layouts[self.tab].split(panes[index].id, id, direction);
                self.zoom[self.tab] = None;
                let mut added = Pane::new(id, format!("Pane {}", id + 1), LOGO_PALETTE);
                added.saved_cwd = cwd;
                panes.insert(index + 1, added);
                self.active = index + 1;
                if self.tab < self.tab_actives.len() {
                    self.tab_actives[self.tab] = self.active;
                }
                self.save_workspace();
            }
            PaneAction::AddHarness(index, direction) => {
                let id = self.next_pane_id;
                self.next_pane_id += 1;
                self.layouts[self.tab].split(panes[index].id, id, direction);
                self.zoom[self.tab] = None;
                let mut added = Pane::new(id, "Aura Harness".to_owned(), LOGO_PALETTE);
                added.is_harness = true;
                panes.insert(index + 1, added);
                self.active = index + 1;
                if self.tab < self.tab_actives.len() {
                    self.tab_actives[self.tab] = self.active;
                }
                self.save_workspace();
            }
            PaneAction::Remove(index) if panes.len() > 1 => {
                let id = panes.remove(index).id;
                self.layouts[self.tab].remove(id);
                if self.zoom[self.tab] == Some(id) {
                    self.zoom[self.tab] = None;
                }
                if self.active > index {
                    self.active -= 1;
                }
                self.active = self.active.min(panes.len() - 1);
                if self.tab < self.tab_actives.len() {
                    self.tab_actives[self.tab] = self.active;
                }
                self.save_workspace();
            }
            PaneAction::Remove(_) => {}
        }
    }

    fn new_tab(&mut self) {
        if self.tab < self.tab_actives.len() {
            self.tab_actives[self.tab] = self.active;
        }
        let id = self.next_pane_id;
        let inherited_cwd = self.panes[self.tab]
            .get(self.active)
            .and_then(Pane::resolved_cwd);
        self.next_pane_id += 1;
        let idx = self.tab_names.len() + 1;
        self.tab = self.tab_names.len();
        self.tab_names.push(format!("Terminal {idx}"));
        let mut p = Pane::new(id, "Shell".to_owned(), LOGO_PALETTE);
        p.saved_cwd = inherited_cwd;
        self.panes.push(vec![p]);
        self.layouts.push(Layout::Leaf(id));
        self.tab_colors.push(None);
        self.tab_actives.push(0);
        self.zoom.push(None);
        self.active = 0;
        self.studio = false;
        self.save_workspace();
    }

    fn apply_generated_image(&mut self, ctx: &egui::Context, target: &GenerationTarget, path: &std::path::Path, image: &crate::image_gen::GeneratedImage) {
        let saved_path = path.to_string_lossy().into_owned();
        let mut applied = false;
        match target {
            GenerationTarget::PaneBackground(pane_id) => {
                // Find the pane and apply the background
                for tab_panes in &mut self.panes {
                    for pane in tab_panes {
                        if pane.id == *pane_id {
                            if let Ok(loaded) = image::load_from_memory(&image.data) {
                                let _max_side = ctx.input(|input| input.max_texture_side).min(4096) as u32;
                                let rgba = loaded.to_rgba8();
                                let texture = ctx.load_texture(
                                    format!("pane_bg_{}", pane_id),
                                    egui::ColorImage::from_rgba_unmultiplied(
                                        [rgba.width() as usize, rgba.height() as usize],
                                        rgba.as_raw(),
                                    ),
                                    egui::TextureOptions::LINEAR,
                                );
                                pane.background_image = ImageSettings {
                                    image: Some(PaneImage { texture, opacity: 0.3 }),
                                    path: saved_path.clone(),
                                    error: None,
                                };
                                applied = true;
                            }
                            break;
                        }
                    }
                }
            }
            GenerationTarget::WorkspaceBackground => {
                if let Ok(loaded) = image::load_from_memory(&image.data) {
                    let _max_side = ctx.input(|input| input.max_texture_side).min(4096) as u32;
                    let rgba = loaded.to_rgba8();
                    let texture = ctx.load_texture(
                        "workspace_bg",
                        egui::ColorImage::from_rgba_unmultiplied(
                            [rgba.width() as usize, rgba.height() as usize],
                            rgba.as_raw(),
                        ),
                        egui::TextureOptions::LINEAR,
                    );
                    self.wallpaper = ImageSettings {
                        image: Some(PaneImage { texture, opacity: 0.3 }),
                        path: saved_path,
                        error: None,
                    };
                    applied = true;
                }
            }
            GenerationTarget::Gallery => {
                // Just saved to disk, nothing to apply
            }
        }
        if applied {
            self.save_workspace();
        }
    }

    fn menu_bar(&mut self, ctx: &egui::Context) -> bool {
        let mut open = false;
        egui::TopBottomPanel::top("app-menu")
            .frame(
                Frame::none()
                    .fill(Color32::from_rgb(8, 13, 22))
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(egui::Margin::symmetric(10.0, 3.0)),
            )
            .show(ctx, |ui| {
                egui::menu::bar(ui, |ui| {
                    ui.menu_button("File", |ui| {
                        open = true;
                        if ui.button("New tab  (Ctrl+Shift+T)").clicked() {
                            self.new_tab();
                            ui.close_menu();
                        }
                        if ui.button("Split right  (Ctrl+Shift+Right)").clicked() {
                            self.update_panes(PaneAction::Add(self.active, Direction::Right));
                            self.studio = false;
                            ui.close_menu();
                        }
                        if ui.button("Split down  (Ctrl+Shift+Down)").clicked() {
                            self.update_panes(PaneAction::Add(self.active, Direction::Down));
                            self.studio = false;
                            self.harness_view = false;
                            ui.close_menu();
                        }
                        if ui.button("Split right with Aura Harness").clicked() {
                            self.update_panes(PaneAction::AddHarness(self.active, Direction::Right));
                            self.studio = false;
                            self.harness_view = false;
                            ui.close_menu();
                        }
                        if ui.button("Split down with Aura Harness").clicked() {
                            self.update_panes(PaneAction::AddHarness(self.active, Direction::Down));
                            self.studio = false;
                            self.harness_view = false;
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(self.tab_names.len() > 1, egui::Button::new("Close tab"))
                            .clicked()
                        {
                            self.close_tab(self.tab);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Workspace wallpaper…").clicked() {
                            self.wallpaper_open = true;
                            ui.close_menu();
                        }
                        if ui.button("Launch Aura Harness").clicked() {
                            let _ = std::process::Command::new("aura-harness-launch")
                                .spawn()
                                .or_else(|_| std::process::Command::new("aura-harness").spawn());
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(
                                self.wallpaper.image.is_some(),
                                egui::Button::new("Remove wallpaper"),
                            )
                            .clicked()
                        {
                            self.wallpaper.image = None;
                            self.wallpaper.path.clear();
                            self.save_workspace();
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Close window").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Generate", |ui| {
                        open = true;
                        let can_generate = self.image_generator.is_some();
                        if ui
                            .add_enabled(can_generate, egui::Button::new("Generate workspace background…"))
                            .clicked()
                        {
                            let pane = &self.panes[self.tab][self.active];
                            let (w, h) = if let Some(term) = &pane.terminal {
                                let size = term.size();
                                (size.cols as u32 * 10, size.rows as u32 * 20)
                            } else {
                                (1024, 1024)
                            };
                            self.image_gen_dialog
                                .open_for(GenerationTarget::WorkspaceBackground, Some((w, h)));
                            self.image_gen_dialog.generation_target =
                                Some(GenerationTarget::WorkspaceBackground);
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(can_generate, egui::Button::new("Generate pane background…"))
                            .clicked()
                        {
                            let pane = &self.panes[self.tab][self.active];
                            let (w, h) = if let Some(term) = &pane.terminal {
                                let size = term.size();
                                (size.cols as u32 * 10, size.rows as u32 * 20)
                            } else {
                                (1024, 1024)
                            };
                            self.image_gen_dialog.open_for(
                                GenerationTarget::PaneBackground(self.panes[self.tab][self.active].id),
                                Some((w, h)),
                            );
                            self.image_gen_dialog.generation_target = Some(
                                GenerationTarget::PaneBackground(self.panes[self.tab][self.active].id),
                            );
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(can_generate, egui::Button::new("Open gallery…"))
                            .clicked()
                        {
                            self.image_gallery.open = true;
                            self.image_gallery.load_from_dir(&self.image_gen_output_dir, ctx);
                            ui.close_menu();
                        }
                        if !can_generate {
                            ui.label(
                                RichText::new("Enable in Settings → Image Generation")
                                    .color(MUTED)
                                    .small(),
                            );
                        }
                    });
                    ui.menu_button("Edit", |ui| {
                        open = true;
                        if ui.button("Find in pane…  (Ctrl+Shift+F)").clicked() {
                            let pane = &mut self.panes[self.tab][self.active];
                            pane.search_open = true;
                            pane.search_focus = true;
                            ui.close_menu();
                        }
                        if ui.button("Command palette…  (Ctrl+Shift+P)").clicked() {
                            self.palette_open = true;
                            self.palette_query.clear();
                            self.palette_selected = 0;
                            self.palette_focus = true;
                            ui.close_menu();
                        }
                        if ui.button("Clear terminal screen").clicked() {
                            if let Some(term) = &mut self.panes[self.tab][self.active].terminal {
                                term.clear_screen();
                            }
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Copy terminal output").clicked() {
                            let contents = self.panes[self.tab][self.active].contents();
                            ctx.copy_text(contents);
                            self.notify("Copied pane output", GREEN);
                            ui.close_menu();
                        }
                        if ui.button("Rename pane…").clicked() {
                            self.rename =
                                Some(self.panes[self.tab][self.active].label_draft(self.tab));
                            ui.close_menu();
                        }
                        if ui.button("Paste").clicked() {
                            self.request_paste(ctx);
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Keybindings…").clicked() {
                            self.keybindings_open = true;
                            ui.close_menu();
                        }
                        if ui.button("Reload keybindings").clicked() {
                            self.reload_keybindings();
                            self.keybindings_open = self.keybindings_error.is_some();
                            if self.keybindings_error.is_none() {
                                self.notify("Keybindings reloaded", CYAN);
                            }
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("Settings", |ui| {
                        open = true;
                        if ui.button("Observer agent…").clicked() {
                            self.observer_open = true;
                            ui.close_menu();
                        }
                        if ui.button("Image generation…").clicked() {
                            self.show_image_gen_settings = true;
                            ui.close_menu();
                        }
                    });
                    ui.menu_button("View", |ui| {
                        open = true;
                        if ui
                            .button(if self.compact {
                                "Expand sidebar"
                            } else {
                                "Compact sidebar"
                            })
                            .clicked()
                        {
                            self.compact = !self.compact;
                            self.save_workspace();
                            ui.close_menu();
                        }
                        if ui
                            .button(if self.zoom[self.tab].is_some() {
                                "Unzoom pane"
                            } else {
                                "Zoom pane"
                            })
                            .clicked()
                        {
                            self.zoom[self.tab] = if self.zoom[self.tab].is_some() {
                                None
                            } else {
                                Some(self.panes[self.tab][self.active].id)
                            };
                            ui.close_menu();
                        }
                        if ui.selectable_label(self.studio, "Theme Studio").clicked() {
                            self.studio = !self.studio;
                            ui.close_menu();
                        }
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("⌘ Commands").size(11.0).color(CYAN),
                                )
                                .small(),
                            )
                            .on_hover_text("Command palette (Ctrl+Shift+P)")
                            .clicked()
                        {
                            self.palette_open = !self.palette_open;
                            self.palette_query.clear();
                            self.palette_selected = 0;
                            self.palette_focus = true;
                        }
                        let searching = self.panes[self.tab][self.active].search_open;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Find")
                                        .size(11.0)
                                        .color(if searching { CYAN } else { MUTED }),
                                )
                                .small(),
                            )
                            .on_hover_text("Find in active pane (Ctrl+Shift+F)")
                            .clicked()
                        {
                            let pane = &mut self.panes[self.tab][self.active];
                            pane.search_open = !pane.search_open;
                            if pane.search_open {
                                pane.search_focus = true;
                            } else if let Some(term) = &mut pane.terminal {
                                pane.search_query.clear();
                                term.clear_search();
                            }
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Split Row").size(11.0).color(MUTED),
                                )
                                .small(),
                            )
                            .on_hover_text("Split active pane down (Ctrl+Shift+Down)")
                            .clicked()
                        {
                            self.update_panes(PaneAction::Add(self.active, Direction::Down));
                            self.studio = false;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Split Col").size(11.0).color(MUTED),
                                )
                                .small(),
                            )
                            .on_hover_text("Split active pane right (Ctrl+Shift+Right)")
                            .clicked()
                        {
                            self.update_panes(PaneAction::Add(self.active, Direction::Right));
                            self.studio = false;
                        }

                        // Jumpable attention counter when any pane is Blocked or Done
                        let mut blocked: Option<(usize, usize, usize)> = None;
                        let mut done: Option<(usize, usize, usize)> = None;
                        for (t_i, panes) in self.panes.iter().enumerate() {
                            for (p_i, pane) in panes.iter().enumerate() {
                                match pane.agent_status() {
                                    Status::Blocked => {
                                        let count = blocked.map_or(1, |(_, _, c)| c + 1);
                                        blocked = Some((
                                            blocked.map_or(t_i, |(t, _, _)| t),
                                            blocked.map_or(p_i, |(_, p, _)| p),
                                            count,
                                        ));
                                    }
                                    Status::Done => {
                                        let count = done.map_or(1, |(_, _, c)| c + 1);
                                        done = Some((
                                            done.map_or(t_i, |(t, _, _)| t),
                                            done.map_or(p_i, |(_, p, _)| p),
                                            count,
                                        ));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if let Some((t_i, p_i, count)) = blocked {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!("! {count} Blocked"))
                                            .size(11.0)
                                            .color(Color32::BLACK)
                                            .strong(),
                                    )
                                    .fill(AMBER)
                                    .small(),
                                )
                                .on_hover_text("Jump to blocked agent pane")
                                .clicked()
                            {
                                self.tab = t_i;
                                self.active = p_i;
                                self.zoom[t_i] = None;
                                self.studio = false;
                            }
                        } else if let Some((t_i, p_i, count)) = done {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!("✓ {count} Done"))
                                            .size(11.0)
                                            .color(Color32::BLACK)
                                            .strong(),
                                    )
                                    .fill(GREEN)
                                    .small(),
                                )
                                .on_hover_text("Jump to finished agent pane")
                                .clicked()
                            {
                                self.tab = t_i;
                                self.active = p_i;
                                self.zoom[t_i] = None;
                                self.studio = false;
                            }
                        }
                    });
                });
            });
        open
    }

    fn reload_keybindings(&mut self) {
        match Keybindings::load() {
            Ok(bindings) => {
                self.keybindings = bindings;
                self.keybindings_error = None;
            }
            Err(error) => self.keybindings_error = Some(error),
        }
    }

    fn request_paste(&mut self, ctx: &egui::Context) {
        self.pending_paste = Some((
            self.tab,
            self.panes[self.tab][self.active].id,
            std::time::Instant::now() + std::time::Duration::from_millis(350),
        ));
        self.pending_media_paste = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }

    fn terminal_keyboard(&mut self, ctx: &egui::Context) {
        if let Some(pending_media) = self.pending_media_paste.take() {
            match pending_media.rx.try_recv() {
                Ok(Some(result)) => {
                    if result.tab == self.tab
                        && result.pane_id == self.panes[self.tab][self.active].id
                    {
                        let joined = result.paths.join(" ");
                        let count = result.paths.len();
                        let pane = &mut self.panes[self.tab][self.active];
                        if let Some(terminal) = pane.terminal.as_mut() {
                            pane.terminal_error = terminal
                                .input(&[egui::Event::Paste(joined)])
                                .err()
                                .map(str::to_owned);
                            let label = match result.kind {
                                ClipboardMediaKind::Image => "Pasted clipboard image path",
                                ClipboardMediaKind::FilePaths => {
                                    if count > 1 {
                                        "Pasted clipboard file paths"
                                    } else {
                                        "Pasted clipboard file path"
                                    }
                                }
                            };
                            self.notify(label, GREEN);
                        }
                    }
                }
                Ok(None) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.pending_media_paste = Some(pending_media);
                    ctx.request_repaint_after(std::time::Duration::from_millis(16));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        let (mut events, modifiers) = ctx.input(|input| (input.events.clone(), input.modifiers));
        let now = std::time::Instant::now();
        let pending = self.pending_paste;
        let requested = pending.is_some_and(|(_, _, deadline)| now <= deadline);
        let has_clipboard_text = events
            .iter()
            .any(|event| matches!(event, egui::Event::Paste(_)));
        if let Some((tab, id, deadline)) = pending {
            if has_clipboard_text {
                self.pending_paste = None;
                self.pending_media_paste = None;
                if tab != self.tab || id != self.panes[self.tab][self.active].id {
                    events.retain(|event| !matches!(event, egui::Event::Paste(_)));
                } else {
                    for event in &mut events {
                        if let egui::Event::Paste(text) = event {
                            if let Some(quoted) = normalize_pasted_file_uris(text) {
                                *text = quoted;
                                self.notify("Pasted clipboard file path", GREEN);
                            }
                        }
                    }
                }
            } else if requested {
                let waited = deadline.saturating_duration_since(now)
                    <= std::time::Duration::from_millis(270);
                if waited && !cfg!(test) && self.pending_media_paste.is_none() {
                    self.pending_paste = None;
                    let (tx, rx) = std::sync::mpsc::channel();
                    let repaint_ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let found = read_clipboard_media_paths().map(|(paths, kind)| {
                            ClipboardMediaResult {
                                tab,
                                pane_id: id,
                                paths,
                                kind,
                            }
                        });
                        let _ = tx.send(found);
                        repaint_ctx.request_repaint();
                    });
                    self.pending_media_paste = Some(PendingMediaPaste { rx });
                    ctx.request_repaint_after(std::time::Duration::from_millis(16));
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(16));
                }
            } else {
                self.pending_paste = None;
            }
        }
        let key_event = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        // egui-winit reports these native shortcuts as clipboard events instead of key events.
        if modifiers.command && !modifiers.alt {
            for event in &mut events {
                if matches!(event, egui::Event::Copy) {
                    *event = key_event(egui::Key::C);
                } else if matches!(event, egui::Event::Cut) {
                    *event = key_event(egui::Key::X);
                } else if !requested && matches!(event, egui::Event::Paste(_)) {
                    let key = key_event(egui::Key::V);
                    if self.keybindings.action(&key) != Some(Action::Paste) {
                        *event = key;
                    }
                }
            }
        }
        let native_paste_chord = events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. }
                    if modifiers.command && !modifiers.alt
            )
        });
        let mapped_native_paste = events.iter().any(|event| {
            matches!(event, egui::Event::Key { key: egui::Key::V, modifiers, .. } if modifiers.command)
                && self.keybindings.action(event) == Some(Action::Paste)
        });
        if !requested && native_paste_chord && !mapped_native_paste {
            events.retain(|event| !matches!(event, egui::Event::Paste(_)));
        }
        let has_paste = events
            .iter()
            .any(|event| matches!(event, egui::Event::Paste(_)));
        let mut actions = Vec::new();
        let extra_paste = |event: &egui::Event| {
            matches!(
                event,
                egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. }
                    if modifiers.ctrl && modifiers.shift && !modifiers.alt && !modifiers.mac_cmd
            )
        };
        events.retain(|event| {
            let Some(action) = self
                .keybindings
                .action(event)
                .or_else(|| extra_paste(event).then_some(Action::Paste))
            else {
                return true;
            };
            if !matches!(event, egui::Event::Key { repeat: true, .. }) {
                actions.push(action);
            }
            false
        });
        let index = self.active;
        // Alt+key is sent as Escape plus the key; the composed letter must not also be typed.
        if modifiers.alt && !modifiers.ctrl && !modifiers.command {
            events.retain(|event| !matches!(event, egui::Event::Text(_)));
        }
        let changes_pane = actions.iter().any(|action| {
            matches!(
                action,
                Action::NewTile
                    | Action::NewTab
                    | Action::SplitRight
                    | Action::SplitDown
                    | Action::Close
                    | Action::NextTab
                    | Action::PrevTab
                    | Action::NextPane
                    | Action::PrevPane
            )
        });
        for action in actions {
            match action {
                Action::Copy => {
                    if let Some(text) = self.panes[self.tab][self.active]
                        .terminal
                        .as_ref()
                        .and_then(terminal::Terminal::selected_text)
                    {
                        ctx.copy_text(text);
                        self.notify("Copied selection", GREEN);
                    }
                }
                Action::Paste => {
                    if !has_paste {
                        self.request_paste(ctx);
                    }
                }
                Action::NewTab => self.new_tab(),
                Action::NewTile | Action::SplitRight => {
                    self.update_panes(PaneAction::Add(self.active, Direction::Right))
                }
                Action::SplitDown => {
                    self.update_panes(PaneAction::Add(self.active, Direction::Down))
                }
                Action::Zoom => {
                    let zoom = &mut self.zoom[self.tab];
                    *zoom = zoom
                        .is_none()
                        .then_some(self.panes[self.tab][self.active].id);
                }
                Action::Rename => {
                    self.rename = Some(self.panes[self.tab][self.active].label_draft(self.tab))
                }
                Action::Close => self.update_panes(PaneAction::Remove(self.active)),
                Action::Find => {
                    let pane = &mut self.panes[self.tab][self.active];
                    pane.search_open = !pane.search_open;
                    if pane.search_open {
                        pane.search_focus = true;
                    } else if let Some(term) = &mut pane.terminal {
                        pane.search_query.clear();
                        term.clear_search();
                    }
                }
                Action::CommandPalette => {
                    self.palette_open = !self.palette_open;
                    self.palette_query.clear();
                    self.palette_selected = 0;
                    self.palette_focus = true;
                }
                Action::NextTab => self.cycle_tab(1),
                Action::PrevTab => self.cycle_tab(-1),
                Action::NextPane => self.cycle_pane(1),
                Action::PrevPane => self.cycle_pane(-1),
            }
        }
        if !changes_pane && self.active == index && !self.modal_open() {
            let pane = &mut self.panes[self.tab][self.active];
            if let Some(terminal) = &mut pane.terminal {
                if !terminal.exited() {
                    pane.terminal_error = terminal.input(&events).err().map(str::to_owned);
                }
            }
        }
    }

    fn render(&mut self, ctx: &egui::Context) {
        // Global Command Palette toggle works even inside Search or Theme Studio when no text modal is active.
        let modal_blocks_palette = self.rename.is_some()
            || self.tab_rename.is_some()
            || self.wallpaper_open
            || self.keybindings_open
            || self.observer_open
            || self.show_image_gen_settings
            || self.image_gen_dialog.open
            || self.image_gallery.open;
        if !modal_blocks_palette {
            let toggle_palette = ctx.input_mut(|input| {
                let mut found = false;
                input.events.retain(|ev| {
                    if !matches!(ev, egui::Event::Key { repeat: true, .. })
                        && self.keybindings.action(ev) == Some(Action::CommandPalette)
                    {
                        found = true;
                        false
                    } else {
                        true
                    }
                });
                found
            });
            if toggle_palette {
                self.palette_open = !self.palette_open;
                self.palette_query.clear();
                self.palette_selected = 0;
                self.palette_focus = true;
            }
        }

        let mut menu_open = self.menu_bar(ctx);
        let mut middle_paste = false;
        let mut pending_toast: Option<(String, Color32)> = None;
        let mut search_has_focus = false;
        let mut observer_chat_focus = false;
        let modal_active = self.modal_open();
        let rail = &PALETTES[self.panes[self.tab][self.active].preset];
        let nav_width = self.sidebar_width.clamp(190.0, 330.0);
        let nav_panel = egui::SidePanel::left("navigation")
            .resizable(!self.compact)
            .default_width(if self.compact { 66.0 } else { nav_width })
            .width_range(if self.compact {
                66.0..=66.0
            } else {
                190.0..=330.0
            })
            .frame(
                Frame::none()
                    .fill(rail.background)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(14.0),
            )
            .show(ctx, |ui| {
                ui.visuals_mut().override_text_color = Some(rail.text);
                let rail_caption = |ui: &mut egui::Ui, label: &str| {
                    ui.label(RichText::new(label).monospace().size(11.0).color(rail.edge));
                };
                let logo_texture = self.logo.clone();
                let icon_texture = self.icon.clone();
                let logo = |ui: &mut egui::Ui, width: f32, compact: bool| {
                    let size = if compact {
                        egui::vec2(width, width)
                    } else {
                        egui::vec2(width, width * 0.48)
                    };
                    let tex = if compact {
                        icon_texture.as_ref().or(logo_texture.as_ref())
                    } else {
                        logo_texture.as_ref()
                    };
                    if let Some(texture) = tex {
                        ui.add(egui::Image::new((texture.id(), size)))
                            .on_hover_text("AURA APIS");
                    } else {
                        ui.allocate_space(size);
                    }
                };
                if self.compact {
                    logo(ui, 38.0, true);
                    if ui.button("»").on_hover_text("Expand sidebar").clicked() {
                        self.compact = false;
                        self.save_workspace();
                    }
                } else {
                    ui.horizontal(|ui| {
                        logo(ui, 132.0, false);
                        ui.vertical(|ui| {
                            if ui.button("«").on_hover_text("Compact sidebar").clicked() {
                                self.compact = true;
                                self.save_workspace();
                            }
                            ui.label(
                                RichText::new("v0.2")
                                    .monospace()
                                    .size(9.5)
                                    .color(MUTED),
                            );
                        });
                    });
                }
                ui.add_space(12.0);
                if !self.compact {
                    rail_caption(ui, "MACHINE / SPACE");
                    ui.label(RichText::new(format!("Local · {}", self.os_name)).strong());
                    ui.label(RichText::new(&self.hostname).monospace().color(rail.text));
                    ui.add_space(24.0);
                    ui.horizontal(|ui| {
                        rail_caption(ui, "TABS");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{}", self.tab_names.len()))
                                    .monospace()
                                    .size(10.0)
                                    .color(MUTED),
                            );
                        });
                    });
                }
                let mut close_tab_idx = None;
                egui::ScrollArea::vertical()
                    .id_salt("tab-list")
                    .max_height((ui.available_height() * 0.44).max(80.0))
                    .show(ui, |ui| {
                        for index in 0..self.tab_names.len() {
                            let name = self.tab_names[index].clone();
                            let has_agent = self.panes[index]
                                .iter()
                                .any(|p| p.agent.is_some());
                            let worst_status = self.panes[index]
                                .iter()
                                .map(Pane::agent_status)
                                .find(|s| *s == Status::Blocked)
                                .or_else(|| {
                                    self.panes[index]
                                        .iter()
                                        .map(Pane::agent_status)
                                        .find(|s| *s == Status::Working)
                                })
                                .or_else(|| {
                                    self.panes[index]
                                        .iter()
                                        .map(Pane::agent_status)
                                        .find(|s| *s == Status::Done)
                                })
                                .unwrap_or(Status::Unknown);
                            let (status, status_color) = if worst_status == Status::Unknown && has_agent {
                                ("Active", GREEN)
                            } else {
                                status_label(worst_status)
                            };
                            let text = if self.compact { &name[..1] } else { &name };
                            let selected = self.tab == index && !self.studio && !self.harness_view;
                            let mut button = egui::Button::new(
                                RichText::new(text)
                                    .color(self.tab_colors[index].map(label_text).unwrap_or(rail.text))
                                    .strong(),
                            )
                            .rounding(6.0)
                            .selected(selected);
                            if let Some(chosen) = self.tab_colors[index] {
                                button = button.fill(chosen).stroke(if selected {
                                    Stroke::new(2.0_f32, label_text(chosen))
                                } else {
                                    Stroke::NONE
                                });
                            } else if selected {
                                button = button
                                    .fill(Color32::from_rgb(15, 26, 42))
                                    .stroke(Stroke::new(1.0_f32, rail.edge));
                            } else {
                                button = button.fill(Color32::TRANSPARENT).stroke(Stroke::NONE);
                            }
                            let response = ui
                                .add_sized([ui.available_width(), 31.0], button)
                                .on_hover_text(format!(
                                    "{name} · {status} ({} panes) · double-click to rename",
                                    self.panes[index].len()
                                ));
                            // Crisp status dot + left accent bar + pane count pill
                            let rect = response.rect;
                            if selected && self.tab_colors[index].is_none() {
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_max(
                                        egui::pos2(rect.min.x, rect.min.y + 5.0),
                                        egui::pos2(rect.min.x + 2.5, rect.max.y - 5.0),
                                    ),
                                    1.0,
                                    rail.edge,
                                );
                            }
                            if !self.compact {
                                let dot_color = match worst_status {
                                    Status::Unknown | Status::Idle if has_agent => GREEN,
                                    Status::Unknown | Status::Idle => MUTED.gamma_multiply(0.65),
                                    _ => status_color,
                                };
                                ui.painter().circle_filled(
                                    egui::pos2(rect.min.x + 12.0, rect.center().y),
                                    3.2,
                                    dot_color,
                                );
                                let count_str = format!("{}", self.panes[index].len());
                                ui.painter().text(
                                    egui::pos2(rect.max.x - 10.0, rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    count_str,
                                    egui::FontId::monospace(10.0),
                                    if self.tab_colors[index].is_some() {
                                        label_text(self.tab_colors[index].unwrap()).gamma_multiply(0.75)
                                    } else {
                                        MUTED
                                    },
                                );
                            }
                            if response.double_clicked() {
                                self.tab_rename = Some((index, name.clone()));
                            } else if response.clicked() {
                                self.switch_tab(index);
                            }
                            menu_open |= response
                                .context_menu(|ui| {
                                    let pane_index =
                                        if self.tab == index { self.active } else { 0 };
                                    for (direction, label) in [
                                        (Direction::Right, "Add pane right"),
                                        (Direction::Down, "Add pane down"),
                                    ] {
                                        if ui.button(label).clicked() {
                                            self.tab = index;
                                            self.studio = false;
                                            self.update_panes(PaneAction::Add(
                                                pane_index, direction,
                                            ));
                                            ui.close_menu();
                                        }
                                    }
                                    let can_remove =
                                        self.tab == index && self.panes[index].len() > 1;
                                    if ui
                                        .add_enabled(
                                            can_remove,
                                            egui::Button::new("Close active pane"),
                                        )
                                        .clicked()
                                    {
                                        self.update_panes(PaneAction::Remove(pane_index));
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("Open tab").clicked() {
                                        self.tab = index;
                                        self.active = 0;
                                        self.studio = false;
                                        ui.close_menu();
                                    }
                                    if ui.button("Rename tab…").clicked() {
                                        self.tab_rename = Some((index, name.clone()));
                                        ui.close_menu();
                                    }
                                    if ui.button("Customize tab tiles").clicked() {
                                        self.tab = index;
                                        self.active = 0;
                                        self.studio = true;
                                        ui.close_menu();
                                    }
                                    if ui.button("Copy tab name").clicked() {
                                        ui.ctx().copy_text(name.clone());
                                        pending_toast = Some(("Copied tab name".to_owned(), CYAN));
                                        ui.close_menu();
                                    }
                                    if self.tab_names.len() > 1 && ui.button("Close tab").clicked() {
                                        close_tab_idx = Some(index);
                                        ui.close_menu();
                                    }
                                })
                                .is_some();
                        }
                    });
                if let Some(index) = close_tab_idx {
                    self.close_tab(index);
                }
                if ui
                    .add_sized(
                        [ui.available_width(), 26.0],
                        egui::Button::new(if self.compact { "+" } else { "+ New tab" })
                            .rounding(6.0),
                    )
                    .on_hover_text("Create a tab with a new shell (Ctrl+Shift+T)")
                    .clicked()
                {
                    self.new_tab();
                }
                    if !self.compact {
                    ui.add_space(10.0);
                    rail_caption(ui, "AGENT ATTENTION");
                    let mut jump = None;
                    let mut flagged = 0_usize;
                    for (tab, panes) in self.panes.iter().enumerate() {
                        for (index, pane) in panes.iter().enumerate() {
                            let state = pane.agent_status();
                            if !matches!(state, Status::Blocked | Status::Done) {
                                continue;
                            }
                            flagged += 1;
                            let (label, color) = status_label(state);
                            let resp = Frame::none()
                                .fill(color.gamma_multiply(0.10))
                                .rounding(6.0)
                                .stroke(Stroke::new(1.0_f32, color))
                                .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if let Some(ag) = pane.agent.as_deref() {
                                            paint_agent_icon(ui, &self.agent_icons, ag, 14.0);
                                        }
                                        ui.label(
                                            RichText::new(format!("{} · {label}", pane.name))
                                                .size(11.0)
                                                .color(rail.text)
                                                .strong(),
                                        );
                                    });
                                })
                                .response
                                .interact(egui::Sense::click());
                            if resp.clicked() {
                                jump = Some((tab, index));
                            }
                        }
                    }
                    if flagged == 0 {
                        ui.label(
                            RichText::new("No blockers")
                                .size(11.0)
                                .color(MUTED.gamma_multiply(0.8)),
                        );
                    }
                    if let Some((tab, index)) = jump {
                        self.switch_tab(tab);
                        self.active = index;
                        self.tab_actives[tab] = index;
                        self.zoom[tab] = None;
                        self.save_workspace();
                    }

                    // Render ACTIVE AGENTS strictly top-down (caption ABOVE cards!)
                    ui.add_space(10.0);
                    rail_caption(ui, "ACTIVE AGENTS");
                    let enabled = self.observer.config.enabled;
                    let has_chat = !self.observer.chat.is_empty() || self.observer.asking;
                    let chat_reserve = if has_chat { 196.0 } else { 68.0 };
                    let list_max = (ui.available_height() - chat_reserve - 88.0).max(60.0);
                    egui::ScrollArea::vertical()
                        .id_salt("agent-list")
                        .max_height(list_max)
                        .show(ui, |ui| {
                            let mut jump = None;
                            let mut empty = true;
                            for (tab, panes) in self.panes.iter().enumerate() {
                                let tab_name = self
                                    .tab_names
                                    .get(tab)
                                    .map(String::as_str)
                                    .unwrap_or("Tab");
                                for (index, pane) in panes.iter().enumerate() {
                                    let status = pane.agent_status();
                                    let Some(agent) = pane
                                        .agent
                                        .as_deref()
                                        .or((status != Status::Unknown).then_some("agent"))
                                    else {
                                        continue;
                                    };
                                    empty = false;
                                    let (agent_title, agent_color) = agent_display(agent);
                                    let (status_str, status_col) = pane_effective_status(pane);
                                    let is_here = self.tab == tab && self.active == index;
                                    let card_resp = Frame::none()
                                        .fill(if is_here {
                                            Color32::from_rgb(16, 28, 44)
                                        } else {
                                            Color32::from_rgb(10, 17, 28)
                                        })
                                        .rounding(7.0)
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            if is_here {
                                                agent_color.gamma_multiply(0.7)
                                            } else {
                                                agent_color.gamma_multiply(0.28)
                                            },
                                        ))
                                        .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                paint_agent_icon(ui, &self.agent_icons, agent, 16.0);
                                                ui.label(
                                                    RichText::new(agent_title)
                                                        .size(11.5)
                                                        .color(agent_color)
                                                        .strong(),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        ui.label(
                                                            RichText::new(status_str)
                                                                .monospace()
                                                                .size(10.0)
                                                                .color(status_col)
                                                                .strong(),
                                                        );
                                                    },
                                                );
                                            });
                                            ui.label(
                                                RichText::new(format!("{tab_name} · {}", pane.name))
                                                    .monospace()
                                                    .size(9.8)
                                                    .color(MUTED),
                                            );
                                            if let Some(note) = self.observer.notes.get(&pane.id) {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&note.text)
                                                            .size(10.5)
                                                            .color(rail.text.gamma_multiply(0.85)),
                                                    )
                                                    .wrap(),
                                                );
                                            } else if enabled {
                                                ui.label(
                                                    RichText::new("Observing…")
                                                        .size(10.5)
                                                        .color(MUTED),
                                                );
                                            }
                                        })
                                        .response
                                        .interact(egui::Sense::click())
                                        .on_hover_text(format!("Jump to {tab_name} · {}", pane.name));
                                    if card_resp.clicked() {
                                        jump = Some((tab, index));
                                    }
                                    ui.add_space(3.0);
                                }
                            }
                            if empty {
                                ui.label(
                                    RichText::new("None running")
                                        .size(11.0)
                                        .color(MUTED.gamma_multiply(0.8)),
                                );
                            }
                            if let Some((tab, index)) = jump {
                                self.switch_tab(tab);
                                self.active = index;
                                self.tab_actives[tab] = index;
                                self.zoom[tab] = None;
                                self.save_workspace();
                            }
                        });

                    // Direct text bubble to talk with Observer right below ACTIVE AGENTS.
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        rail_caption(ui, "ASK OBSERVER");
                        if !self.observer.chat.is_empty() {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Clear").size(9.5).color(MUTED),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text("Clear Observer conversation")
                                    .clicked()
                                {
                                    self.observer.clear_chat();
                                }
                            });
                        }
                    });
                    if has_chat {
                        Frame::none()
                            .fill(Color32::from_rgb(10, 17, 28))
                            .rounding(7.0)
                            .stroke(Stroke::new(1.0_f32, rail.edge.gamma_multiply(0.32)))
                            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical()
                                    .id_salt("observer-direct-chat")
                                    .max_height(118.0)
                                    .stick_to_bottom(true)
                                    .show(ui, |ui| {
                                        for msg in &self.observer.chat {
                                            let err_col = Color32::from_rgb(248, 113, 113);
                                            let (speaker, s_col, t_col) = if msg.from_user {
                                                ("You", CYAN, rail.text)
                                            } else if msg.is_error {
                                                ("Observer", err_col, err_col)
                                            } else {
                                                ("Observer", rail.edge, rail.text.gamma_multiply(0.92))
                                            };
                                            ui.label(
                                                RichText::new(speaker)
                                                    .size(9.5)
                                                    .strong()
                                                    .color(s_col),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&msg.text)
                                                        .size(10.5)
                                                        .color(t_col),
                                                )
                                                .wrap(),
                                            );
                                            ui.add_space(3.0);
                                        }
                                        if self.observer.asking {
                                            ui.label(
                                                RichText::new("Observer is thinking…")
                                                    .size(10.5)
                                                    .italics()
                                                    .color(MUTED),
                                            );
                                        }
                                    });
                            });
                        ui.add_space(4.0);
                    }
                    let obs_input_id = egui::Id::new("observer-direct-input");
                    let obs_was_focused: bool = ui
                        .memory(|m| m.data.get_temp(obs_input_id))
                        .unwrap_or(false);
                    let border_col = if obs_was_focused {
                        rail.edge.gamma_multiply(0.85)
                    } else {
                        BORDER
                    };
                    let mut submit_question = false;
                    let mut focus_after_submit = false;
                    Frame::none()
                        .fill(Color32::from_rgb(8, 13, 22))
                        .rounding(8.0)
                        .stroke(Stroke::new(1.0_f32, border_col))
                        .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let send_w = 24.0;
                                let edit_w = (ui.available_width() - send_w - 6.0).max(60.0);
                                let resp = ui.add_sized(
                                    [edit_w, 20.0],
                                    egui::TextEdit::singleline(&mut self.observer_draft)
                                        .id(obs_input_id)
                                        .hint_text("Ask Observer directly…")
                                        .frame(false)
                                        .font(egui::FontId::proportional(11.0)),
                                );
                                let enter = resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                if enter {
                                    submit_question = true;
                                    focus_after_submit = true;
                                }
                                observer_chat_focus = resp.has_focus() || focus_after_submit;
                                ui.memory_mut(|m| {
                                    m.data.insert_temp(obs_input_id, observer_chat_focus);
                                });
                                let can_ask =
                                    !self.observer_draft.trim().is_empty() && !self.observer.asking;
                                let send_btn = ui.add_enabled(
                                    can_ask,
                                    egui::Button::new(
                                        RichText::new("→")
                                            .size(12.0)
                                            .strong()
                                            .color(if can_ask { BACKGROUND } else { MUTED }),
                                    )
                                    .fill(if can_ask {
                                        rail.edge
                                    } else {
                                        Color32::from_rgb(22, 30, 44)
                                    })
                                    .rounding(6.0)
                                    .min_size(egui::vec2(send_w, 20.0)),
                                );
                                if send_btn.clicked() {
                                    submit_question = true;
                                    focus_after_submit = true;
                                }
                            });
                        });
                    if submit_question && !self.observer.asking {
                        let q = std::mem::take(&mut self.observer_draft);
                        if !q.trim().is_empty() {
                            self.observer.ask(
                                &q,
                                &self.panes,
                                &self.tab_names,
                                self.tab,
                                self.active,
                            );
                        }
                    }
                    if focus_after_submit {
                        ui.memory_mut(|m| m.request_focus(obs_input_id));
                    }
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.label(
                        RichText::new(if self.compact {
                            "Live"
                        } else {
                            "LOCAL TERMINALS · Ctrl+Shift+P"
                        })
                        .monospace()
                        .size(10.0)
                        .color(MUTED),
                    );
                    if ui
                        .add_sized(
                            [ui.available_width(), 26.0],
                            egui::Button::new(if self.compact { "H" } else { "Aura Harness" })
                                .selected(self.harness_view)
                                .rounding(6.0),
                        )
                        .on_hover_text("Run Aura Harness inside AURA APIS")
                        .clicked()
                    {
                        self.harness_view = !self.harness_view;
                        if self.harness_view {
                            self.studio = false;
                        }
                    }
                    if ui
                        .add_sized(
                            [ui.available_width(), 26.0],
                            egui::Button::new(if self.compact { "T" } else { "Theme Studio" })
                                .selected(self.studio)
                                .rounding(6.0),
                        )
                        .on_hover_text("Theme Studio")
                        .clicked()
                    {
                        self.studio = !self.studio;
                        if self.studio {
                            self.harness_view = false;
                        }
                        self.save_workspace();
                    }
                    let enabled = self.observer.config.enabled;
                    let text = match (self.compact, enabled) {
                        (true, _) => "Obs".to_owned(),
                        (false, true) => format!("Observer: ON · {}", self.observer.config.provider),
                        (false, false) => "Observer: OFF".to_owned(),
                    };
                    if ui
                        .add_sized(
                            [ui.available_width(), 26.0],
                            egui::Button::new(
                                RichText::new(text)
                                    .size(11.5)
                                    .color(if enabled { GREEN } else { MUTED }),
                            )
                            .rounding(6.0),
                        )
                        .on_hover_text("Observer agent settings")
                        .clicked()
                    {
                        self.observer_open = true;
                    }
                });
            });
        if !self.compact {
            let w = nav_panel.response.rect.width();
            if w >= 190.0 && w <= 330.0 {
                self.sidebar_width = w;
            }
        }

        if let Some(id) = self.zoom[self.tab] {
            if let Some(index) = self.panes[self.tab].iter().position(|pane| pane.id == id) {
                self.active = index;
            }
        }
        egui::CentralPanel::default()
            .frame(Frame::none().fill(BACKGROUND).inner_margin(18.0))
            .show(ctx, |ui| {
                if let Some(wallpaper) = &self.wallpaper.image {
                    wallpaper.paint(ui.painter(), ui.max_rect().expand(18.0));
                }
                let tab = self.tab_names[self.tab].as_str();
                let active_pane = &self.panes[self.tab][self.active];
                if self.harness_view {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Aura Harness").size(18.0).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("← Back to terminals").clicked() {
                                self.harness_view = false;
                            }
                        });
                    });
                    ui.separator();
                    let harness = self
                        .embedded_harness
                        .get_or_insert_with(|| harness_app::App::new_embedded(ctx));
                    harness.update_inside(ui);
                } else {
                let (status, color) = pane_effective_status(active_pane);
                let active_dims = active_pane.terminal.as_ref().map(|t| t.size());
                let is_zoomed = self.zoom[self.tab].is_some();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(if self.studio { "Theme Studio" } else { tab })
                            .size(22.0)
                            .strong(),
                    );
                    if !self.studio {
                        ui.add_space(6.0);
                        ui.label(RichText::new("·").color(MUTED));
                        ui.label(RichText::new(status).monospace().size(11.0).color(color).strong());
                        if let Some(sz) = active_dims {
                            ui.label(
                                RichText::new(format!("{}×{}", sz.cols, sz.rows))
                                    .monospace()
                                    .size(10.5)
                                    .color(MUTED),
                            );
                        }
                        if is_zoomed {
                            ui.label(
                                RichText::new("ZOOMED")
                                    .monospace()
                                    .size(10.0)
                                    .color(CYAN)
                                    .strong(),
                            );
                        }
                    }
                });
                let mut studio_changed = false;
                if self.studio {
                    let pane = &mut self.panes[self.tab][self.active];
                    ui.horizontal(|ui| {
                        ui.label("Theme");
                        ui.menu_button(PALETTES[pane.preset].name, |ui| {
                            if let Some(preset) = palette_choice(ui) {
                                apply_palette(pane, preset, false);
                                studio_changed = true;
                            }
                        });
                        ui.menu_button("Theme + label combo", |ui| {
                            if let Some(preset) = palette_choice(ui) {
                                apply_palette(pane, preset, true);
                                self.tab_colors[self.tab] = pane.label_color;
                                studio_changed = true;
                            }
                        });
                    });
                    let original = TileStyle::preset(pane.preset);
                    let mut style = pane.style.clone().unwrap_or_else(|| original.clone());
                    let prev_style = style.clone();
                    egui::Grid::new("tile-style")
                        .spacing([18.0, 8.0])
                        .show(ui, |ui| {
                            for (label, color) in [
                                ("Background color", &mut style.background),
                                ("Text color", &mut style.text),
                                ("Edge color", &mut style.edge),
                            ] {
                                ui.label(label);
                                ui.color_edit_button_srgba(color);
                                ui.end_row();
                            }
                            ui.label("Font family");
                            egui::ComboBox::from_id_salt("tile-font")
                                .selected_text(if style.font == egui::FontFamily::Monospace {
                                    "JetBrains Mono"
                                } else {
                                    "Proportional"
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut style.font,
                                        egui::FontFamily::Monospace,
                                        "JetBrains Mono",
                                    );
                                    ui.selectable_value(
                                        &mut style.font,
                                        egui::FontFamily::Proportional,
                                        "Proportional",
                                    );
                                });
                            ui.end_row();
                            ui.label("Font size");
                            ui.add(
                                egui::DragValue::new(&mut style.size)
                                    .range(9.0..=28.0)
                                    .speed(0.25)
                                    .suffix(" pt"),
                            );
                            ui.end_row();
                        });
                    if ui.button("Reset tile style").clicked() {
                        style = original.clone();
                    }
                    if style != prev_style {
                        studio_changed = true;
                    }
                    pane.style = (style != original).then_some(style);
                    ui.label("Pane background image");
                    pane.background_image.controls(ui, 0.3);
                }
                if studio_changed {
                    self.save_workspace();
                }
                ui.add_space(10.0);
                let mut action = None;
                let mut paste = false;
                let mut save_after = false;
                let count = self.panes[self.tab].len();
                let area = ui.available_rect_before_wrap();
                let mut tiles = Vec::new();
                if let Some(id) = self.zoom[self.tab] {
                    tiles.push((id, area));
                } else {
                    self.layouts[self.tab].rectangles(area, &mut tiles, Some(ui));
                }
                let (pointer_pos, has_hovered_files) = ui.input(|input| {
                    (
                        input.pointer.latest_pos(),
                        !input.raw.hovered_files.is_empty(),
                    )
                });
                let pointer_tile_id = pointer_pos.and_then(|pos| {
                    tiles
                        .iter()
                        .find(|(_, rect)| rect.contains(pos))
                        .map(|(id, _)| *id)
                });
                let fallback_drop_id = self
                    .panes[self.tab]
                    .get(self.active)
                    .map(|pane| pane.id);
                let target_drop_id = pointer_tile_id.or(fallback_drop_id);
                for (id, rect) in tiles {
                    let Some(index) = self.panes[self.tab].iter().position(|pane| pane.id == id)
                    else {
                        continue;
                    };
                    let is_active = self.active == index;
                    let zoomed_here = self.zoom[self.tab] == Some(id);
                    let pane = &mut self.panes[self.tab][index];
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |tile_ui| {
                        tile_ui.set_clip_rect(rect.intersect(tile_ui.clip_rect()));
                        let style = pane
                            .style
                            .clone()
                            .unwrap_or_else(|| TileStyle::preset(pane.preset));
                        let bell = pane
                            .terminal
                            .as_ref()
                            .map_or(0.0, terminal::Terminal::bell_flash);
                        if bell > 0.0 {
                            ctx.request_repaint_after(std::time::Duration::from_millis(16));
                        }
                        let edge_width = if is_active { 2.0_f32 } else { 1.0_f32 };
                        let base_edge = if is_active {
                            style.edge
                        } else {
                            style.edge.gamma_multiply(0.45)
                        };
                        let stroke_color = if bell > 0.0 {
                            Color32::from_rgb(
                                ((f32::from(base_edge.r()) * (1.0 - bell))
                                    + (f32::from(AMBER.r()) * bell))
                                    .round() as u8,
                                ((f32::from(base_edge.g()) * (1.0 - bell))
                                    + (f32::from(AMBER.g()) * bell))
                                    .round() as u8,
                                ((f32::from(base_edge.b()) * (1.0 - bell))
                                    + (f32::from(AMBER.b()) * bell))
                                    .round() as u8,
                            )
                        } else {
                            base_edge
                        };
                        let tile = Frame::none()
                            .fill(self.wallpaper.image.as_ref().map_or(
                                style.background,
                                |wallpaper| {
                                    style
                                        .background
                                        .gamma_multiply(1.0 - 0.4 * wallpaper.opacity)
                                },
                            ))
                            .rounding(8.0)
                            .stroke(Stroke::new(edge_width, stroke_color))
                            .inner_margin(10.0)
                            .show(tile_ui, |ui| {
                                if let Some(image) = &pane.background_image.image {
                                    image.paint(ui.painter(), rect.shrink(edge_width));
                                }
                                ui.set_min_size(egui::vec2(
                                    ui.available_width(),
                                    ui.available_height().max(0.0),
                                ));
                                let pane_status = pane.agent_status();
                                let (_, status_col) = status_label(pane_status);
                                let osc_title = pane
                                    .terminal
                                    .as_ref()
                                    .and_then(terminal::Terminal::window_title);
                                let header = ui
                                    .horizontal(|ui| {
                                        let dot_col = match pane_status {
                                            Status::Unknown | Status::Idle => {
                                                if is_active {
                                                    style.edge
                                                } else {
                                                    MUTED.gamma_multiply(0.6)
                                                }
                                            }
                                            _ => status_col,
                                        };
                                        let (dot_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(8.0, 16.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().circle_filled(
                                            dot_rect.center(),
                                            3.2,
                                            dot_col,
                                        );
                                        let response = if let Some(color) = pane.label_color {
                                            ui.add(
                                                egui::Button::new(
                                                    RichText::new(&pane.name)
                                                        .color(label_text(color))
                                                        .strong(),
                                                )
                                                .fill(color)
                                                .small(),
                                            )
                                        } else {
                                            ui.selectable_label(
                                                is_active,
                                                RichText::new(&pane.name)
                                                    .color(if is_active { style.edge } else { MUTED })
                                                    .strong(),
                                            )
                                        };
                                        if response.double_clicked() {
                                            self.rename = Some(pane.label_draft(self.tab));
                                        } else if response.clicked() {
                                            self.active = index;
                                        }
                                        if let Some(agent) = pane.agent.as_deref() {
                                            let (agent_title, agent_col) = agent_display(agent);
                                            paint_agent_icon(ui, &self.agent_icons, agent, 15.0);
                                            ui.label(
                                                RichText::new(agent_title)
                                                    .monospace()
                                                    .size(10.5)
                                                    .color(agent_col)
                                                    .strong(),
                                            );
                                        }
                                        caption(ui, PALETTES[pane.preset].name);
                                        if let Some(title) = osc_title {
                                            let max_chars = ((ui.available_width() - 132.0).max(0.0) / 6.8).floor() as usize;
                                            if max_chars >= 6 {
                                                let count_chars = title.chars().count();
                                                let short: String = if count_chars > max_chars {
                                                    let mut s: String = title
                                                        .chars()
                                                        .take(max_chars.saturating_sub(1))
                                                        .collect();
                                                    s.push('…');
                                                    s
                                                } else {
                                                    title
                                                };
                                                ui.label(
                                                    RichText::new(format!("· {short}"))
                                                        .monospace()
                                                        .size(10.5)
                                                        .color(MUTED),
                                                );
                                            }
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if count > 1
                                                    && ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new("×")
                                                                    .size(11.0)
                                                                    .color(MUTED),
                                                            )
                                                            .frame(false)
                                                            .small(),
                                                        )
                                                        .on_hover_text("Close pane")
                                                        .clicked()
                                                {
                                                    action = Some(PaneAction::Remove(index));
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("⛶")
                                                            .size(11.0)
                                                            .color(if zoomed_here {
                                                                CYAN
                                                            } else {
                                                                MUTED
                                                            }),
                                                        )
                                                        .frame(false)
                                                        .small(),
                                                    )
                                                    .on_hover_text(if zoomed_here {
                                                        "Unzoom pane (Ctrl+Shift+Z)"
                                                    } else {
                                                        "Zoom pane (Ctrl+Shift+Z)"
                                                    })
                                                    .clicked()
                                                {
                                                    self.zoom[self.tab] =
                                                        (!zoomed_here).then_some(id);
                                                    self.active = index;
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("+Row")
                                                                .monospace()
                                                                .size(10.5)
                                                                .color(MUTED),
                                                        )
                                                        .frame(false)
                                                        .small(),
                                                    )
                                                    .on_hover_text("Split down (Ctrl+Shift+Down)")
                                                    .clicked()
                                                {
                                                    action =
                                                        Some(PaneAction::Add(index, Direction::Down));
                                                }
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("+Col")
                                                                .monospace()
                                                                .size(10.5)
                                                                .color(MUTED),
                                                        )
                                                        .frame(false)
                                                        .small(),
                                                    )
                                                    .on_hover_text("Split right (Ctrl+Shift+Right)")
                                                    .clicked()
                                                {
                                                    action = Some(PaneAction::Add(
                                                        index,
                                                        Direction::Right,
                                                    ));
                                                }
                                                if self.live
                                                    && ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new("Find")
                                                                    .monospace()
                                                                    .size(10.5)
                                                                    .color(if pane.search_open {
                                                                        CYAN
                                                                    } else {
                                                                        MUTED
                                                                    }),
                                                            )
                                                            .frame(false)
                                                            .small(),
                                                        )
                                                        .on_hover_text("Find in scrollback (Ctrl+Shift+F)")
                                                        .clicked()
                                                {
                                                    pane.search_open = !pane.search_open;
                                                    if pane.search_open {
                                                        pane.search_focus = true;
                                                    } else if let Some(term) = &mut pane.terminal {
                                                        pane.search_query.clear();
                                                        term.clear_search();
                                                    }
                                                }
                                            },
                                        );
                                        response
                                    })
                                    .inner;
                                ui.separator();
                                if self.live && pane.search_open {
                                    Frame::none()
                                        .fill(Color32::from_rgb(9, 15, 25))
                                        .rounding(5.0)
                                        .stroke(Stroke::new(1.0_f32, BORDER))
                                        .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                let input = ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut pane.search_query,
                                                    )
                                                    .hint_text("Find in scrollback…")
                                                    .desired_width(170.0),
                                                );
                                                if pane.search_focus {
                                                    input.request_focus();
                                                    pane.search_focus = false;
                                                }
                                                if input.has_focus() {
                                                    search_has_focus = true;
                                                }
                                                if input.changed() {
                                                    if let Some(term) = &mut pane.terminal {
                                                        term.update_search(&pane.search_query);
                                                    }
                                                }
                                                if input.has_focus()
                                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                                {
                                                    let rev = ui.input(|i| i.modifiers.shift);
                                                    if let Some(term) = &mut pane.terminal {
                                                        term.step_search(if rev { -1 } else { 1 });
                                                    }
                                                    input.request_focus();
                                                }
                                                if input.has_focus()
                                                    && ui.input(|i| i.key_pressed(egui::Key::Escape))
                                                {
                                                    pane.search_open = false;
                                                    pane.search_query.clear();
                                                    if let Some(term) = &mut pane.terminal {
                                                        term.clear_search();
                                                    }
                                                }
                                                let (cur, total) = pane
                                                    .terminal
                                                    .as_ref()
                                                    .map_or((0, 0), terminal::Terminal::search_status);
                                                let label = if pane.search_query.is_empty() {
                                                    "".to_owned()
                                                } else if total == 0 {
                                                    "0 matches".to_owned()
                                                } else {
                                                    format!("{cur} / {total}")
                                                };
                                                if !label.is_empty() {
                                                    ui.label(
                                                        RichText::new(label)
                                                            .monospace()
                                                            .size(10.5)
                                                            .color(if total > 0 { CYAN } else { AMBER }),
                                                    );
                                                }
                                                if ui
                                                    .small_button(
                                                        RichText::new("Prev").size(10.5),
                                                    )
                                                    .on_hover_text("Previous match (Shift+Enter)")
                                                    .clicked()
                                                {
                                                    if let Some(term) = &mut pane.terminal {
                                                        term.step_search(-1);
                                                    }
                                                }
                                                if ui
                                                    .small_button(
                                                        RichText::new("Next").size(10.5),
                                                    )
                                                    .on_hover_text("Next match (Enter)")
                                                    .clicked()
                                                {
                                                    if let Some(term) = &mut pane.terminal {
                                                        term.step_search(1);
                                                    }
                                                }
                                                if ui
                                                    .small_button(RichText::new("×").size(12.0))
                                                    .on_hover_text("Close find")
                                                    .clicked()
                                                {
                                                    pane.search_open = false;
                                                    pane.search_query.clear();
                                                    if let Some(term) = &mut pane.terminal {
                                                        term.clear_search();
                                                    }
                                                }
                                            });
                                        });
                                    ui.add_space(4.0);
                                }
                                if self.live {
                                    let area = ui
                                        .available_rect_before_wrap()
                                        .intersect(rect.shrink(10.0));
                                    if pane.is_harness {
                                        let harness = pane
                                            .harness
                                            .get_or_insert_with(|| harness_app::App::new_embedded(ctx));
                                        ui.allocate_new_ui(
                                            egui::UiBuilder::new().max_rect(area),
                                            |ui| {
                                                ui.set_clip_rect(area);
                                                harness.update_inside(ui);
                                            },
                                        );
                                    } else {
                                    let font = egui::FontId::new(style.size, style.font.clone());
                                    let cell = ui.fonts(|fonts| {
                                        egui::vec2(
                                            fonts.glyph_width(&font, 'M').max(1.0),
                                            fonts.row_height(&font).max(1.0),
                                        )
                                    });
                                    let size = portable_pty::PtySize {
                                        rows: ((area.height() / cell.y).floor() as u16)
                                            .clamp(2, 240),
                                        cols: ((area.width() / cell.x).floor() as u16)
                                            .clamp(8, 320),
                                        pixel_width: 0,
                                        pixel_height: 0,
                                    };
                                    if pane.terminal.is_none() && pane.terminal_error.is_none() {
                                        let cwd_str = pane.saved_cwd.clone();
                                        let cwd = cwd_str.as_deref().map(std::path::Path::new);
                                        let transcript = pane.saved_transcript.take();
                                        let resume_agent = pane.saved_agent.clone();
                                        match terminal::Terminal::start_in_with_session(
                                            ctx,
                                            size,
                                            cwd,
                                            transcript.as_deref(),
                                            resume_agent.as_ref(),
                                        ) {
                                            Ok(terminal) => {
                                                pane.terminal = Some(terminal);
                                                if resume_agent.is_some() {
                                                    pane.resumed_agent_grace_until = Some(
                                                        std::time::Instant::now()
                                                            + std::time::Duration::from_secs(4),
                                                    );
                                                }
                                            }
                                            Err(error) => pane.terminal_error = Some(error),
                                        }
                                    }
                                    if let Some(terminal) = &mut pane.terminal {
                                        terminal.resize(size);
                                        terminal.tick_smooth_scroll(ctx);
                                        if let Some(clip) = terminal.take_clipboard_request() {
                                            ctx.copy_text(clip);
                                            pending_toast =
                                                Some(("Copied via OSC 52".to_owned(), CYAN));
                                        }
                                        let is_drop_target = target_drop_id == Some(id);
                                        if !menu_open && !modal_active {
                                            let (pointer, delta, dropped) = ui.input(|input| {
                                                let dropped_paths = if is_drop_target
                                                    && !input.raw.dropped_files.is_empty()
                                                {
                                                    resolve_dropped_file_paths(
                                                        &input.raw.dropped_files,
                                                        &clipboard_cache_dir(),
                                                    )
                                                } else {
                                                    Vec::new()
                                                };
                                                (
                                                    input.pointer.latest_pos(),
                                                    input.raw_scroll_delta.y,
                                                    dropped_paths,
                                                )
                                            });
                                            let dragging = terminal.is_dragging();
                                            if delta != 0.0
                                                && (ui.rect_contains_pointer(area) || dragging)
                                            {
                                                if let Some(pos) = pointer {
                                                    let clamped = area.clamp(pos);
                                                    terminal.wheel(delta, area, clamped, cell);
                                                }
                                            }
                                            if !dropped.is_empty() && is_drop_target {
                                                self.active = index;
                                                let count = dropped.len();
                                                let joined = dropped.join(" ");
                                                pane.terminal_error = terminal
                                                    .input(&[egui::Event::Paste(joined)])
                                                    .err()
                                                    .map(str::to_owned);
                                                pending_toast = Some((
                                                    if count > 1 {
                                                        format!("Inserted {count} dropped paths")
                                                    } else {
                                                        "Inserted dropped path".to_owned()
                                                    },
                                                    CYAN,
                                                ));
                                            }
                                        }

                                        if !menu_open && !self.studio && !modal_active {
                                            let (focus, paste_req, copied) =
                                                terminal.select(ui, area, cell);
                                            if focus {
                                                self.active = index;
                                            }
                                            middle_paste |= paste_req;
                                            if copied {
                                                pending_toast =
                                                    Some(("Copied selection".to_owned(), GREEN));
                                            }
                                        }
                                        terminal.paint(
                                            &ui.painter().with_clip_rect(area),
                                            area,
                                            cell,
                                            &style,
                                            is_active && !self.studio && !modal_active,
                                        );
                                        if !menu_open
                                            && !modal_active
                                            && has_hovered_files
                                            && is_drop_target
                                        {
                                            ui.painter().rect(
                                                area.shrink(2.0),
                                                6.0,
                                                CYAN.gamma_multiply(0.08),
                                                Stroke::new(2.0_f32, CYAN.gamma_multiply(0.85)),
                                            );
                                            let badge = egui::Rect::from_center_size(
                                                area.center(),
                                                egui::vec2(
                                                    (area.width() - 24.0).clamp(140.0, 290.0),
                                                    32.0,
                                                ),
                                            );
                                            ui.painter().rect(
                                                badge,
                                                6.0,
                                                Color32::from_rgb(8, 16, 26),
                                                Stroke::new(1.0_f32, CYAN.gamma_multiply(0.75)),
                                            );
                                            ui.painter().text(
                                                badge.center(),
                                                egui::Align2::CENTER_CENTER,
                                                "Drop image or file to insert path",
                                                egui::FontId::monospace(12.0),
                                                CYAN,
                                            );
                                        }

                                        // Floating "Jump to bottom" pill when scrolled up in history
                                        let (cur_sb, _) = terminal.scrollback();
                                        if cur_sb > 0 && area.width() > 160.0 && area.height() > 50.0 {
                                            let pill_text = format!("↓ Live  (-{cur_sb})");
                                            let pill_size = egui::vec2(108.0, 22.0);
                                            let pill_rect = egui::Rect::from_min_size(
                                                egui::pos2(
                                                    area.max.x - pill_size.x - 14.0,
                                                    area.max.y - pill_size.y - 8.0,
                                                ),
                                                pill_size,
                                            );
                                            let pill_resp = ui
                                                .interact(
                                                    pill_rect,
                                                    ui.id().with(("jump-live", id)),
                                                    egui::Sense::click(),
                                                )
                                                .on_hover_text("Jump to live prompt");
                                            let fill = if pill_resp.hovered() {
                                                Color32::from_rgb(20, 42, 62)
                                            } else {
                                                Color32::from_rgb(10, 22, 34).gamma_multiply(0.92)
                                            };
                                            ui.painter().rect(
                                                pill_rect,
                                                11.0,
                                                fill,
                                                Stroke::new(1.0_f32, style.edge),
                                            );
                                            ui.painter().text(
                                                pill_rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                pill_text,
                                                egui::FontId::monospace(10.5),
                                                CYAN,
                                            );
                                            if pill_resp.clicked() {
                                                terminal.jump_to_bottom();
                                            }
                                        } else if let Some(url) = terminal.hovered_url() {
                                            let short: String = url.chars().take(54).collect();
                                            let chip_rect = egui::Rect::from_min_size(
                                                egui::pos2(area.min.x + 4.0, area.max.y - 20.0),
                                                egui::vec2((short.len() as f32 * 6.5 + 84.0).min(area.width() - 16.0), 18.0),
                                            );
                                            ui.painter().rect(
                                                chip_rect,
                                                4.0,
                                                Color32::from_rgb(8, 16, 26),
                                                Stroke::new(1.0_f32, CYAN.gamma_multiply(0.5)),
                                            );
                                            ui.painter().text(
                                                chip_rect.left_center() + egui::vec2(6.0, 0.0),
                                                egui::Align2::LEFT_CENTER,
                                                format!("Ctrl+Click: {short}"),
                                                egui::FontId::monospace(10.0),
                                                CYAN,
                                            );
                                        }

                                        if terminal.exited() {
                                            ui.label(
                                                RichText::new(
                                                    "Shell exited · right-click to restart",
                                                )
                                                .color(MUTED),
                                            );
                                        }
                                    }
                                    if let Some(error) = &pane.terminal_error {
                                        ui.label(RichText::new(error).color(AMBER));
                                    }
                                    }
                                }
                                header
                            });
                        let response = tile
                            .response
                            .interact(egui::Sense::click())
                            .union(tile.inner);
                        if response.clicked() {
                            self.active = index;
                        }
                        menu_open |= response
                            .context_menu(|ui| {
                                for (direction, label) in [
                                    (Direction::Right, "Add pane right"),
                                    (Direction::Down, "Add pane down"),
                                ] {
                                    if ui.button(label).clicked() {
                                        action = Some(PaneAction::Add(index, direction));
                                        ui.close_menu();
                                    }
                                }
                                let zoomed = self.zoom[self.tab] == Some(id);
                                if ui
                                    .button(if zoomed { "Unzoom pane" } else { "Zoom pane" })
                                    .clicked()
                                {
                                    self.zoom[self.tab] = (!zoomed).then_some(id);
                                    self.active = index;
                                    ui.close_menu();
                                }
                                if ui.button("Rename pane").clicked()
                                    || ui.button("Pane label color").clicked()
                                {
                                    self.rename = Some(pane.label_draft(self.tab));
                                    ui.close_menu();
                                }
                                if self.live && ui.button("Find in pane…").clicked() {
                                    pane.search_open = true;
                                    pane.search_focus = true;
                                    self.active = index;
                                    ui.close_menu();
                                }
                                if ui
                                    .add_enabled(count > 1, egui::Button::new("Close pane"))
                                    .clicked()
                                {
                                    action = Some(PaneAction::Remove(index));
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button("Split right with Aura Harness").clicked() {
                                    action = Some(PaneAction::AddHarness(index, Direction::Right));
                                    ui.close_menu();
                                }
                                if ui.button(if pane.is_harness { "Switch tile to Terminal" } else { "Switch tile to Aura Harness" }).clicked() {
                                    pane.is_harness = !pane.is_harness;
                                    if pane.is_harness {
                                        pane.name = "Aura Harness".to_owned();
                                    }
                                    ui.close_menu();
                                }
                                if ui.button("Customize tile").clicked() {
                                    self.active = index;
                                    self.studio = true;
                                    ui.close_menu();
                                }
                                ui.menu_button("Theme", |ui| {
                                    if let Some(preset) = palette_choice(ui) {
                                        apply_palette(pane, preset, false);
                                        save_after = true;
                                    }
                                });
                                ui.menu_button("Theme + label combo", |ui| {
                                    if let Some(preset) = palette_choice(ui) {
                                        apply_palette(pane, preset, true);
                                        self.tab_colors[self.tab] = pane.label_color;
                                        save_after = true;
                                    }
                                });
                                ui.separator();
                                if self.image_generator.is_some() {
                                    if ui.button("Generate background…").clicked() {
                                        let (w, h) = if let Some(term) = &pane.terminal {
                                            let size = term.size();
                                            (size.cols as u32 * 10, size.rows as u32 * 20)
                                        } else {
                                            (1024, 1024)
                                        };
                                        self.image_gen_dialog.open_for(
                                            GenerationTarget::PaneBackground(pane.id),
                                            Some((w, h)),
                                        );
                                        self.image_gen_dialog.generation_target =
                                            Some(GenerationTarget::PaneBackground(pane.id));
                                        ui.close_menu();
                                    }
                                }
                                if (pane
                                    .terminal
                                    .as_ref()
                                    .is_some_and(terminal::Terminal::exited)
                                    || (pane.terminal.is_none() && pane.terminal_error.is_some()))
                                    && ui.button("Restart shell").clicked()
                                {
                                    pane.terminal = None;
                                    pane.terminal_error = None;
                                    self.active = index;
                                    ui.close_menu();
                                }
                                if ui.button("Paste").clicked() {
                                    paste = true;
                                    self.active = index;
                                    ui.close_menu();
                                }
                                if ui.button("Copy terminal output").clicked() {
                                    ui.ctx().copy_text(pane.contents());
                                    pending_toast = Some(("Copied pane output".to_owned(), GREEN));
                                    ui.close_menu();
                                }
                                if ui
                                    .add_enabled(
                                        pane.style.is_some(),
                                        egui::Button::new("Reset tile style"),
                                    )
                                    .clicked()
                                {
                                    pane.style = None;
                                    save_after = true;
                                    ui.close_menu();
                                }
                            })
                            .is_some();
                    });
                }
                if let Some(action) = action {
                    self.update_panes(action);
                }
                if save_after {
                    self.save_workspace();
                }
                if paste {
                    self.request_paste(ctx);
                }
                }
            });
        if let Some((msg, color)) = pending_toast {
            self.notify(msg, color);
        }
        self.observer.poll(&mut self.panes);
        if self.persist_workspace && self.live {
            let (inner, outer, maximized, close_requested) = ctx.input(|input| {
                let vp = input.viewport();
                (
                    vp.inner_rect,
                    vp.outer_rect,
                    vp.maximized,
                    vp.close_requested(),
                )
            });
            self.window_maximized = maximized.unwrap_or(false);
            if !self.window_maximized {
                let size_rect = inner.unwrap_or_else(|| ctx.screen_rect());
                if size_rect.width() >= 200.0 && size_rect.height() >= 200.0 {
                    self.window_size = Some([size_rect.width(), size_rect.height()]);
                }
                if let Some(rect) = outer.filter(|r| r.min.x.is_finite() && r.min.y.is_finite()) {
                    self.window_pos = Some([rect.min.x, rect.min.y]);
                }
            }
            if close_requested
                || self
                    .last_save_check
                    .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(1500))
            {
                self.last_save_check = Some(std::time::Instant::now());
                self.save_session(true);
            }
        }
        if self.live {
            ctx.request_repaint_after(std::time::Duration::from_millis(if self.observer.asking {
                80
            } else {
                850
            }));
        }
        if self.live
            && !self.studio
            && !self.harness_view
            && !self.panes[self.tab][self.active].is_harness
            && !self.modal_open()
            && !search_has_focus
            && !observer_chat_focus
            && !menu_open
            && !ctx.memory(|memory| memory.any_popup_open())
        {
            if middle_paste {
                self.request_paste(ctx);
            }
            self.terminal_keyboard(ctx);
        }
        if self.keybindings_open {
            let mut reload = false;
            egui::Window::new("Terminal keybindings")
                .open(&mut self.keybindings_open)
                .collapsible(false)
                .show(ctx, |ui| {
                    egui::Grid::new("binding-list")
                        .spacing([22.0, 8.0])
                        .show(ui, |ui| {
                            for (action, binding) in self.keybindings.entries() {
                                ui.label(action.label());
                                ui.monospace(if binding.trim().is_empty() {
                                    "Disabled"
                                } else {
                                    binding
                                });
                                ui.end_row();
                            }
                        });
                    ui.separator();
                    if let Some(path) = Keybindings::path() {
                        let path = path.display().to_string();
                        ui.label("Edit this TOML file, then reload it here.");
                        ui.monospace(&path);
                        if ui.button("Copy file path").clicked() {
                            ctx.copy_text(path);
                        }
                    }
                    if let Some(error) = &self.keybindings_error {
                        ui.colored_label(AMBER, error);
                    }
                    reload = ui.button("Reload keybindings").clicked();
                });
            if reload {
                self.reload_keybindings();
            }
        }
        if self.wallpaper_open {
            egui::Window::new("Workspace wallpaper")
                .open(&mut self.wallpaper_open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| self.wallpaper.controls(ui, 0.8));
        }
        if self.observer_open {
            let mut changed = false;
            let mut save = false;
            egui::Window::new("Observer agent")
                .open(&mut self.observer_open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    let config = &mut self.observer.config;
                    ui.label("Watches each agent pane and reports what it is doing.");
                    changed |= ui
                        .checkbox(&mut config.enabled, "Observer enabled")
                        .changed();
                    ui.separator();
                    ui.label("Provider");
                    let mut chosen = false;
                    egui::ComboBox::from_id_salt("observer-provider")
                        .selected_text(&config.provider)
                        .show_ui(ui, |ui| {
                            for preset in &PRESETS {
                                if ui
                                    .selectable_value(
                                        &mut config.provider,
                                        preset.name.to_owned(),
                                        preset.name,
                                    )
                                    .clicked()
                                {
                                    config.endpoint = preset.endpoint.to_owned();
                                    config.model = preset.model.to_owned();
                                    chosen = true;
                                }
                            }
                            chosen |= ui
                                .selectable_value(
                                    &mut config.provider,
                                    "Custom".to_owned(),
                                    "Custom (OpenAI-compatible)",
                                )
                                .clicked();
                        });
                    changed |= chosen;
                    let edit = |ui: &mut egui::Ui, label: &str, value: &mut String| {
                        ui.label(label);
                        ui.add_sized(
                            [ui.available_width(), 22.0],
                            egui::TextEdit::singleline(value),
                        )
                        .changed()
                    };
                    changed |= edit(ui, "API key", &mut config.api_key);
                    if let Some((url, hint)) = key_hint(&config.provider) {
                        if config.api_key.trim().is_empty() {
                            ui.colored_label(AMBER, hint);
                            ui.horizontal(|ui| {
                                if ui.link("Open the keys page").clicked() {
                                    ctx.open_url(egui::OpenUrl::new_tab(url));
                                }
                                if ui.small_button("Copy link").clicked() {
                                    ctx.copy_text(url.to_owned());
                                }
                            });
                        }
                    }
                    if edit(ui, "API endpoint", &mut config.endpoint) {
                        config.provider = "Custom".to_owned();
                        changed = true;
                    }
                    if edit(ui, "Model", &mut config.model) {
                        config.provider = "Custom".to_owned();
                        changed = true;
                    }
                    if let Some(error) = &self.observer.error {
                        ui.colored_label(AMBER, error);
                    }
                    ui.label(format!(
                        "Saved to {}",
                        ObserverSettings::path()
                            .map_or_else(|| "?".to_owned(), |path| path.display().to_string())
                    ));
                    save = ui.button("Save").clicked();
                });
            if changed || save {
                self.observer.save();
            }
        }
        // Image generation settings
        if self.show_image_gen_settings {
            let mut changed = false;
            let mut config = self.image_gen_config.clone();
            egui::Window::new("Image Generation Settings")
                .open(&mut self.show_image_gen_settings)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("Configure local image generation (ComfyUI, Automatic1111, etc.)");
                    ui.separator();
                    changed |= ui.checkbox(&mut config.enabled, "Enabled").changed();

                    if config.enabled {
                        ui.separator();
                        ui.label("Provider");
                        let mut chosen = false;
                        egui::ComboBox::from_id_salt("img-gen-provider")
                            .selected_text(&config.provider)
                            .show_ui(ui, |ui| {
                                for preset in &crate::image_gen::IMAGE_GEN_PRESETS {
                                    if ui
                                        .selectable_value(
                                            &mut config.provider,
                                            preset.name.to_owned(),
                                            preset.name,
                                        )
                                        .clicked()
                                    {
                                        config.endpoint = preset.endpoint.to_owned();
                                        config.model = preset.default_model.to_owned();
                                        chosen = true;
                                    }
                                }
                                chosen |= ui
                                    .selectable_value(
                                        &mut config.provider,
                                        "Custom".to_owned(),
                                        "Custom (OpenAI-compatible)",
                                    )
                                    .clicked();
                            });
                        changed |= chosen;

                        let edit = |ui: &mut egui::Ui, label: &str, value: &mut String| {
                            ui.label(label);
                            ui.add_sized(
                                [ui.available_width(), 22.0],
                                egui::TextEdit::singleline(value),
                            )
                            .changed()
                        };
                        changed |= edit(ui, "API endpoint", &mut config.endpoint);
                        changed |= edit(ui, "Model", &mut config.model);
                        changed |= edit(ui, "API key (optional)", &mut config.api_key);

                        ui.separator();
                        ui.heading("Default Generation Parameters");
                        ui.columns(2, |cols| {
                            cols[0].add(egui::DragValue::new(&mut config.default_params.width).range(64..=2048).speed(8).prefix("Width: "));
                            cols[1].add(egui::DragValue::new(&mut config.default_params.height).range(64..=2048).speed(8).prefix("Height: "));
                        });
                        ui.columns(2, |cols| {
                            cols[0].add(egui::DragValue::new(&mut config.default_params.steps).range(1..=150).speed(1).prefix("Steps: "));
                            cols[1].add(egui::DragValue::new(&mut config.default_params.cfg_scale).range(1.0..=30.0).speed(0.1).prefix("CFG Scale: "));
                        });
                        ui.columns(2, |cols| {
                            cols[0].add(egui::DragValue::new(&mut config.default_params.batch_size).range(1..=8).speed(1).prefix("Batch: "));
                            cols[1].add(egui::DragValue::new(&mut config.default_params.seed).speed(1).prefix("Seed: "));
                        });
                        ui.add(egui::TextEdit::multiline(&mut config.default_params.negative_prompt).desired_rows(2).hint_text("Negative prompt..."));

                        ui.separator();
                        ui.label("Output directory:");
                        if let Some(dir) = &config.output_dir {
                            ui.monospace(dir.display().to_string());
                        } else {
                            ui.colored_label(egui::Color32::GRAY, "(default: $XDG_DATA_HOME/aura-apis/generated)");
                        }
                        if ui.button("Open output folder").clicked() {
                            let _ = std::process::Command::new("xdg-open")
                                .arg(&self.image_gen_output_dir)
                                .spawn();
                        }

                        if ui.button("Save").clicked() {
                            if let Err(_e) = config.save() {
                                self.image_gen_config = config.clone(); // Keep changes
                                // Show error
                            } else {
                                self.image_gen_config = config.clone();
                                // Re-create generator if enabled
                                if config.enabled {
                                    self.image_generator = Some(ImageGenerator::new(config.clone()));
                                } else {
                                    self.image_generator = None;
                                }
                                // Window will close via .open(&mut self.show_image_gen_settings)
                            }
                        }
                    }
                });
        }
        // Image generation dialog
        if let Some(gen) = &mut self.image_generator {
            self.image_gen_dialog.poll_results(gen, ctx);
            if self.image_gen_dialog.open {
                if let Some(_target) = self.image_gen_dialog.target.clone() {
                    self.image_gen_dialog.show(ctx, gen);
                }
            }
            // Check if generation completed and apply result
            if let Some(target) = self.image_gen_dialog.generation_target.take() {
                if let Some(first) = self.image_gen_dialog.last_generated.first() {
                    // Clone the image data to avoid borrow issues
                    let image_data = first.data.clone();
                    let image_metadata = first.metadata.clone();
                    let image_seed = first.seed;
                    let cloned_image = crate::image_gen::GeneratedImage {
                        data: image_data,
                        metadata: image_metadata,
                        seed: image_seed,
                    };
                    if let Ok(path) = crate::image_gen::save_generated_image(&cloned_image, &self.image_gen_output_dir, "aura") {
                        self.apply_generated_image(ctx, &target, &path, &cloned_image);
                    }
                }
            }
        }
        // Image gallery
        if self.image_gallery.open {
            if self.image_generator.is_some() {
                if let Some((target, image)) = self.image_gallery.show(ctx, &self.image_gen_output_dir, self.panes[self.tab][self.active].id) {
                    if let Ok(path) = crate::image_gen::save_generated_image(&image, &self.image_gen_output_dir, "aura") {
                        self.apply_generated_image(ctx, &target, &path, &image);
                    }
                }
            }
        }
        if let Some((tab_idx, mut draft_name)) = self.tab_rename.take() {
            let mut open = true;
            let mut save = false;
            let mut cancel = false;
            egui::Window::new("Rename tab")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    let input = ui.add(
                        egui::TextEdit::singleline(&mut draft_name).hint_text("Tab name"),
                    );
                    if ui.memory(|memory| memory.focused().is_none()) {
                        input.request_focus();
                    }
                    ui.horizontal(|ui| {
                        save = !draft_name.trim().is_empty()
                            && (ui.button("Save").clicked()
                                || (input.lost_focus()
                                    && ui.input(|input| input.key_pressed(egui::Key::Enter))));
                        cancel = ui.button("Cancel").clicked()
                            || ui.input(|input| input.key_pressed(egui::Key::Escape));
                    });
                });
            if save {
                if let Some(slot) = self.tab_names.get_mut(tab_idx) {
                    *slot = draft_name.trim().to_owned();
                    self.save_workspace();
                }
            } else if open && !cancel {
                self.tab_rename = Some((tab_idx, draft_name));
            }
        }
        if let Some(mut draft) = self.rename.take() {
            let mut open = true;
            let mut save = false;
            let mut cancel = false;
            egui::Window::new("Rename pane")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    let input =
                        ui.add(egui::TextEdit::singleline(&mut draft.name).hint_text("Pane name"));
                    if ui.memory(|memory| memory.focused().is_none()) {
                        input.request_focus();
                    }
                    ui.horizontal(|ui| {
                        ui.label("Label color");
                        let color = draft.color.unwrap_or(draft.default_color).to_array();
                        let mut rgb = [color[0], color[1], color[2]];
                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                            draft.color = Some(Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
                        }
                        if ui
                            .add_enabled(draft.color.is_some(), egui::Button::new("Reset"))
                            .clicked()
                        {
                            draft.color = None;
                        }
                    });
                    ui.menu_button("Label color presets", |ui| {
                        if let Some(preset) = palette_choice(ui) {
                            draft.color = Some(PALETTES[preset].edge);
                        }
                    });
                    if let Some(color) = draft.color {
                        ui.label(
                            RichText::new(&draft.name)
                                .background_color(color)
                                .color(label_text(color))
                                .strong(),
                        );
                    }
                    save = !draft.name.trim().is_empty()
                        && (ui.button("Save").clicked()
                            || (input.lost_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter))));
                    cancel = ui.button("Cancel").clicked()
                        || ui.input(|input| input.key_pressed(egui::Key::Escape));
                });
            if save {
                if let Some(pane) = self.panes[draft.tab]
                    .iter_mut()
                    .find(|pane| pane.id == draft.id)
                {
                    pane.name = draft.name.trim().to_owned();
                    pane.label_color = draft.color;
                    self.tab_colors[draft.tab] = draft.color;
                    self.save_workspace();
                }
            } else if open && !cancel {
                self.rename = Some(draft);
            }
        }
        self.render_command_palette(ctx);
        self.render_toast(ctx);
    }

    fn render_toast(&mut self, ctx: &egui::Context) {
        let Some(toast) = &self.toast else {
            return;
        };
        if std::time::Instant::now() >= toast.until {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(90));
        egui::Area::new(egui::Id::new("aura-toast"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-20.0, -20.0))
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                Frame::none()
                    .fill(Color32::from_rgb(10, 18, 30))
                    .rounding(8.0)
                    .stroke(Stroke::new(1.0_f32, toast.color))
                    .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&toast.message)
                                .monospace()
                                .size(11.5)
                                .color(toast.color),
                        );
                    });
            });
    }

    fn render_command_palette(&mut self, ctx: &egui::Context) {
        if !self.palette_open {
            return;
        }
        #[derive(Clone, Copy)]
        enum PaletteAction {
            NewTab,
            SplitRight,
            SplitDown,
            Zoom,
            RenamePane,
            FindInPane,
            ClearScreen,
            RestartShell,
            NextTab,
            PrevTab,
            NextPane,
            PrevPane,
            ClosePane,
            ToggleStudio,
            ToggleCompact,
            OpenObserver,
            OpenKeybindings,
            ReloadKeybindings,
            OpenImageGen,
            OpenGallery,
            OpenWallpaper,
            CopyAll,
            SaveWorkspace,
            ApplyTheme(usize),
        }

        let mut items: Vec<(&'static str, &'static str, PaletteAction)> = vec![
            ("New workspace tab", "Ctrl+Shift+T", PaletteAction::NewTab),
            ("Split pane right", "Ctrl+Shift+Right", PaletteAction::SplitRight),
            ("Split pane down", "Ctrl+Shift+Down", PaletteAction::SplitDown),
            ("Zoom / unzoom active pane", "Ctrl+Shift+Z", PaletteAction::Zoom),
            ("Find in scrollback", "Ctrl+Shift+F", PaletteAction::FindInPane),
            ("Rename active pane", "Ctrl+Shift+R", PaletteAction::RenamePane),
            ("Clear terminal screen", "Ctrl+L", PaletteAction::ClearScreen),
            ("Next tab", "Ctrl+PageDown", PaletteAction::NextTab),
            ("Previous tab", "Ctrl+PageUp", PaletteAction::PrevTab),
            ("Next pane", "Ctrl+Alt+Right", PaletteAction::NextPane),
            ("Previous pane", "Ctrl+Alt+Left", PaletteAction::PrevPane),
            ("Toggle Theme Studio", "", PaletteAction::ToggleStudio),
            ("Toggle compact sidebar", "", PaletteAction::ToggleCompact),
            ("Copy pane output", "", PaletteAction::CopyAll),
            ("Observer agent settings…", "", PaletteAction::OpenObserver),
            ("Terminal keybindings…", "", PaletteAction::OpenKeybindings),
            ("Reload keybindings", "", PaletteAction::ReloadKeybindings),
            ("Workspace wallpaper…", "", PaletteAction::OpenWallpaper),
            ("Image generation settings…", "", PaletteAction::OpenImageGen),
            ("Save workspace layout now", "", PaletteAction::SaveWorkspace),
        ];
        if self.image_generator.is_some() {
            items.push(("Open generated image gallery…", "", PaletteAction::OpenGallery));
        }
        if self.panes[self.tab].len() > 1 {
            items.push(("Close active pane", "Ctrl+Shift+W", PaletteAction::ClosePane));
        }
        if self.panes[self.tab][self.active]
            .terminal
            .as_ref()
            .is_some_and(terminal::Terminal::exited)
        {
            items.push(("Restart exited shell", "", PaletteAction::RestartShell));
        }
        let mut theme_labels: Vec<(String, usize)> = Vec::with_capacity(PALETTES.len());
        for (i, p) in PALETTES.iter().enumerate() {
            theme_labels.push((format!("Theme: {}", p.name), i));
        }

        let query = self.palette_query.trim().to_lowercase();
        enum Entry {
            Static(&'static str, &'static str, PaletteAction),
            Theme(String, usize),
        }
        let mut filtered = Vec::new();
        for (label, hint, act) in items {
            if query.is_empty() || label.to_lowercase().contains(&query) {
                filtered.push(Entry::Static(label, hint, act));
            }
        }
        for (label, i) in theme_labels {
            if query.is_empty() || label.to_lowercase().contains(&query) {
                filtered.push(Entry::Theme(label, i));
            }
        }

        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let run_enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let move_down = ctx.input(|i| i.key_pressed(egui::Key::ArrowDown));
        let move_up = ctx.input(|i| i.key_pressed(egui::Key::ArrowUp));
        if !filtered.is_empty() {
            if move_down {
                self.palette_selected = (self.palette_selected + 1) % filtered.len();
            } else if move_up {
                self.palette_selected = if self.palette_selected == 0 {
                    filtered.len() - 1
                } else {
                    self.palette_selected - 1
                };
            }
            self.palette_selected = self.palette_selected.min(filtered.len() - 1);
        } else {
            self.palette_selected = 0;
        }

        let mut chosen_action: Option<PaletteAction> = None;
        egui::Window::new("Command Palette")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(egui::vec2(480.0, 360.0))
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 72.0))
            .show(ctx, |ui| {
                let input = ui.add(
                    egui::TextEdit::singleline(&mut self.palette_query)
                        .desired_width(ui.available_width())
                        .hint_text("Type a command or theme name… (Esc to close)"),
                );
                if self.palette_focus {
                    input.request_focus();
                    self.palette_focus = false;
                }
                if input.changed() {
                    self.palette_selected = 0;
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("command-palette-list")
                    .max_height(300.0)
                    .show(ui, |ui| {
                        if filtered.is_empty() {
                            ui.label(RichText::new("No matching commands").color(MUTED));
                            return;
                        }
                        for (idx, entry) in filtered.iter().enumerate() {
                            let selected = idx == self.palette_selected;
                            let (title, hint, act) = match entry {
                                Entry::Static(s, h, a) => (*s, *h, *a),
                                Entry::Theme(s, i) => (s.as_str(), "", PaletteAction::ApplyTheme(*i)),
                            };
                            let fill = if selected {
                                Color32::from_rgb(16, 36, 56)
                            } else {
                                Color32::TRANSPARENT
                            };
                            let stroke = if selected {
                                Stroke::new(1.0_f32, CYAN)
                            } else {
                                Stroke::NONE
                            };
                            let resp = Frame::none()
                                .fill(fill)
                                .rounding(5.0)
                                .stroke(stroke)
                                .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(title).color(if selected {
                                                Color32::WHITE
                                            } else {
                                                Color32::from_rgb(208, 222, 236)
                                            }),
                                        );
                                        if !hint.is_empty() {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(hint)
                                                            .monospace()
                                                            .size(10.5)
                                                            .color(MUTED),
                                                    );
                                                },
                                            );
                                        }
                                    });
                                })
                                .response
                                .interact(egui::Sense::click());
                            if resp.hovered() {
                                self.palette_selected = idx;
                            }
                            if resp.clicked() {
                                chosen_action = Some(act);
                                close = true;
                            }
                        }
                    });
            });

        if run_enter && chosen_action.is_none() {
            if let Some(entry) = filtered.get(self.palette_selected) {
                chosen_action = Some(match entry {
                    Entry::Static(_, _, a) => *a,
                    Entry::Theme(_, i) => PaletteAction::ApplyTheme(*i),
                });
                close = true;
            }
        }
        if close {
            self.palette_open = false;
        }
        if let Some(act) = chosen_action {
            match act {
                PaletteAction::NewTab => self.new_tab(),
                PaletteAction::SplitRight => {
                    self.update_panes(PaneAction::Add(self.active, Direction::Right));
                    self.studio = false;
                }
                PaletteAction::SplitDown => {
                    self.update_panes(PaneAction::Add(self.active, Direction::Down));
                    self.studio = false;
                }
                PaletteAction::Zoom => {
                    let zoom = &mut self.zoom[self.tab];
                    *zoom = zoom
                        .is_none()
                        .then_some(self.panes[self.tab][self.active].id);
                }
                PaletteAction::RenamePane => {
                    self.rename = Some(self.panes[self.tab][self.active].label_draft(self.tab));
                }
                PaletteAction::FindInPane => {
                    let pane = &mut self.panes[self.tab][self.active];
                    pane.search_open = true;
                    pane.search_focus = true;
                }
                PaletteAction::ClearScreen => {
                    if let Some(term) = &mut self.panes[self.tab][self.active].terminal {
                        term.clear_screen();
                    }
                }
                PaletteAction::RestartShell => {
                    let pane = &mut self.panes[self.tab][self.active];
                    pane.terminal = None;
                    pane.terminal_error = None;
                }
                PaletteAction::NextTab => self.cycle_tab(1),
                PaletteAction::PrevTab => self.cycle_tab(-1),
                PaletteAction::NextPane => self.cycle_pane(1),
                PaletteAction::PrevPane => self.cycle_pane(-1),
                PaletteAction::ClosePane => self.update_panes(PaneAction::Remove(self.active)),
                PaletteAction::ToggleStudio => self.studio = !self.studio,
                PaletteAction::ToggleCompact => {
                    self.compact = !self.compact;
                    self.save_workspace();
                }
                PaletteAction::OpenObserver => self.observer_open = true,
                PaletteAction::OpenKeybindings => self.keybindings_open = true,
                PaletteAction::ReloadKeybindings => {
                    self.reload_keybindings();
                    self.notify("Keybindings reloaded", CYAN);
                }
                PaletteAction::OpenImageGen => self.show_image_gen_settings = true,
                PaletteAction::OpenGallery => {
                    self.image_gallery.open = true;
                    self.image_gallery.load_from_dir(&self.image_gen_output_dir, ctx);
                }
                PaletteAction::OpenWallpaper => self.wallpaper_open = true,
                PaletteAction::CopyAll => {
                    ctx.copy_text(self.panes[self.tab][self.active].contents());
                    self.notify("Copied pane output", GREEN);
                }
                PaletteAction::SaveWorkspace => {
                    self.save_session(true);
                    self.notify("Session saved (layout, folders & history)", GREEN);
                }
                PaletteAction::ApplyTheme(preset) => {
                    apply_palette(&mut self.panes[self.tab][self.active], preset, false);
                    self.save_workspace();
                    self.notify(format!("Applied {}", PALETTES[preset].name), PALETTES[preset].edge);
                }
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    let icon_rgba = image::load_from_memory_with_format(
        include_bytes!("../assets/aura-apis-icon.png"),
        image::ImageFormat::Png,
    )
    .ok()
    .map(|img| img.resize(256, 256, image::imageops::FilterType::Lanczos3).into_rgba8());
    let initial_ws = SavedWorkspace::load_raw();
    let initial_size = initial_ws
        .as_ref()
        .and_then(|w| w.window_size)
        .filter(|[w, h]| *w >= 650.0 && *h >= 460.0)
        .unwrap_or([1120.0, 680.0]);
    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id("aura-apis")
        .with_inner_size(initial_size)
        .with_min_inner_size([650.0, 460.0]);
    if let Some([x, y]) = initial_ws.as_ref().and_then(|w| w.window_pos) {
        if x.is_finite() && y.is_finite() {
            viewport = viewport.with_position([x, y]);
        }
    }
    if initial_ws.as_ref().is_some_and(|w| w.maximized) {
        viewport = viewport.with_maximized(true);
    }
    if let Some(ref icon) = icon_rgba {
        viewport = viewport.with_icon(std::sync::Arc::new(egui::IconData {
            rgba: icon.as_raw().to_vec(),
            width: icon.width(),
            height: icon.height(),
        }));
    }
    eframe::run_native(
        "AURA APIS",
        eframe::NativeOptions {
            renderer: eframe::Renderer::Wgpu,
            viewport,
            ..Default::default()
        },
        Box::new(|cc| {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "JetBrains Mono".to_owned(),
                egui::FontData::from_static(include_bytes!("../assets/JetBrainsMono-Regular.ttf")),
            );
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "JetBrains Mono".to_owned());
            cc.egui_ctx.set_fonts(fonts);
            configure_visuals(&cc.egui_ctx);
            let logo = image::load_from_memory_with_format(
                include_bytes!("../assets/aura-apis-logo.png"),
                image::ImageFormat::Png,
            )?
            .into_rgba8();
            let logo = cc.egui_ctx.load_texture(
                "aura-apis-logo",
                egui::ColorImage::from_rgba_unmultiplied(
                    [logo.width() as usize, logo.height() as usize],
                    logo.as_raw(),
                ),
                egui::TextureOptions::LINEAR,
            );
            let icon_tex = icon_rgba.as_ref().map(|rgba| {
                cc.egui_ctx.load_texture(
                    "aura-apis-icon",
                    egui::ColorImage::from_rgba_unmultiplied(
                        [rgba.width() as usize, rgba.height() as usize],
                        rgba.as_raw(),
                    ),
                    egui::TextureOptions::LINEAR,
                )
            });
            let load_png_tex = |name: &str, bytes: &[u8]| -> Option<egui::TextureHandle> {
                let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
                    .ok()?
                    .into_rgba8();
                Some(cc.egui_ctx.load_texture(
                    name,
                    egui::ColorImage::from_rgba_unmultiplied(
                        [img.width() as usize, img.height() as usize],
                        img.as_raw(),
                    ),
                    egui::TextureOptions::LINEAR,
                ))
            };
            let agent_icons = AgentIcons {
                antigravity: load_png_tex(
                    "agent-antigravity",
                    include_bytes!("../assets/agent-antigravity.png"),
                ),
                claude: load_png_tex(
                    "agent-claude",
                    include_bytes!("../assets/agent-claude.png"),
                ),
                aura: load_png_tex("agent-aura", include_bytes!("../assets/agent-aura.png")),
            };
            let mut app = Preview {
                logo: Some(logo),
                icon: icon_tex,
                agent_icons,
                live: true,
                observer: Observer::load(),
                persist_workspace: true,
                ..Preview::default()
            };
            app.load_workspace();
            app.restore_images(&cc.egui_ctx);
            app.reload_keybindings();
            app.keybindings_open = app.keybindings_error.is_some();
            app.observer_open = app.observer.error.is_some();
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn live_app() -> Preview {
        Preview {
            live: true,
            ..Preview::default()
        }
    }

    #[cfg(unix)]
    fn live_render(
        ctx: &egui::Context,
        app: &mut Preview,
        events: Vec<egui::Event>,
        dropped_files: Vec<egui::DroppedFile>,
    ) {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1114.0, 674.0),
                )),
                events,
                dropped_files,
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        app.observer.poll(&mut app.panes);
    }

    #[cfg(unix)]
    fn wait_until(mut ready: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !ready() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for the shell"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    #[test]
    fn dropping_a_file_inserts_its_path_and_waits_for_enter() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("aura apis drop {}.sh", std::process::id()));
        std::fs::write(&path, "#!/bin/sh\necho AURA_DROPPED_RAN\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ctx = egui::Context::default();
        let mut app = live_app();
        live_render(&ctx, &mut app, vec![], vec![]);
        live_render(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(egui::pos2(390.0, 310.0))],
            vec![egui::DroppedFile {
                path: Some(path.clone()),
                ..Default::default()
            }],
        );
        std::thread::sleep(std::time::Duration::from_millis(300));
        live_render(&ctx, &mut app, vec![], vec![]);
        let pane = &app.panes[0][0];
        assert!(pane.contents().contains(&path.display().to_string()));
        assert!(!pane.contents().contains("AURA_DROPPED_RAN"));
        let enter = || {
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        live_render(&ctx, &mut app, enter(), vec![]);
        wait_until(|| app.panes[0][0].contents().contains("AURA_DROPPED_RAN"));
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn alt_plus_key_reaches_the_shell_as_escape_and_key() {
        let ctx = egui::Context::default();
        let mut app = live_app();
        live_render(&ctx, &mut app, vec![], vec![]);
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        live_render(
            &ctx,
            &mut app,
            vec![
                egui::Event::Text("stty -echo; cat -v".to_owned()),
                key(egui::Key::Enter, egui::Modifiers::NONE),
            ],
            vec![],
        );
        wait_until(|| app.panes[0][0].contents().contains("cat -v"));
        let alt = egui::Modifiers {
            alt: true,
            ..egui::Modifiers::NONE
        };
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1114.0, 674.0),
                )),
                events: vec![key(egui::Key::B, alt), egui::Event::Text("å".to_owned())],
                modifiers: alt,
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        live_render(
            &ctx,
            &mut app,
            vec![
                key(egui::Key::ArrowLeft, egui::Modifiers::CTRL),
                egui::Event::Text("é".to_owned()),
            ],
            vec![],
        );
        wait_until(|| app.panes[0][0].contents().contains("é"));
        let contents = app.panes[0][0].contents();
        let echoed = contents.rsplit("cat -v").next().unwrap();
        assert!(echoed.contains("^[b"), "{echoed:?}");
        assert!(echoed.contains("^[[1;5D"), "{echoed:?}");
        assert!(!echoed.contains("å"), "{echoed:?}");
        assert!(echoed.contains("é"), "{echoed:?}");
    }

    #[cfg(unix)]
    #[test]
    fn ctrl_shift_v_asks_for_the_clipboard() {
        let ctx = egui::Context::default();
        let mut app = live_app();
        live_render(&ctx, &mut app, vec![], vec![]);
        let modifiers = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1114.0, 674.0),
                )),
                events: vec![egui::Event::Key {
                    key: egui::Key::V,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                modifiers,
                ..Default::default()
            },
            |ctx| app.render(ctx),
        );
        assert!(output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::RequestPaste)));
    }

    #[cfg(unix)]
    #[test]
    fn an_agent_running_in_a_pane_is_listed() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("aura-apis-fake-agent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let agent = dir.join("claude");
        std::fs::write(&agent, "#!/bin/sh\necho AURA_FAKE_AGENT\nread _\n").unwrap();
        std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ctx = egui::Context::default();
        let mut app = live_app();
        live_render(&ctx, &mut app, vec![], vec![]);
        live_render(
            &ctx,
            &mut app,
            vec![egui::Event::Text(agent.display().to_string())],
            vec![],
        );
        let enter = || {
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        live_render(&ctx, &mut app, enter(), vec![]);
        wait_until(|| {
            live_render(&ctx, &mut app, vec![], vec![]);
            app.panes[0][0].agent.is_some()
        });
        assert_eq!(app.panes[0][0].agent.as_deref(), Some("claude"));
        assert!(app.panes[0][1].agent.is_none());
        assert!(app.panes[0][0].contents().contains("AURA_FAKE_AGENT"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn right_click_opens_menu(x: f32, y: f32, label: &str) {
        let ctx = egui::Context::default();
        let mut preview = Preview::default();
        let pos = egui::pos2(x, y);
        let mut render = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1114.0, 674.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| preview.render(ctx),
            )
        };
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(vec![egui::Event::PointerMoved(pos)]);
        render(vec![click(true)]);
        render(vec![click(false)]);
        let output = render(vec![]);
        fn contains(shape: &egui::Shape, label: &str) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.job.text == label,
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains(shape, label)),
                _ => false,
            }
        }
        assert!(output
            .shapes
            .iter()
            .any(|shape| contains(&shape.shape, label)));
    }

    #[cfg(unix)]
    #[test]
    fn typing_in_a_tile_runs_a_command_in_that_shell() {
        let ctx = egui::Context::default();
        let mut preview = Preview {
            live: true,
            ..Preview::default()
        };
        let render = |preview: &mut Preview, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1114.0, 674.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| preview.render(ctx),
            );
        };
        render(&mut preview, vec![]);
        render(
            &mut preview,
            vec![
                egui::Event::Text("printf 'AURA_%s_%s\\n' FROM TILE".to_owned()),
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if preview.panes[0][0].contents().contains("AURA_FROM_TILE") {
                assert!(!preview.panes[0][1].contents().contains("AURA_FROM_TILE"));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("terminal output was {:?}", preview.panes[0][0].contents());
    }

    #[cfg(unix)]
    #[test]
    fn clipboard_paste_runs_in_the_targeted_pane() {
        let ctx = egui::Context::default();
        let mut app = Preview {
            live: true,
            ..Preview::default()
        };
        let render = |app: &mut Preview, events, modifiers| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1114.0, 674.0),
                    )),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            )
        };
        let _ = render(&mut app, vec![], egui::Modifiers::NONE);
        let position = egui::pos2(800.0, 175.0);
        let _ = render(
            &mut app,
            vec![egui::Event::PointerMoved(position)],
            egui::Modifiers::NONE,
        );
        let output = render(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Middle,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            egui::Modifiers::NONE,
        );
        assert_eq!(app.active, 1);
        assert!(output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| { matches!(command, egui::ViewportCommand::RequestPaste) }));
        let _ = render(
            &mut app,
            vec![egui::Event::Paste(
                "printf 'AURA_%s_%s\\n' PASTE TARGET".to_owned(),
            )],
            egui::Modifiers::NONE,
        );
        let _ = render(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            egui::Modifiers::NONE,
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if app.panes[0][1].contents().contains("AURA_PASTE_TARGET") {
                assert!(!app.panes[0][0].contents().contains("AURA_PASTE_TARGET"));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("terminal output was {:?}", app.panes[0][1].contents());
    }

    #[cfg(unix)]
    #[test]
    fn mouse_wheel_reveals_shell_scrollback() {
        let ctx = egui::Context::default();
        let mut app = Preview {
            live: true,
            ..Preview::default()
        };
        let render = |app: &mut Preview, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1114.0, 674.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.render(ctx),
            );
        };
        render(&mut app, vec![]);
        render(
            &mut app,
            vec![
                egui::Event::Text("seq 1 200".to_owned()),
                egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !app.panes[0][0].contents().lines().any(|line| line == "200") {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let bottom = app.panes[0][0].contents();
        let wheel = |y| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, y),
            modifiers: egui::Modifiers::NONE,
        };
        render(
            &mut app,
            vec![
                egui::Event::PointerMoved(egui::pos2(390.0, 310.0)),
                wheel(1000.0),
            ],
        );
        let scrolled = app.panes[0][0].contents();
        assert!(!scrolled.lines().any(|line| line == "200"));
        assert_ne!(scrolled, bottom);
        render(&mut app, vec![wheel(-1000.0)]);
        let after_down = app.panes[0][0].contents();
        assert!(after_down.lines().any(|line| line == "200"));
        assert!(after_down.trim_end().starts_with(bottom.trim_end()));
        assert_eq!(
            app.panes[0][0]
                .terminal
                .as_ref()
                .unwrap()
                .scrollback()
                .0,
            0
        );
    }

    #[test]
    fn creation_shortcuts_open_tabs_and_split_tiles() {
        let ctx = egui::Context::default();
        let mut app = Preview::default();
        for key in [egui::Key::T, egui::Key::N] {
            let modifiers = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
            let _ = ctx.run(
                egui::RawInput {
                    modifiers,
                    events: vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ctx| app.terminal_keyboard(ctx),
            );
        }
        assert_eq!(app.tab_names.len(), TABS.len() + 1);
        assert_eq!(app.tab, TABS.len());
        assert_eq!(app.panes[app.tab].len(), 2);
        assert_eq!(app.active, 1);
        assert!(matches!(
            app.layouts[app.tab],
            Layout::Split {
                direction: Direction::Right,
                ..
            }
        ));
    }

    #[test]
    fn dragging_the_divider_resizes_the_panes() {
        let ctx = egui::Context::default();
        let mut preview = Preview::default();
        let start = egui::pos2(676.0, 310.0);
        let finish = egui::pos2(780.0, 310.0);
        let mut render = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1114.0, 674.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| preview.render(ctx),
            );
        };
        render(vec![]);
        render(vec![egui::Event::PointerMoved(start)]);
        render(vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        render(vec![egui::Event::PointerMoved(finish)]);
        assert!(matches!(preview.layouts[0], Layout::Split { ratio, .. } if ratio > 0.55));
    }

    #[test]
    fn adding_and_removing_panes_preserves_other_pane_styles() {
        let mut preview = Preview::default();
        let style = TileStyle::preset(1);
        preview.panes[0][1].style = Some(style.clone());
        preview.update_panes(PaneAction::Add(0, Direction::Down));
        assert_eq!(preview.active, 1);
        assert_eq!(preview.panes[0].len(), 3);
        let mut tiles = Vec::new();
        preview.layouts[0].rectangles(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0)),
            &mut tiles,
            None,
        );
        assert_eq!([tiles[0].0, tiles[1].0, tiles[2].0], [0, 2, 1]);
        assert!(tiles[0].1.bottom() < tiles[1].1.top());
        assert!(tiles[1].1.right() < tiles[2].1.left());
        preview.update_panes(PaneAction::Remove(0));
        assert_eq!(preview.active, 0);
        assert!(preview.panes[0][1].style.as_ref() == Some(&style));
        preview.update_panes(PaneAction::Remove(0));
        preview.update_panes(PaneAction::Remove(0));
        assert_eq!(preview.panes[0].len(), 1);
        assert_eq!(preview.panes[1].len(), 2);
    }

    #[test]
    fn combo_applies_palette_and_label_to_one_pane() {
        let mut preview = Preview::default();
        let pane = &mut preview.panes[0][0];
        let mut style = TileStyle::preset(pane.preset);
        style.size = 17.0;
        pane.style = Some(style);
        apply_palette(pane, 6, true);
        let style = pane.style.as_ref().unwrap();
        assert_eq!(style.background, PALETTES[6].background);
        assert_eq!(style.text, PALETTES[6].text);
        assert_eq!(style.size, 17.0);
        assert_eq!(pane.label_color, Some(PALETTES[6].edge));
        assert_eq!(preview.panes[0][1].preset, 1);
        assert_eq!(preview.panes[0][1].label_color, None);
    }

    #[test]
    fn local_background_image_decodes_and_paints() {
        let path = std::env::temp_dir().join(format!("aura-apis-test-{}.png", std::process::id()));
        image::RgbImage::from_pixel(3, 2, image::Rgb([20, 40, 60]))
            .save(&path)
            .unwrap();
        let ctx = egui::Context::default();
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            let background = PaneImage::load(ctx, path.to_str().unwrap()).unwrap();
            assert_eq!(background.texture.size(), [3, 2]);
            egui::CentralPanel::default().show(ctx, |ui| {
                background.paint(
                    ui.painter(),
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0)),
                );
            });
        });
        std::fs::remove_file(path).unwrap();
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default())));
    }

    #[test]
    fn cloud_observers_are_led_to_their_keys_and_local_ones_are_not() {
        assert!(key_hint("Kilo (free cloud)").is_some());
        assert!(key_hint("OpenAI").is_some());
        assert!(key_hint("Ollama").is_none());
        assert!(key_hint("LM Studio").is_none());
        assert!(key_hint("Custom").is_none());
    }

    #[test]
    fn pane_label_text_uses_the_higher_contrast_color() {
        assert_eq!(label_text(Color32::BLACK), Color32::WHITE);
        assert_eq!(label_text(CYAN), Color32::BLACK);
    }

    #[test]
    fn right_click_on_tile_body_opens_context_menu() {
        for label in [
            "Add pane right",
            "Add pane down",
            "Zoom pane",
            "Rename pane",
            "Pane label color",
            "Close pane",
        ] {
            right_click_opens_menu(390.0, 310.0, label);
        }
    }

    #[test]
    fn right_click_on_tab_opens_context_menu() {
        right_click_opens_menu(120.0, 221.0, "Add pane right");
        right_click_opens_menu(120.0, 221.0, "Add pane down");
        right_click_opens_menu(120.0, 221.0, "Close active pane");
    }

    #[test]
    fn workspace_session_round_trips_tabs_focus_cwd_and_window_geometry() {
        let dir = std::env::temp_dir().join(format!("aura-apis-ws-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pane_cwd = dir.join("project-a");
        std::fs::create_dir_all(&pane_cwd).unwrap();
        let ws_file = dir.join("workspace.toml");
        let panes_dir = dir.join("panes");
        std::fs::create_dir_all(&panes_dir).unwrap();
        std::fs::write(panes_dir.join("tab-1-pane-1.txt"), "prev output line").unwrap();

        let prev = std::env::var_os("AURA_APIS_WORKSPACE");
        std::env::set_var("AURA_APIS_WORKSPACE", &ws_file);

        let mut app = Preview {
            persist_workspace: true,
            ..Preview::default()
        };
        app.sidebar_width = 276.0;
        app.window_size = Some([1360.0, 820.0]);
        app.window_pos = Some([48.0, 32.0]);
        app.panes[1][1].saved_cwd = Some(pane_cwd.to_string_lossy().into_owned());
        let saved_agent = terminal::SavedAgentSession {
            agent: "antigravity".to_owned(),
            session_id: Some("c7ce51b3-d81d-4cf3-8026-87171306f255".to_owned()),
            resume_cmd: "agy --resume 'c7ce51b3-d81d-4cf3-8026-87171306f255'".to_owned(),
        };
        app.panes[1][1].saved_agent = Some(saved_agent.clone());
        let unvisited_agent = terminal::SavedAgentSession {
            agent: "aura".to_owned(),
            session_id: Some("26690939-mwz6v1g2".to_owned()),
            resume_cmd: "aura --chat-id '26690939-mwz6v1g2'".to_owned(),
        };
        app.panes[0][0].saved_agent = Some(unvisited_agent.clone());
        app.switch_tab(1);
        app.active = 1;
        app.zoom[1] = Some(app.panes[1][1].id);
        app.save_session(false);

        let mut restored = Preview::default();
        restored.load_workspace();
        assert_eq!(restored.tab, 1);
        assert_eq!(restored.active, 1);
        assert_eq!(restored.zoom[1], Some(restored.panes[1][1].id));
        assert_eq!(restored.sidebar_width, 276.0);
        assert_eq!(restored.window_size, Some([1360.0, 820.0]));
        assert_eq!(restored.window_pos, Some([48.0, 32.0]));
        assert_eq!(
            restored.panes[1][1].saved_cwd.as_deref(),
            Some(pane_cwd.to_string_lossy().as_ref())
        );
        assert_eq!(restored.panes[1][1].saved_agent.as_ref(), Some(&saved_agent));
        assert_eq!(restored.panes[0][0].saved_agent.as_ref(), Some(&unvisited_agent));
        assert_eq!(
            restored.panes[1][1].saved_transcript.as_deref(),
            Some("prev output line")
        );
        // Re-saving while tab 0 is still unstarted preserves unvisited tab agent state.
        restored.persist_workspace = true;
        restored.save_session(false);
        let mut third = Preview::default();
        third.load_workspace();
        assert_eq!(third.panes[0][0].saved_agent.as_ref(), Some(&unvisited_agent));

        match prev {
            Some(v) => std::env::set_var("AURA_APIS_WORKSPACE", v),
            None => std::env::remove_var("AURA_APIS_WORKSPACE"),
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parse_clipboard_uri_list_and_normalize_file_uris() {
        let dir = std::env::temp_dir().join(format!("aura-apis-clip-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let img = dir.join("shot one.png");
        let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        std::fs::write(&img, png_bytes).unwrap();

        let encoded = format!("copy\nfile:///home/dusan/nonexistent%20file.png\n# comment\n");
        let parsed = parse_clipboard_uri_list(&encoded);
        assert_eq!(
            parsed,
            vec![std::path::PathBuf::from("/home/dusan/nonexistent file.png")]
        );
        assert_eq!(normalize_pasted_file_uris(&encoded), None);

        let raw_existing = format!(
            "file://{}\n",
            img.to_string_lossy().replace(' ', "%20")
        );
        assert_eq!(
            normalize_pasted_file_uris(&raw_existing),
            Some(terminal::quote_path(&img.to_string_lossy()))
        );
        assert_eq!(normalize_pasted_file_uris("https://example.com\n"), None);

        assert_eq!(image_ext_from_bytes(png_bytes, "unknown"), "png");
        assert_eq!(image_ext_from_bytes(b"\xff\xd8\xff\xe0", "file"), "jpg");

        let dropped_bytes = egui::DroppedFile {
            name: "pasted".to_owned(),
            bytes: Some(std::sync::Arc::<[u8]>::from(png_bytes.as_slice())),
            ..Default::default()
        };
        let resolved = resolve_dropped_file_paths(&[dropped_bytes], &dir);
        assert_eq!(resolved.len(), 1);
        let unquoted = resolved[0].trim_matches('\'');
        assert!(unquoted.ends_with(".png"), "unexpected ext: {}", resolved[0]);
        assert_eq!(std::fs::read(unquoted).unwrap(), png_bytes);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn dropping_a_file_with_no_pointer_inserts_into_active_pane() {
        let path = std::env::temp_dir().join(format!(
            "aura apis wayland drop {}.png",
            std::process::id()
        ));
        std::fs::write(&path, b"\x89PNG\r\n\x1a\n").unwrap();
        let ctx = egui::Context::default();
        let mut app = live_app();
        app.active = 1;
        live_render(&ctx, &mut app, vec![], vec![]);
        live_render(
            &ctx,
            &mut app,
            vec![],
            vec![egui::DroppedFile {
                path: Some(path.clone()),
                ..Default::default()
            }],
        );
        wait_until(|| app.panes[0][1].contents().contains("wayland drop"));
        assert!(app.panes[0][1].contents().contains("wayland drop"));
        assert!(!app.panes[0][0].contents().contains("wayland drop"));
        let _ = std::fs::remove_file(path);
    }
}
