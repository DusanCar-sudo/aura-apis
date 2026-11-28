//! Local image generation for AURA APIS
//! Supports ComfyUI, Automatic1111, and OpenAI-compatible endpoints

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    mpsc::{self, Receiver, Sender},
    Arc,
};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use image::ImageFormat;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// API types supported
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageApiType {
    ComfyUI,
    Automatic1111,
    Kandinsky,
    CustomOpenAI,
}

/// Capabilities of each provider
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageCapabilities {
    pub txt2img: bool,
    pub img2img: bool,
    pub inpainting: bool,
    pub controlnet: bool,
    pub upscale: bool,
    pub batch: bool,
}

/// Preset for a known provider
#[derive(Clone, Debug)]
pub struct ImageGenPreset {
    pub name: &'static str,
    pub api_type: ImageApiType,
    pub endpoint: &'static str,
    pub default_model: &'static str,
    pub supports: ImageCapabilities,
}

/// Available presets
pub const IMAGE_GEN_PRESETS: [ImageGenPreset; 4] = [
    ImageGenPreset {
        name: "ComfyUI",
        api_type: ImageApiType::ComfyUI,
        endpoint: "http://localhost:8188",
        default_model: "sd_xl_base_1.0.safetensors",
        supports: ImageCapabilities {
            txt2img: true,
            img2img: true,
            inpainting: true,
            controlnet: true,
            upscale: true,
            batch: true,
        },
    },
    ImageGenPreset {
        name: "Automatic1111",
        api_type: ImageApiType::Automatic1111,
        endpoint: "http://localhost:7860",
        default_model: "v1-5-pruned.ckpt",
        supports: ImageCapabilities {
            txt2img: true,
            img2img: true,
            inpainting: true,
            controlnet: true,
            upscale: true,
            batch: true,
        },
    },
    ImageGenPreset {
        name: "Kandinsky (local)",
        api_type: ImageApiType::Kandinsky,
        endpoint: "http://localhost:8000",
        default_model: "kandinsky-2.2",
        supports: ImageCapabilities {
            txt2img: true,
            img2img: true,
            inpainting: false,
            controlnet: false,
            upscale: false,
            batch: false,
        },
    },
    ImageGenPreset {
        name: "Custom OpenAI-compatible",
        api_type: ImageApiType::CustomOpenAI,
        endpoint: "http://localhost:8000/v1",
        default_model: "stable-diffusion",
        supports: ImageCapabilities {
            txt2img: true,
            img2img: false,
            inpainting: false,
            controlnet: false,
            upscale: false,
            batch: false,
        },
    },
];

/// Generation parameters
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenerationParams {
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg_scale: f32,
    pub sampler: String,
    pub scheduler: String,
    pub seed: i64,
    pub batch_size: u32,
    pub negative_prompt: String,
}

impl Default for GenerationParams {
    fn default() -> Self {
        Self {
            width: 1024,
            height: 1024,
            steps: 20,
            cfg_scale: 7.0,
            sampler: "euler_a".to_owned(),
            scheduler: "karras".to_owned(),
            seed: -1,
            batch_size: 1,
            negative_prompt: "low quality, blurry, distorted, ugly, bad anatomy, watermark, text".to_owned(),
        }
    }
}

/// Configuration for image generation
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageGenConfig {
    pub enabled: bool,
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub api_key: String,
    pub default_params: GenerationParams,
    pub output_dir: Option<PathBuf>,
}

impl Default for ImageGenConfig {
    fn default() -> Self {
        let preset = &IMAGE_GEN_PRESETS[0];
        Self {
            enabled: false,
            provider: preset.name.to_owned(),
            endpoint: preset.endpoint.to_owned(),
            model: preset.default_model.to_owned(),
            api_key: String::new(),
            default_params: GenerationParams::default(),
            output_dir: None,
        }
    }
}

impl ImageGenConfig {
    pub fn config_path() -> Option<PathBuf> {
        crate::keybindings::config_dir().map(|dir| dir.join("image_gen.toml"))
    }

    pub fn load() -> Self {
        if let Some(path) = Self::config_path() {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(config) = toml::from_str(&text) {
                    return config;
                }
            }
        }
        Self::default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        if let Some(path) = Self::config_path() {
            let text = toml::to_string_pretty(self)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            std::io::Write::write_all(&mut options.open(path)?, text.as_bytes())
        } else {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "No config directory"))
        }
    }
}

/// Generation request
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenerationRequest {
    pub prompt: String,
    pub negative_prompt: String,
    pub params: GenerationParams,
    pub init_image: Option<PathBuf>,
    pub mask_image: Option<PathBuf>,
    pub model: String,
}

/// Generated image with metadata
#[derive(Clone, Debug)]
pub struct GeneratedImage {
    pub data: Vec<u8>,
    pub metadata: ImageMetadata,
    pub seed: u64,
}

/// Metadata embedded in generated images
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImageMetadata {
    pub prompt: String,
    pub negative_prompt: String,
    pub params: GenerationParams,
    pub model: String,
    pub timestamp: DateTime<Utc>,
    pub provider: String,
    pub generation_id: String,
}

/// Progress information
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenerationProgress {
    pub step: u32,
    pub total_steps: u32,
    pub preview: Option<Vec<u8>>, // PNG bytes for preview
}

/// Target for generated image
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GenerationTarget {
    PaneBackground(usize),
    WorkspaceBackground,
    Gallery,
}

/// Task for background generation
#[derive(Clone, Debug)]
pub struct GenerationTask {
    pub id: u64,
    pub request: GenerationRequest,
    pub target: GenerationTarget,
    pub started: Instant,
}

/// Result from generation
#[derive(Clone, Debug)]
pub enum GenerationResult {
    Progress(u64, GenerationProgress),
    Complete(u64, Vec<GeneratedImage>),
    Error(u64, String),
}

/// Trait for image generation providers
pub trait ImageGenProvider: Send + Sync {
    fn generate(&self, request: &GenerationRequest) -> Result<Vec<GeneratedImage>, String>;
    fn get_models(&self) -> Result<Vec<String>, String>;
    fn get_samplers(&self) -> Result<Vec<String>, String>;
    fn interrupt(&self) -> Result<(), String>;
    fn supports(&self) -> ImageCapabilities;
}

/// Main image generator managing background tasks
pub struct ImageGenerator {
    pub config: ImageGenConfig,
    provider: Arc<dyn ImageGenProvider>,
    pending: HashMap<u64, GenerationTask>,
    sender: Sender<GenerationResult>,
    receiver: Receiver<GenerationResult>,
    next_id: u64,
}

impl ImageGenerator {
    pub fn new(config: ImageGenConfig) -> Self {
        let provider = create_provider(&config);
        let (sender, receiver) = mpsc::channel();
        Self {
            config,
            provider,
            pending: HashMap::new(),
            sender,
            receiver,
            next_id: 0,
        }
    }

    pub fn provider(&self) -> Arc<dyn ImageGenProvider> {
        Arc::clone(&self.provider)
    }

    pub fn update_config(&mut self, config: ImageGenConfig) {
        if config.provider != self.config.provider || config.endpoint != self.config.endpoint {
            self.provider = create_provider(&config);
        }
        self.config = config;
    }

    pub fn generate(&mut self, request: GenerationRequest, target: GenerationTarget) -> u64 {
        let id = self.next_id;
        self.next_id += 1;

        let task = GenerationTask {
            id,
            request,
            target,
            started: Instant::now(),
        };
        self.pending.insert(id, task.clone());

        let provider = Arc::clone(&self.provider);
        let sender = self.sender.clone();

        std::thread::spawn(move || {
            match provider.generate(&task.request) {
                Ok(images) => {
                    let _ = sender.send(GenerationResult::Complete(id, images));
                }
                Err(e) => {
                    let _ = sender.send(GenerationResult::Error(id, e));
                }
            }
        });

        id
    }

    pub fn interrupt(&self) -> Result<(), String> {
        self.provider.interrupt()
    }

    pub fn poll(&mut self) -> Vec<GenerationResult> {
        let mut results = Vec::new();
        while let Ok(result) = self.receiver.try_recv() {
            match &result {
                GenerationResult::Complete(id, _) | GenerationResult::Error(id, _) => {
                    self.pending.remove(id);
                }
                GenerationResult::Progress(_id, _) => {}
            }
            results.push(result);
        }
        results
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub fn get_provider_name(&self) -> &str {
        &self.config.provider
    }

    pub fn get_model(&self) -> &str {
        &self.config.model
    }

    pub fn get_capabilities(&self) -> ImageCapabilities {
        self.provider.supports()
    }
}

fn create_provider(config: &ImageGenConfig) -> Arc<dyn ImageGenProvider> {
    let preset = IMAGE_GEN_PRESETS
        .iter()
        .find(|p| p.name == config.provider)
        .unwrap_or(&IMAGE_GEN_PRESETS[0]);

    match preset.api_type {
        ImageApiType::ComfyUI => Arc::new(ComfyUIProvider::new(&config.endpoint)),
        ImageApiType::Automatic1111 => Arc::new(Automatic1111Provider::new(&config.endpoint, &config.api_key)),
        ImageApiType::Kandinsky => Arc::new(KandinskyProvider::new(&config.endpoint)),
        ImageApiType::CustomOpenAI => Arc::new(OpenAICompatibleProvider::new(&config.endpoint, &config.api_key)),
    }
}

/// ComfyUI provider implementation
pub struct ComfyUIProvider {
    client: reqwest::blocking::Client,
    base_url: String,
}

impl ComfyUIProvider {
    pub fn new(endpoint: &str) -> Self {
        Self {
            client: reqwest::blocking::Client::new(),
            base_url: endpoint.trim_end_matches('/').to_owned(),
        }
    }

    fn build_workflow(&self, request: &GenerationRequest) -> serde_json::Value {
        let seed = if request.params.seed >= 0 {
            request.params.seed as u64
        } else {
            rand::random::<u64>()
        };

        serde_json::json!({
            "3": {
                "class_type": "KSampler",
                "inputs": {
                    "seed": seed,
                    "steps": request.params.steps,
                    "cfg": request.params.cfg_scale,
                    "sampler_name": request.params.sampler,
                    "scheduler": request.params.scheduler,
                    "denoise": 1.0,
                    "model": ["4", 0],
                    "positive": ["6", 0],
                    "negative": ["7", 0],
                    "latent_image": ["5", 0]
                }
            },
            "4": {
                "class_type": "CheckpointLoaderSimple",
                "inputs": {
                    "ckpt_name": request.model
                }
            },
            "5": {
                "class_type": "EmptyLatentImage",
                "inputs": {
                    "width": request.params.width,
                    "height": request.params.height,
                    "batch_size": request.params.batch_size
                }
            },
            "6": {
                "class_type": "CLIPTextEncode",
                "inputs": {
                    "text": request.prompt,
                    "clip": ["4", 1]
                }
            },
            "7": {
                "class_type": "CLIPTextEncode",
                "inputs": {
                    "text": request.negative_prompt,
                    "clip": ["4", 1]
                }
            },
            "8": {
                "class_type": "VAEDecode",
                "inputs": {
                    "samples": ["3", 0],
                    "vae": ["4", 2]
                }
            },
            "9": {
                "class_type": "SaveImage",
                "inputs": {
                    "filename_prefix": "aura",
                    "images": ["8", 0]
                }
            }
        })
    }

    fn queue_prompt(&self, workflow: serde_json::Value) -> Result<String, String> {
        let resp = self.client
            .post(format!("{}/prompt", self.base_url))
            .json(&serde_json::json!({ "prompt": workflow }))
            .send()
            .map_err(|e| e.to_string())?;

        let value: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        value["prompt_id"].as_str()
            .map(|s| s.to_owned())
            .ok_or_else(|| "No prompt_id in response".to_owned())
    }

    fn wait_for_completion(&self, prompt_id: &str) -> Result<(), String> {
        // Poll for completion
        for _ in 0..300 { // 5 minutes max
            std::thread::sleep(Duration::from_secs(1));
            let resp = self.client
                .get(format!("{}/history/{}", self.base_url, prompt_id))
                .send()
                .map_err(|e| e.to_string())?;

            let value: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
            if value.get(prompt_id).is_some() {
                return Ok(());
            }
        }
        Err("Generation timed out".to_owned())
    }

    fn fetch_results(&self, prompt_id: &str) -> Result<Vec<GeneratedImage>, String> {
        let resp = self.client
            .get(format!("{}/history/{}", self.base_url, prompt_id))
            .send()
            .map_err(|e| e.to_string())?;

        let value: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        let history = &value[prompt_id];

        let mut images = Vec::new();
        if let Some(outputs) = history["outputs"].as_object() {
            for (_, node_output) in outputs {
                if let Some(imgs) = node_output["images"].as_array() {
                    for img in imgs {
                        let filename = img["filename"].as_str().unwrap_or("");
                        let subfolder = img["subfolder"].as_str().unwrap_or("");
                        let path = if subfolder.is_empty() {
                            format!("{}/output/{}", self.base_url, filename)
                        } else {
                            format!("{}/output/{}/{}", self.base_url, subfolder, filename)
                        };

                        let img_resp = self.client.get(&path).send().map_err(|e| e.to_string())?;
                        let data = img_resp.bytes().map_err(|e| e.to_string())?;

                        images.push(GeneratedImage {
                            data: data.to_vec(),
                            metadata: ImageMetadata {
                                prompt: String::new(), // Would be filled from request
                                negative_prompt: String::new(),
                                params: GenerationParams::default(),
                                model: String::new(),
                                timestamp: Utc::now(),
                                provider: "ComfyUI".to_owned(),
                                generation_id: prompt_id.to_owned(),
                            },
                            seed: 0,
                        });
                    }
                }
            }
        }
        Ok(images)
    }
}

impl ImageGenProvider for ComfyUIProvider {
    fn generate(&self, request: &GenerationRequest) -> Result<Vec<GeneratedImage>, String> {
        let workflow = self.build_workflow(request);
        let prompt_id = self.queue_prompt(workflow)?;
        self.wait_for_completion(&prompt_id)?;
        self.fetch_results(&prompt_id)
    }

    fn get_models(&self) -> Result<Vec<String>, String> {
        let resp = self.client
            .get(format!("{}/object_info/CheckpointLoaderSimple", self.base_url))
            .send()
            .map_err(|e| e.to_string())?;
        let value: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        Ok(value["CheckpointLoaderSimple"]["input"]["required"]["ckpt_name"][0]
            .as_array()
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(|s| s.to_owned())).collect())
            .unwrap_or_default())
    }

    fn get_samplers(&self) -> Result<Vec<String>, String> {
        let resp = self.client
            .get(format!("{}/object_info/KSampler", self.base_url))
            .send()
            .map_err(|e| e.to_string())?;
        let value: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        Ok(value["KSampler"]["input"]["required"]["sampler_name"][0]
            .as_array()
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(|s| s.to_owned())).collect())
            .unwrap_or_default())
    }

    fn interrupt(&self) -> Result<(), String> {
        self.client
            .post(format!("{}/interrupt", self.base_url))
            .send()
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn supports(&self) -> ImageCapabilities {
        IMAGE_GEN_PRESETS[0].supports.clone()
    }
}

/// Automatic1111 provider
pub struct Automatic1111Provider {
    client: reqwest::blocking::Client,
    base_url: String,
    api_key: String,
}

impl Automatic1111Provider {
    pub fn new(endpoint: &str, api_key: &str) -> Self {
        Self {
            client: reqwest::blocking::Client::new(),
            base_url: endpoint.trim_end_matches('/').to_owned(),
            api_key: api_key.to_owned(),
        }
    }

    fn build_request(&self, request: &GenerationRequest, endpoint: &str) -> reqwest::blocking::RequestBuilder {
        let seed = if request.params.seed >= 0 {
            request.params.seed as i64
        } else {
            -1
        };

        let mut req = self.client.post(format!("{}/{}", self.base_url, endpoint))
            .json(&serde_json::json!({
                "prompt": request.prompt,
                "negative_prompt": request.negative_prompt,
                "steps": request.params.steps,
                "cfg_scale": request.params.cfg_scale,
                "sampler_name": request.params.sampler,
                "scheduler": request.params.scheduler,
                "width": request.params.width,
                "height": request.params.height,
                "batch_size": request.params.batch_size,
                "seed": seed,
                "override_settings": {
                    "sd_model_checkpoint": request.model
                }
            }));

        if !self.api_key.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.api_key));
        }
        req
    }
}

impl ImageGenProvider for Automatic1111Provider {
    fn generate(&self, request: &GenerationRequest) -> Result<Vec<GeneratedImage>, String> {
        let req = self.build_request(request, "sdapi/v1/txt2img");
        let resp = req.send().map_err(|e| e.to_string())?;
        let value: serde_json::Value = resp.json().map_err(|e| e.to_string())?;

        let mut images = Vec::new();
        if let Some(img_array) = value["images"].as_array() {
            for (i, img_b64) in img_array.iter().enumerate() {
                if let Some(b64_str) = img_b64.as_str() {
                    let data = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64_str)
                        .map_err(|e| e.to_string())?;
                    images.push(GeneratedImage {
                        data,
                        metadata: ImageMetadata {
                            prompt: request.prompt.clone(),
                            negative_prompt: request.negative_prompt.clone(),
                            params: request.params.clone(),
                            model: request.model.clone(),
                            timestamp: Utc::now(),
                            provider: "Automatic1111".to_owned(),
                            generation_id: Uuid::new_v4().to_string(),
                        },
                        seed: value["info"]["seed"].as_i64().unwrap_or(0) as u64 + i as u64,
                    });
                }
            }
        }
        Ok(images)
    }

    fn get_models(&self) -> Result<Vec<String>, String> {
        let mut req = self.client.get(format!("{}/sdapi/v1/sd-models", self.base_url));
        if !self.api_key.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.api_key));
        }
        let resp = req.send().map_err(|e| e.to_string())?;
        let value: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        Ok(value.as_array()
            .map(|arr| arr.iter().filter_map(|v| v["title"].as_str().map(|s| s.to_owned())).collect())
            .unwrap_or_default())
    }

    fn get_samplers(&self) -> Result<Vec<String>, String> {
        let mut req = self.client.get(format!("{}/sdapi/v1/samplers", self.base_url));
        if !self.api_key.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.api_key));
        }
        let resp = req.send().map_err(|e| e.to_string())?;
        let value: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        Ok(value.as_array()
            .map(|arr| arr.iter().filter_map(|v| v["name"].as_str().map(|s| s.to_owned())).collect())
            .unwrap_or_default())
    }

    fn interrupt(&self) -> Result<(), String> {
        let mut req = self.client.post(format!("{}/sdapi/v1/interrupt", self.base_url));
        if !self.api_key.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.api_key));
        }
        req.send().map_err(|e| e.to_string())?;
        Ok(())
    }

    fn supports(&self) -> ImageCapabilities {
        IMAGE_GEN_PRESETS[1].supports.clone()
    }
}

/// Kandinsky local provider
pub struct KandinskyProvider {
    client: reqwest::blocking::Client,
    base_url: String,
}

impl KandinskyProvider {
    pub fn new(endpoint: &str) -> Self {
        Self {
            client: reqwest::blocking::Client::new(),
            base_url: endpoint.trim_end_matches('/').to_owned(),
        }
    }
}

impl ImageGenProvider for KandinskyProvider {
    fn generate(&self, request: &GenerationRequest) -> Result<Vec<GeneratedImage>, String> {
        let resp = self.client
            .post(format!("{}/generate", self.base_url))
            .json(&serde_json::json!({
                "prompt": request.prompt,
                "negative_prompt": request.negative_prompt,
                "width": request.params.width,
                "height": request.params.height,
                "num_inference_steps": request.params.steps,
                "guidance_scale": request.params.cfg_scale,
            }))
            .send()
            .map_err(|e| e.to_string())?;

        let value: serde_json::Value = resp.json().map_err(|e| e.to_string())?;
        let mut images = Vec::new();

        if let Some(img_array) = value["images"].as_array() {
            for img_b64 in img_array {
                if let Some(b64_str) = img_b64.as_str() {
                    let data = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64_str)
                        .map_err(|e| e.to_string())?;
                    images.push(GeneratedImage {
                        data,
                        metadata: ImageMetadata {
                            prompt: request.prompt.clone(),
                            negative_prompt: request.negative_prompt.clone(),
                            params: request.params.clone(),
                            model: request.model.clone(),
                            timestamp: Utc::now(),
                            provider: "Kandinsky".to_owned(),
                            generation_id: Uuid::new_v4().to_string(),
                        },
                        seed: 0,
                    });
                }
            }
        }
        Ok(images)
    }

    fn get_models(&self) -> Result<Vec<String>, String> {
        Ok(vec!["kandinsky-2.2".to_owned(), "kandinsky-3.0".to_owned()])
    }

    fn get_samplers(&self) -> Result<Vec<String>, String> {
        Ok(vec!["ddim".to_owned(), "pndm".to_owned()])
    }

    fn interrupt(&self) -> Result<(), String> {
        Ok(()) // Not supported
    }

    fn supports(&self) -> ImageCapabilities {
        IMAGE_GEN_PRESETS[2].supports.clone()
    }
}

/// OpenAI-compatible provider
pub struct OpenAICompatibleProvider {
    client: reqwest::blocking::Client,
    base_url: String,
    api_key: String,
}

impl OpenAICompatibleProvider {
    pub fn new(endpoint: &str, api_key: &str) -> Self {
        Self {
            client: reqwest::blocking::Client::new(),
            base_url: endpoint.trim_end_matches('/').to_owned(),
            api_key: api_key.to_owned(),
        }
    }
}

impl ImageGenProvider for OpenAICompatibleProvider {
    fn generate(&self, request: &GenerationRequest) -> Result<Vec<GeneratedImage>, String> {
        let mut req = self.client
            .post(format!("{}/images/generations", self.base_url))
            .json(&serde_json::json!({
                "model": request.model,
                "prompt": request.prompt,
                "n": request.params.batch_size,
                "size": format!("{}x{}", request.params.width, request.params.height),
                "response_format": "b64_json",
            }));

        if !self.api_key.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.api_key));
        }

        let resp = req.send().map_err(|e| e.to_string())?;
        let value: serde_json::Value = resp.json().map_err(|e| e.to_string())?;

        let mut images = Vec::new();
        if let Some(data_array) = value["data"].as_array() {
            for item in data_array {
                if let Some(b64_str) = item["b64_json"].as_str() {
                    let data = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64_str)
                        .map_err(|e| e.to_string())?;
                    images.push(GeneratedImage {
                        data,
                        metadata: ImageMetadata {
                            prompt: request.prompt.clone(),
                            negative_prompt: request.negative_prompt.clone(),
                            params: request.params.clone(),
                            model: request.model.clone(),
                            timestamp: Utc::now(),
                            provider: "OpenAI-compatible".to_owned(),
                            generation_id: Uuid::new_v4().to_string(),
                        },
                        seed: 0,
                    });
                }
            }
        }
        Ok(images)
    }

    fn get_models(&self) -> Result<Vec<String>, String> {
        Ok(vec!["stable-diffusion".to_owned(), "sdxl".to_owned()])
    }

    fn get_samplers(&self) -> Result<Vec<String>, String> {
        Ok(vec!["default".to_owned()])
    }

    fn interrupt(&self) -> Result<(), String> {
        Ok(())
    }

    fn supports(&self) -> ImageCapabilities {
        IMAGE_GEN_PRESETS[3].supports.clone()
    }
}

/// Save generated image to disk with metadata
pub fn save_generated_image(
    image: &GeneratedImage,
    output_dir: &Path,
    prefix: &str,
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(output_dir)?;

    let timestamp = image.metadata.timestamp.format("%Y%m%d_%H%M%S");
    let filename = format!("{}_{}_{}.png", prefix, timestamp, image.seed);
    let path = output_dir.join(&filename);

    // Save PNG
    let img = image::load_from_memory(&image.data)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    img.save_with_format(&path, ImageFormat::Png)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;

    // Save metadata as sidecar JSON
    let meta_path = path.with_extension("json");
    let meta_json = serde_json::to_string_pretty(&image.metadata)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(&meta_path, meta_json)?;

    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_params() {
        let params = GenerationParams::default();
        assert_eq!(params.width, 1024);
        assert_eq!(params.height, 1024);
        assert_eq!(params.steps, 20);
        assert!(params.seed < 0);
    }

    #[test]
    fn test_config_default() {
        let config = ImageGenConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.provider, "ComfyUI");
        assert_eq!(config.endpoint, "http://localhost:8188");
    }

    #[test]
    fn test_presets_exist() {
        assert_eq!(IMAGE_GEN_PRESETS.len(), 4);
        assert!(IMAGE_GEN_PRESETS.iter().any(|p| p.name == "ComfyUI"));
        assert!(IMAGE_GEN_PRESETS.iter().any(|p| p.name == "Automatic1111"));
    }
}