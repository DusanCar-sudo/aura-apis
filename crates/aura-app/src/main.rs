#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod keybindings;
mod observer;
mod terminal;

use keybindings::{Action, Keybindings};
use observer::{Config as ObserverSettings, Observer, PRESETS};

use aura_core::status::Status;
use eframe::egui::{self, Color32, Frame, RichText, Stroke};

const BACKGROUND: Color32 = Color32::from_rgb(4, 7, 12);
const BORDER: Color32 = Color32::from_rgb(24, 45, 62);
const CYAN: Color32 = Color32::from_rgb(0, 229, 255);
const MUTED: Color32 = Color32::from_rgb(133, 158, 178);
const AMBER: Color32 = Color32::from_rgb(255, 188, 89);
const GREEN: Color32 = Color32::from_rgb(102, 229, 170);

const TABS: [&str; 3] = ["Runtime", "Integration", "Release"];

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
        }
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

#[derive(Clone, Copy)]
enum Direction {
    Right,
    Down,
}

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
                    let (_, _, divider) = geometry(*ratio);
                    let color = if response.hovered() || response.dragged() {
                        CYAN
                    } else {
                        BORDER
                    };
                    let center = divider.center();
                    let handle = match direction {
                        Direction::Right => egui::vec2(2.0, divider.height().min(28.0)),
                        Direction::Down => egui::vec2(divider.width().min(28.0), 2.0),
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

struct Preview {
    tab: usize,
    tab_names: Vec<String>,
    tab_colors: Vec<Option<Color32>>,
    logo: Option<egui::TextureHandle>,
    active: usize,
    compact: bool,
    studio: bool,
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
    live: bool,
    observer: Observer,
    observer_open: bool,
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
        Self {
            tab: 0,
            tab_names: TABS.map(str::to_owned).to_vec(),
            tab_colors: vec![None; TABS.len()],
            logo: None,
            active: 0,
            compact: false,
            studio: false,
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
            live: false,
            observer: Observer::default(),
            observer_open: false,
        }
    }
}

enum PaneAction {
    Add(usize, Direction),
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

impl eframe::App for Preview {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.render(ctx);
    }
}

impl Preview {
    fn update_panes(&mut self, action: PaneAction) {
        let panes = &mut self.panes[self.tab];
        match action {
            PaneAction::Add(index, direction) => {
                let id = self.next_pane_id;
                self.next_pane_id += 1;
                self.layouts[self.tab].split(panes[index].id, id, direction);
                self.zoom[self.tab] = None;
                panes.insert(
                    index + 1,
                    Pane::new(id, format!("Pane {}", id + 1), LOGO_PALETTE),
                );
                self.active = index + 1;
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
            }
            PaneAction::Remove(_) => {}
        }
    }

    fn new_tab(&mut self) {
        let id = self.next_pane_id;
        self.next_pane_id += 1;
        self.tab = self.tab_names.len();
        self.tab_names
            .push(format!("Terminal {}", self.tab + 1 - TABS.len()));
        self.panes
            .push(vec![Pane::new(id, "Shell".to_owned(), LOGO_PALETTE)]);
        self.layouts.push(Layout::Leaf(id));
        self.tab_colors.push(None);
        self.zoom.push(None);
        self.active = 0;
        self.studio = false;
    }

    fn menu_bar(&mut self, ctx: &egui::Context) -> bool {
        let mut open = false;
        egui::TopBottomPanel::top("app-menu").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    open = true;
                    if ui.button("New tab").clicked() {
                        self.new_tab();
                        ui.close_menu();
                    }
                    if ui.button("New tile").clicked() {
                        self.update_panes(PaneAction::Add(self.active, Direction::Right));
                        self.studio = false;
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Workspace wallpaper…").clicked() {
                        self.wallpaper_open = true;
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
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Close window").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        ui.close_menu();
                    }
                });
                ui.menu_button("Edit", |ui| {
                    open = true;
                    let pane = &self.panes[self.tab][self.active];
                    if ui.button("Copy terminal output").clicked() {
                        ctx.copy_text(pane.contents());
                        ui.close_menu();
                    }
                    if ui.button("Rename pane…").clicked() {
                        self.rename = Some(pane.label_draft(self.tab));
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
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }

    fn terminal_keyboard(&mut self, ctx: &egui::Context) {
        let (mut events, modifiers) = ctx.input(|input| (input.events.clone(), input.modifiers));
        let pending = self.pending_paste;
        let requested =
            pending.is_some_and(|(_, _, deadline)| std::time::Instant::now() <= deadline);
        let has_clipboard_text = events
            .iter()
            .any(|event| matches!(event, egui::Event::Paste(_)));
        if let Some((tab, id, _)) = pending {
            if has_clipboard_text {
                self.pending_paste = None;
                if tab != self.tab || id != self.panes[self.tab][self.active].id {
                    events.retain(|event| !matches!(event, egui::Event::Paste(_)));
                }
            } else if requested {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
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
            }
        }
        if !changes_pane && self.active == index && self.rename.is_none() {
            let pane = &mut self.panes[self.tab][self.active];
            if let Some(terminal) = &mut pane.terminal {
                if !terminal.exited() {
                    pane.terminal_error = terminal.input(&events).err().map(str::to_owned);
                }
            }
        }
    }

    fn render(&mut self, ctx: &egui::Context) {
        let mut menu_open = self.menu_bar(ctx);
        let mut middle_paste = false;
        let rail = &PALETTES[self.panes[self.tab][self.active].preset];
        egui::SidePanel::left("navigation")
            .resizable(!self.compact)
            .default_width(if self.compact { 66.0 } else { 240.0 })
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
                let logo = |ui: &mut egui::Ui, width: f32| {
                    let size = egui::vec2(width, width * 0.48);
                    if let Some(texture) = &self.logo {
                        ui.add(egui::Image::new((texture.id(), size)).uv(
                            egui::Rect::from_min_max(
                                egui::pos2(0.11, 0.36),
                                egui::pos2(0.90, 0.74),
                            ),
                        ))
                        .on_hover_text("AURA APIS");
                    } else {
                        ui.allocate_space(size);
                    }
                };
                if self.compact {
                    logo(ui, 42.0);
                    if ui.button("»").on_hover_text("Expand sidebar").clicked() {
                        self.compact = false;
                    }
                } else {
                    ui.horizontal(|ui| {
                        logo(ui, 132.0);
                        if ui.button("«").on_hover_text("Compact sidebar").clicked() {
                            self.compact = true;
                        }
                    });
                }
                ui.add_space(12.0);
                if !self.compact {
                    rail_caption(ui, "MACHINE / SPACE");
                    ui.label(RichText::new("Local · Arch Linux").strong());
                    ui.label(RichText::new("dae-desktop").monospace().color(rail.text));
                    ui.add_space(24.0);
                    rail_caption(ui, "TABS");
                }
                egui::ScrollArea::vertical()
                    .id_salt("tab-list")
                    .max_height((ui.available_height() * 0.55).max(80.0))
                    .show(ui, |ui| {
                        for index in 0..self.tab_names.len() {
                            let name = self.tab_names[index].clone();
                            let (status, _) = status_label(
                                self.panes[index]
                                    .iter()
                                    .map(Pane::agent_status)
                                    .find(|status| *status != Status::Unknown)
                                    .unwrap_or_default(),
                            );
                            let text = if self.compact { &name[..1] } else { &name };
                            let selected = self.tab == index && !self.studio;
                            let mut button = egui::Button::new(RichText::new(text).color(
                                self.tab_colors[index].map(label_text).unwrap_or(rail.text),
                            ))
                            .selected(selected);
                            if let Some(chosen) = self.tab_colors[index] {
                                button = button.fill(chosen).stroke(if selected {
                                    Stroke::new(2.0_f32, label_text(chosen))
                                } else {
                                    Stroke::NONE
                                });
                            } else if selected {
                                button = button
                                    .fill(rail.background)
                                    .stroke(Stroke::new(1.0_f32, rail.edge));
                            } else {
                                button = button.frame(false);
                            }
                            let response = ui
                                .add_sized([ui.available_width(), 31.0], button)
                                .on_hover_text(format!("{name} · {status}"));
                            if response.clicked() {
                                self.tab = index;
                                self.active = 0;
                                self.studio = false;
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
                                    if ui.button("Customize tab tiles").clicked() {
                                        self.tab = index;
                                        self.active = 0;
                                        self.studio = true;
                                        ui.close_menu();
                                    }
                                    if ui.button("Copy tab name").clicked() {
                                        ui.ctx().copy_text(name.clone());
                                        ui.close_menu();
                                    }
                                })
                                .is_some();
                        }
                    });
                if ui
                    .button(if self.compact { "+" } else { "+ New tab" })
                    .on_hover_text("Create a tab with a new shell")
                    .clicked()
                {
                    self.new_tab();
                }
                if !self.compact {
                    ui.add_space(24.0);
                    rail_caption(ui, "AGENT ATTENTION");
                    let mut jump = None;
                    for (tab, panes) in self.panes.iter().enumerate() {
                        for (index, pane) in panes.iter().enumerate() {
                            let state = pane.agent_status();
                            if !matches!(state, Status::Blocked | Status::Done) {
                                continue;
                            }
                            let (label, color) = status_label(state);
                            if ui
                                .add(
                                    egui::Button::new(format!("{} · {label}", pane.name))
                                        .stroke(Stroke::new(1.0_f32, color)),
                                )
                                .clicked()
                            {
                                jump = Some((tab, index));
                            }
                        }
                    }
                    if let Some((tab, index)) = jump {
                        self.tab = tab;
                        self.active = index;
                        self.zoom[tab] = None;
                        self.studio = false;
                    }
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.label(
                        RichText::new(if self.compact {
                            "Live"
                        } else {
                            "LOCAL TERMINALS"
                        })
                        .monospace()
                        .size(10.0)
                        .color(rail.text),
                    );
                    if ui
                        .selectable_label(
                            self.studio,
                            if self.compact { "T" } else { "Theme Studio" },
                        )
                        .on_hover_text("Theme Studio")
                        .clicked()
                    {
                        self.studio = !self.studio;
                    }
                    let enabled = self.observer.config.enabled;
                    let text = match (self.compact, enabled) {
                        (true, _) => "Obs",
                        (false, true) => "Observer: ON",
                        (false, false) => "Observer: OFF",
                    };
                    if ui
                        .add(egui::Button::new(RichText::new(text).color(if enabled {
                            GREEN
                        } else {
                            MUTED
                        })))
                        .on_hover_text("Observer agent settings")
                        .clicked()
                    {
                        self.observer_open = true;
                    }
                    if !self.compact {
                        ui.add_space(10.0);
                        rail_caption(ui, "ACTIVE AGENTS");
                        egui::ScrollArea::vertical()
                            .id_salt("agent-list")
                            .max_height((ui.available_height() * 0.8).max(60.0))
                            .show(ui, |ui| {
                                let mut jump = None;
                                let mut empty = true;
                                for (tab, panes) in self.panes.iter().enumerate() {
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
                                        let (label, _) = status_label(status);
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(format!(
                                                        "{} · {agent} · {label}",
                                                        pane.name
                                                    ))
                                                    .size(12.0)
                                                    .color(rail.text),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_text(format!("Jump to {}", pane.name))
                                            .clicked()
                                        {
                                            jump = Some((tab, index));
                                        }
                                        match self.observer.notes.get(&pane.id) {
                                            Some(note) => ui.add(
                                                egui::Label::new(
                                                    RichText::new(&note.text)
                                                        .size(11.0)
                                                        .color(rail.text),
                                                )
                                                .wrap(),
                                            ),
                                            None if enabled => ui.label(
                                                RichText::new("Observing…")
                                                    .size(11.0)
                                                    .color(rail.text),
                                            ),
                                            None => ui.label(
                                                RichText::new("Observer is off")
                                                    .size(11.0)
                                                    .color(rail.text),
                                            ),
                                        };
                                    }
                                }
                                if empty {
                                    ui.label(
                                        RichText::new("None running").size(11.0).color(rail.text),
                                    );
                                }
                                if let Some((tab, index)) = jump {
                                    self.tab = tab;
                                    self.active = index;
                                    self.zoom[tab] = None;
                                    self.studio = false;
                                }
                            });
                    }
                });
            });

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
                let (status, color) =
                    status_label(self.panes[self.tab][self.active].agent_status());
                ui.label(
                    RichText::new(if self.studio { "Theme Studio" } else { tab })
                        .size(23.0)
                        .strong(),
                );
                if self.studio {
                    let pane = &mut self.panes[self.tab][self.active];
                    ui.horizontal(|ui| {
                        ui.label("Theme");
                        ui.menu_button(PALETTES[pane.preset].name, |ui| {
                            if let Some(preset) = palette_choice(ui) {
                                apply_palette(pane, preset, false);
                            }
                        });
                        ui.menu_button("Theme + label combo", |ui| {
                            if let Some(preset) = palette_choice(ui) {
                                apply_palette(pane, preset, true);
                                self.tab_colors[self.tab] = pane.label_color;
                            }
                        });
                    });
                    let original = TileStyle::preset(pane.preset);
                    let mut style = pane.style.clone().unwrap_or_else(|| original.clone());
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
                    pane.style = (style != original).then_some(style);
                    ui.label("Pane background image");
                    pane.background_image.controls(ui, 0.3);
                } else {
                    ui.label(RichText::new(status).monospace().size(11.0).color(color));
                }
                ui.add_space(10.0);
                let mut action = None;
                let mut paste = false;
                let count = self.panes[self.tab].len();
                let area = ui.available_rect_before_wrap();
                let mut tiles = Vec::new();
                if let Some(id) = self.zoom[self.tab] {
                    tiles.push((id, area));
                } else {
                    self.layouts[self.tab].rectangles(area, &mut tiles, Some(ui));
                }
                for (id, rect) in tiles {
                    let Some(index) = self.panes[self.tab].iter().position(|pane| pane.id == id)
                    else {
                        continue;
                    };
                    let pane = &mut self.panes[self.tab][index];
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |tile_ui| {
                        tile_ui.set_clip_rect(rect.intersect(tile_ui.clip_rect()));
                        let style = pane
                            .style
                            .clone()
                            .unwrap_or_else(|| TileStyle::preset(pane.preset));
                        let edge_width = if self.active == index {
                            2.0_f32
                        } else {
                            1.0_f32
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
                            .stroke(Stroke::new(edge_width, style.edge))
                            .inner_margin(12.0)
                            .show(tile_ui, |ui| {
                                if let Some(image) = &pane.background_image.image {
                                    image.paint(ui.painter(), rect.shrink(edge_width));
                                }
                                ui.set_min_size(egui::vec2(
                                    ui.available_width(),
                                    ui.available_height().max(0.0),
                                ));
                                let header = ui
                                    .horizontal(|ui| {
                                        let response = if let Some(color) = pane.label_color {
                                            ui.add(
                                                egui::Button::new(
                                                    RichText::new(&pane.name)
                                                        .color(label_text(color))
                                                        .strong(),
                                                )
                                                .fill(color),
                                            )
                                        } else {
                                            ui.selectable_label(
                                                self.active == index,
                                                RichText::new(&pane.name)
                                                    .color(style.edge)
                                                    .strong(),
                                            )
                                        };
                                        if response.clicked() {
                                            self.active = index;
                                        }
                                        caption(ui, PALETTES[pane.preset].name);
                                        response
                                    })
                                    .inner;
                                ui.separator();
                                if self.live {
                                    let area = ui
                                        .available_rect_before_wrap()
                                        .intersect(rect.shrink(12.0));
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
                                        match terminal::Terminal::start(ctx, size) {
                                            Ok(terminal) => pane.terminal = Some(terminal),
                                            Err(error) => pane.terminal_error = Some(error),
                                        }
                                    }
                                    if let Some(terminal) = &mut pane.terminal {
                                        terminal.resize(size);
                                        if !menu_open
                                            && self.rename.is_none()
                                            && !self.wallpaper_open
                                            && !self.keybindings_open
                                            && !self.observer_open
                                        {
                                            let (pointer, delta, dropped) = ui.input(|input| {
                                                (
                                                    input.pointer.latest_pos(),
                                                    input.raw_scroll_delta.y,
                                                    input
                                                        .raw
                                                        .dropped_files
                                                        .iter()
                                                        .filter_map(|file| file.path.as_ref())
                                                        .map(|path| {
                                                            terminal::quote_path(
                                                                &path.to_string_lossy(),
                                                            )
                                                        })
                                                        .collect::<Vec<_>>(),
                                                )
                                            });
                                            if let Some(pointer) =
                                                pointer.filter(|pointer| area.contains(*pointer))
                                            {
                                                if delta != 0.0 && ui.rect_contains_pointer(area) {
                                                    terminal.wheel(delta, area, pointer, cell);
                                                }
                                                if !dropped.is_empty() {
                                                    self.active = index;
                                                    let events: Vec<_> = dropped
                                                        .iter()
                                                        .map(|path| egui::Event::Text(path.clone()))
                                                        .collect();
                                                    pane.terminal_error = terminal
                                                        .input(&events)
                                                        .err()
                                                        .map(str::to_owned);
                                                }
                                            }
                                        }

                                        if !menu_open
                                            && !self.studio
                                            && self.rename.is_none()
                                            && !self.wallpaper_open
                                            && !self.keybindings_open
                                            && !self.observer_open
                                        {
                                            let (focus, paste) = terminal.select(ui, area, cell);
                                            if focus {
                                                self.active = index;
                                            }
                                            middle_paste |= paste;
                                        }
                                        terminal.paint(
                                            &ui.painter().with_clip_rect(area),
                                            area,
                                            cell,
                                            &style,
                                            self.active == index && !self.studio,
                                        );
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
                                if ui
                                    .add_enabled(count > 1, egui::Button::new("Close pane"))
                                    .clicked()
                                {
                                    action = Some(PaneAction::Remove(index));
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button("Customize tile").clicked() {
                                    self.active = index;
                                    self.studio = true;
                                    ui.close_menu();
                                }
                                ui.menu_button("Theme", |ui| {
                                    if let Some(preset) = palette_choice(ui) {
                                        apply_palette(pane, preset, false);
                                    }
                                });
                                ui.menu_button("Theme + label combo", |ui| {
                                    if let Some(preset) = palette_choice(ui) {
                                        apply_palette(pane, preset, true);
                                        self.tab_colors[self.tab] = pane.label_color;
                                    }
                                });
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
                                    ui.close_menu();
                                }
                            })
                            .is_some();
                    });
                }
                if let Some(action) = action {
                    self.update_panes(action);
                }
                if paste {
                    self.request_paste(ctx);
                }
            });
        self.observer.poll(&mut self.panes);
        if self.live
            && !self.studio
            && self.rename.is_none()
            && !self.wallpaper_open
            && !self.keybindings_open
            && !self.observer_open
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
                }
            } else if open && !cancel {
                self.rename = Some(draft);
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    eframe::run_native(
        "AURA APIS",
        eframe::NativeOptions {
            renderer: eframe::Renderer::Wgpu,
            viewport: egui::ViewportBuilder::default()
                .with_app_id("aura-apis")
                .with_inner_size([1120.0, 680.0])
                .with_min_inner_size([650.0, 460.0]),
            ..Default::default()
        },
        Box::new(|cc| {
            let mut visuals = egui::Visuals::dark();
            visuals.selection.bg_fill = Color32::from_rgb(14, 43, 58);
            visuals.selection.stroke = Stroke::new(1.0_f32, CYAN);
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
            cc.egui_ctx.set_visuals(visuals);
            let logo = image::load_from_memory_with_format(
                include_bytes!("../assets/aura-apis-logo.png"),
                image::ImageFormat::Png,
            )?
            .resize(512, 512, image::imageops::FilterType::Lanczos3)
            .into_rgba8();
            let logo = cc.egui_ctx.load_texture(
                "aura-apis-logo",
                egui::ColorImage::from_rgba_unmultiplied(
                    [logo.width() as usize, logo.height() as usize],
                    logo.as_raw(),
                ),
                egui::TextureOptions::LINEAR,
            );
            let mut app = Preview {
                logo: Some(logo),
                live: true,
                observer: Observer::load(),
                ..Preview::default()
            };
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
        assert_eq!(app.panes[0][0].contents(), bottom);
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
}
