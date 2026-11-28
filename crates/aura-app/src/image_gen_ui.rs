//! UI components for local AI image generation

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use crate::image_gen::{
    GeneratedImage, GenerationParams, GenerationProgress, GenerationRequest, GenerationResult,
    GenerationTarget, ImageGenerator, IMAGE_GEN_PRESETS,
};
use eframe::egui::{self, Color32, RichText, ScrollArea, Sense, TextureHandle, TextureOptions, Ui, Vec2};

/// UI state for image generation dialog
pub struct ImageGenDialog {
    pub open: bool,
    pub target: Option<GenerationTarget>,
    pub generation_target: Option<GenerationTarget>,
    pub prompt: String,
    pub negative_prompt: String,
    pub params: GenerationParams,
    pub selected_preset: usize,
    pub selected_model: usize,
    pub models: Vec<String>,
    pub samplers: Vec<String>,
    pub schedulers: Vec<String>,
    pub loading_models: bool,
    models_rx: Option<mpsc::Receiver<Result<(Vec<String>, Vec<String>), String>>>,
    pub generation_id: Option<u64>,
    pub progress: Option<GenerationProgress>,
    pub preview_texture: Option<TextureHandle>,
    pub error: Option<String>,
    pub show_advanced: bool,
    pub last_generated: Vec<GeneratedImage>,
    last_thumbs: Vec<TextureHandle>,
    pub pending_apply: Option<(GenerationTarget, GeneratedImage)>,
    pub gallery_open: bool,
}

/// Gallery state for browsing generated images
pub struct ImageGallery {
    pub open: bool,
    pub images: Vec<GalleryImage>,
    pub selected: Option<usize>,
    pub thumbnails: HashMap<String, TextureHandle>,
    pub filter_prompt: String,
}

#[derive(Clone, Debug)]
pub struct GalleryImage {
    pub path: PathBuf,
    pub metadata_path: PathBuf,
    pub metadata: Option<crate::image_gen::ImageMetadata>,
}

impl ImageGenDialog {
    pub fn new() -> Self {
        Self {
            open: false,
            target: None,
            generation_target: None,
            prompt: String::new(),
            negative_prompt: String::new(),
            params: GenerationParams::default(),
            selected_preset: 0,
            selected_model: 0,
            models: Vec::new(),
            samplers: vec!["euler_a".to_owned(), "euler".to_owned(), "dpmpp_2m".to_owned()],
            schedulers: vec![
                "karras".to_owned(),
                "normal".to_owned(),
                "exponential".to_owned(),
                "sgm_uniform".to_owned(),
                "simple".to_owned(),
                "ddim_uniform".to_owned(),
            ],
            loading_models: false,
            models_rx: None,
            generation_id: None,
            progress: None,
            preview_texture: None,
            error: None,
            show_advanced: false,
            last_generated: Vec::new(),
            last_thumbs: Vec::new(),
            pending_apply: None,
            gallery_open: false,
        }
    }

    pub fn open_for(&mut self, target: GenerationTarget, pane_size: Option<(u32, u32)>) {
        self.target = Some(target);
        self.open = true;
        self.error = None;
        self.generation_id = None;
        self.progress = None;
        self.preview_texture = None;

        if let Some((w, h)) = pane_size {
            self.params.width = w.clamp(256, 2048);
            self.params.height = h.clamp(256, 2048);
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, generator: &mut ImageGenerator) {
        if !self.open {
            return;
        }

        let mut keep_open = true;
        egui::Window::new("Generate Image")
            .open(&mut keep_open)
            .resizable(true)
            .default_size([500.0, 620.0])
            .show(ctx, |ui| {
                self.render_content(ui, generator);
            });

        if !keep_open {
            self.open = false;
            self.generation_id = None;
            self.progress = None;
        }
    }

    fn render_content(&mut self, ui: &mut Ui, generator: &mut ImageGenerator) {
        ScrollArea::vertical().show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;

            ui.group(|ui| {
                ui.heading("Provider");
                egui::ComboBox::from_id_salt("dialog-img-provider")
                    .selected_text(IMAGE_GEN_PRESETS[self.selected_preset].name)
                    .show_ui(ui, |ui| {
                        for (i, preset) in IMAGE_GEN_PRESETS.iter().enumerate() {
                            ui.selectable_value(&mut self.selected_preset, i, preset.name);
                        }
                    });

                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.loading_models, egui::Button::new("Load Models"))
                        .clicked()
                    {
                        self.loading_models = true;
                        self.error = None;
                        let provider = generator.provider();
                        let ctx = ui.ctx().clone();
                        let (tx, rx) = mpsc::channel();
                        self.models_rx = Some(rx);
                        std::thread::spawn(move || {
                            let res = provider
                                .get_models()
                                .and_then(|models| provider.get_samplers().map(|samplers| (models, samplers)));
                            let _ = tx.send(res);
                            ctx.request_repaint();
                        });
                    }
                    if self.loading_models {
                        ui.spinner();
                    }
                });
            });

            ui.separator();

            ui.group(|ui| {
                ui.heading("Model");
                if !self.models.is_empty() {
                    let current = self
                        .models
                        .get(self.selected_model)
                        .cloned()
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt("dialog-img-model")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for (i, model) in self.models.iter().enumerate() {
                                ui.selectable_value(&mut self.selected_model, i, model);
                            }
                        });
                } else {
                    ui.label(format!(
                        "Active default: {} (click Load Models to refresh)",
                        generator.get_model()
                    ));
                }
            });

            ui.separator();

            ui.group(|ui| {
                ui.heading("Prompt");
                ui.add(
                    egui::TextEdit::multiline(&mut self.prompt)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .hint_text("Describe the image you want to generate…")
                        .font(egui::TextStyle::Monospace),
                );
                ui.label(format!("{} characters", self.prompt.len()));
            });

            ui.group(|ui| {
                ui.heading("Negative Prompt");
                ui.add(
                    egui::TextEdit::multiline(&mut self.negative_prompt)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text("What to avoid…")
                        .font(egui::TextStyle::Monospace),
                );
            });

            ui.separator();

            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.heading("Parameters");
                    if ui
                        .button(if self.show_advanced {
                            "Hide Advanced"
                        } else {
                            "Show Advanced"
                        })
                        .clicked()
                    {
                        self.show_advanced = !self.show_advanced;
                    }
                });

                if self.show_advanced {
                    ui.columns(2, |cols| {
                        cols[0].add(
                            egui::DragValue::new(&mut self.params.width)
                                .range(64..=2048)
                                .speed(8)
                                .prefix("Width: "),
                        );
                        cols[1].add(
                            egui::DragValue::new(&mut self.params.height)
                                .range(64..=2048)
                                .speed(8)
                                .prefix("Height: "),
                        );
                    });
                    ui.columns(2, |cols| {
                        cols[0].add(
                            egui::DragValue::new(&mut self.params.steps)
                                .range(1..=150)
                                .speed(1)
                                .prefix("Steps: "),
                        );
                        cols[1].add(
                            egui::DragValue::new(&mut self.params.cfg_scale)
                                .range(1.0..=30.0)
                                .speed(0.1)
                                .prefix("CFG Scale: "),
                        );
                    });
                    ui.columns(2, |cols| {
                        cols[0].add(
                            egui::DragValue::new(&mut self.params.batch_size)
                                .range(1..=8)
                                .speed(1)
                                .prefix("Batch: "),
                        );
                        cols[1].add(
                            egui::DragValue::new(&mut self.params.seed)
                                .speed(1)
                                .prefix("Seed: "),
                        );
                    });

                    egui::ComboBox::from_label("Sampler")
                        .selected_text(&self.params.sampler)
                        .show_ui(ui, |ui| {
                            for sampler in &self.samplers {
                                ui.selectable_value(&mut self.params.sampler, sampler.clone(), sampler);
                            }
                        });

                    egui::ComboBox::from_label("Scheduler")
                        .selected_text(&self.params.scheduler)
                        .show_ui(ui, |ui| {
                            for scheduler in &self.schedulers {
                                ui.selectable_value(
                                    &mut self.params.scheduler,
                                    scheduler.clone(),
                                    scheduler,
                                );
                            }
                        });
                } else {
                    ui.horizontal(|ui| {
                        ui.label(format!("{}x{}", self.params.width, self.params.height));
                        ui.label(format!("Steps: {}", self.params.steps));
                        ui.label(format!("CFG: {:.1}", self.params.cfg_scale));
                        ui.label(format!("Batch: {}", self.params.batch_size));
                        ui.label(format!(
                            "Seed: {}",
                            if self.params.seed >= 0 {
                                self.params.seed.to_string()
                            } else {
                                "Random".to_owned()
                            }
                        ));
                    });
                }
            });

            ui.separator();

            if let Some(progress) = &self.progress {
                ui.group(|ui| {
                    ui.heading("Generating…");
                    let frac = if progress.total_steps > 0 {
                        progress.step as f32 / progress.total_steps as f32
                    } else {
                        0.0
                    };
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .text(format!("Step {} / {}", progress.step, progress.total_steps)),
                    );
                    if let Some(texture) = &self.preview_texture {
                        ui.add(egui::Image::new((texture.id(), Vec2::new(256.0, 256.0))));
                    }
                    if ui.button("Interrupt").clicked() {
                        let _ = generator.interrupt();
                    }
                });
            } else if self.generation_id.is_some() {
                ui.group(|ui| {
                    ui.heading("Generating…");
                    ui.spinner();
                    ui.label("Waiting for provider response…");
                    if ui.button("Interrupt").clicked() {
                        let _ = generator.interrupt();
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    let can_generate = !self.prompt.trim().is_empty() && generator.config.enabled;
                    if ui
                        .add_enabled(
                            can_generate,
                            egui::Button::new(RichText::new("Generate").size(15.0))
                                .min_size(Vec2::new(120.0, 36.0)),
                        )
                        .clicked()
                    {
                        self.start_generation(generator);
                    }
                    if ui.button("Gallery").clicked() {
                        self.gallery_open = true;
                    }
                    if !generator.config.enabled {
                        ui.label(
                            RichText::new("Enable image generation in Settings")
                                .color(Color32::GRAY),
                        );
                    }
                });
            }

            if let Some(error) = self.error.clone() {
                let mut error_to_clear = Some(error);
                ui.group(|ui| {
                    ui.colored_label(Color32::from_rgb(255, 188, 89), format!("Error: {}", error_to_clear.as_ref().unwrap()));
                    if ui.button("Dismiss").clicked() {
                        self.error = None;
                        error_to_clear = None;
                    }
                });
            }

            if !self.last_thumbs.is_empty() {
                ui.separator();
                ui.heading("Last Generated (click to apply)");
                ui.horizontal_wrapped(|ui| {
                    for (i, texture) in self.last_thumbs.iter().enumerate() {
                        let response = ui
                            .add(
                                egui::Image::new((texture.id(), Vec2::new(128.0, 128.0)))
                                    .sense(Sense::click()),
                            )
                            .on_hover_text(
                                self.last_generated
                                    .get(i)
                                    .map_or_else(String::new, |img| format!("Click to apply · Seed: {}", img.seed)),
                            );
                        if response.clicked() {
                            if let (Some(target), Some(img)) =
                                (self.target.clone(), self.last_generated.get(i).cloned())
                            {
                                self.pending_apply = Some((target, img));
                            }
                        }
                    }
                });
            }
        });
    }

    fn start_generation(&mut self, generator: &mut ImageGenerator) {
        let model = self
            .models
            .get(self.selected_model)
            .cloned()
            .unwrap_or_else(|| generator.get_model().to_owned());
        let request = GenerationRequest {
            prompt: self.prompt.clone(),
            negative_prompt: if self.negative_prompt.trim().is_empty() {
                self.params.negative_prompt.clone()
            } else {
                self.negative_prompt.clone()
            },
            params: self.params.clone(),
            init_image: None,
            mask_image: None,
            model,
        };

        if let Some(target) = self.target.clone() {
            self.generation_id = Some(generator.generate(request, target));
            self.error = None;
            self.progress = None;
        }
    }

    pub fn poll_results(&mut self, generator: &mut ImageGenerator, ctx: &egui::Context) {
        if let Some(rx) = self.models_rx.take() {
            match rx.try_recv() {
                Ok(result) => {
                    self.loading_models = false;
                    match result {
                        Ok((models, samplers)) => {
                            self.models = models;
                            if !samplers.is_empty() {
                                self.samplers = samplers;
                            }
                            self.selected_model = 0;
                        }
                        Err(err) => self.error = Some(err),
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.models_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading_models = false;
                }
            }
        }

        for result in generator.poll() {
            match result {
                GenerationResult::Progress(id, progress) => {
                    if Some(id) == self.generation_id {
                        if let Some(preview) = &progress.preview {
                            if let Ok(img) = image::load_from_memory(preview) {
                                let rgba = img.to_rgba8();
                                let size = [rgba.width() as usize, rgba.height() as usize];
                                self.preview_texture = Some(ctx.load_texture(
                                    "gen_preview",
                                    egui::ColorImage::from_rgba_unmultiplied(size, &rgba),
                                    TextureOptions::LINEAR,
                                ));
                            }
                        }
                        self.progress = Some(progress);
                        ctx.request_repaint();
                    }
                }
                GenerationResult::Complete(id, images) => {
                    if Some(id) == self.generation_id {
                        self.generation_id = None;
                        self.progress = None;
                        self.preview_texture = None;
                        self.last_thumbs = images
                            .iter()
                            .enumerate()
                            .filter_map(|(i, img)| {
                                let loaded = image::load_from_memory(&img.data).ok()?;
                                let rgba = loaded.thumbnail(256, 256).to_rgba8();
                                let size = [rgba.width() as usize, rgba.height() as usize];
                                Some(ctx.load_texture(
                                    format!("gen_thumb_{id}_{i}"),
                                    egui::ColorImage::from_rgba_unmultiplied(size, &rgba),
                                    TextureOptions::LINEAR,
                                ))
                            })
                            .collect();
                        if let (Some(target), Some(first)) =
                            (self.generation_target.take().or_else(|| self.target.clone()), images.first().cloned())
                        {
                            self.pending_apply = Some((target, first));
                        }
                        self.last_generated = images;
                        ctx.request_repaint();
                    }
                }
                GenerationResult::Error(id, error) => {
                    if Some(id) == self.generation_id {
                        self.generation_id = None;
                        self.progress = None;
                        self.error = Some(error);
                        ctx.request_repaint();
                    }
                }
            }
        }
    }
}

impl ImageGallery {
    pub fn new() -> Self {
        Self {
            open: false,
            images: Vec::new(),
            selected: None,
            thumbnails: HashMap::new(),
            filter_prompt: String::new(),
        }
    }

    pub fn load_from_dir(&mut self, dir: &Path, ctx: &egui::Context) {
        self.images.clear();
        self.thumbnails.clear();

        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("png") {
                    let meta_path = path.with_extension("json");
                    let metadata = if meta_path.exists() {
                        std::fs::read_to_string(&meta_path)
                            .ok()
                            .and_then(|s| serde_json::from_str(&s).ok())
                    } else {
                        None
                    };
                    self.images.push(GalleryImage {
                        path,
                        metadata_path: meta_path,
                        metadata,
                    });
                }
            }
        }

        self.images.sort_by(|a, b| {
            b.path
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
                .cmp(
                    &a.path
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                )
        });

        let paths: Vec<PathBuf> = self.images.iter().map(|img| img.path.clone()).collect();
        for path in &paths {
            self.load_thumbnail(path, ctx);
        }
    }

    fn load_thumbnail(&mut self, path: &Path, ctx: &egui::Context) {
        if let Ok(loaded) = image::ImageReader::open(path) {
            if let Ok(decoded) = loaded.decode() {
                let thumb = decoded.thumbnail(128, 128);
                let rgba = thumb.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let texture = ctx.load_texture(
                    format!("thumb_{}", path.display()),
                    egui::ColorImage::from_rgba_unmultiplied(size, &rgba),
                    TextureOptions::LINEAR,
                );
                self.thumbnails
                    .insert(path.to_string_lossy().to_string(), texture);
            }
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        output_dir: &Path,
        active_pane_id: usize,
    ) -> Option<(GenerationTarget, GeneratedImage)> {
        if !self.open {
            return None;
        }

        let mut result = None;
        let mut keep_open = true;
        let mut needs_refresh = false;

        egui::Window::new("Image Gallery")
            .open(&mut keep_open)
            .resizable(true)
            .default_size([760.0, 560.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Filter:");
                    ui.text_edit_singleline(&mut self.filter_prompt);
                    if ui.button("Refresh").clicked() {
                        needs_refresh = true;
                    }
                });

                ui.separator();

                if self.images.is_empty() {
                    ui.label("No generated images found yet.");
                } else {
                    ScrollArea::vertical().show(ui, |ui| {
                        ui.columns(4, |cols| {
                            for (i, img) in self.images.iter().enumerate() {
                                let col = &mut cols[i % 4];
                                let matches_filter = self.filter_prompt.is_empty()
                                    || img
                                        .metadata
                                        .as_ref()
                                        .map(|m| {
                                            m.prompt
                                                .to_lowercase()
                                                .contains(&self.filter_prompt.to_lowercase())
                                        })
                                        .unwrap_or(false);

                                if !matches_filter {
                                    continue;
                                }

                                col.group(|ui| {
                                    if let Some(thumb) =
                                        self.thumbnails.get(&img.path.to_string_lossy().to_string())
                                    {
                                        let response = ui
                                            .add(
                                                egui::Image::new((thumb.id(), Vec2::new(128.0, 128.0)))
                                                    .sense(Sense::click()),
                                            );
                                        if response.clicked() {
                                            self.selected = Some(i);
                                        }
                                    } else {
                                        ui.label("Loading…");
                                    }

                                    if let Some(meta) = &img.metadata {
                                        ui.add(egui::Label::new(RichText::new(&meta.prompt).small()).truncate());
                                        ui.label(
                                            RichText::new(format!(
                                                "{}x{} · {} steps",
                                                meta.params.width, meta.params.height, meta.params.steps
                                            ))
                                            .small()
                                            .color(Color32::GRAY),
                                        );
                                    }

                                    ui.horizontal(|ui| {
                                        if ui.small_button("Pane").clicked() {
                                            if let Ok(data) = std::fs::read(&img.path) {
                                                let gen_img = GeneratedImage {
                                                    data,
                                                    metadata: img.metadata.clone().unwrap_or_default(),
                                                    seed: img
                                                        .metadata
                                                        .as_ref()
                                                        .map(|m| m.params.seed.max(0) as u64)
                                                        .unwrap_or(0),
                                                };
                                                result = Some((
                                                    GenerationTarget::PaneBackground(active_pane_id),
                                                    gen_img,
                                                ));
                                            }
                                        }
                                        if ui.small_button("Workspace").clicked() {
                                            if let Ok(data) = std::fs::read(&img.path) {
                                                let gen_img = GeneratedImage {
                                                    data,
                                                    metadata: img.metadata.clone().unwrap_or_default(),
                                                    seed: img
                                                        .metadata
                                                        .as_ref()
                                                        .map(|m| m.params.seed.max(0) as u64)
                                                        .unwrap_or(0),
                                                };
                                                result = Some((
                                                    GenerationTarget::WorkspaceBackground,
                                                    gen_img,
                                                ));
                                            }
                                        }
                                        if ui.small_button("Delete").clicked() {
                                            let _ = std::fs::remove_file(&img.path);
                                            let _ = std::fs::remove_file(&img.metadata_path);
                                            needs_refresh = true;
                                        }
                                    });
                                });
                            }
                        });
                    });
                }
            });

        if needs_refresh {
            self.load_from_dir(output_dir, ctx);
        }
        if !keep_open {
            self.open = false;
        }

        result
    }
}

impl Default for ImageGenDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for ImageGallery {
    fn default() -> Self {
        Self::new()
    }
}

impl Default for crate::image_gen::ImageMetadata {
    fn default() -> Self {
        Self {
            prompt: String::new(),
            negative_prompt: String::new(),
            params: GenerationParams::default(),
            model: String::new(),
            timestamp: chrono::Utc::now(),
            provider: String::new(),
            generation_id: String::new(),
        }
    }
}
