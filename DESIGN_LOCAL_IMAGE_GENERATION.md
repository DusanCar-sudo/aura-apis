# Local Image Generation Design for AURA APIS

## Overview

This design adds local AI image generation capabilities to aura-app, allowing users to generate background images for panes and the workspace using local models (Stable Diffusion via ComfyUI, Automatic1111, or direct inference).

The feature follows the existing Observer pattern: a configurable provider system with presets for local endpoints, secure API key storage, and background processing.

---

## Architecture

### New Crate: `aura-image` (or integrate into `aura-app`)

```
crates/
├── aura-app/
│   ├── src/
│   │   ├── image_gen.rs        # New: generation logic
│   │   ├── image_gen_ui.rs     # New: UI components
│   │   └── main.rs             # Integration
│   └── Cargo.toml              # Add: reqwest, tokio, serde_json
```

Or alternatively, a separate crate `aura-image` for reusability.

---

## Provider System (Mirroring Observer)

### Presets

```rust
pub struct ImageGenPreset {
    pub name: &'static str,
    pub api_type: ImageApiType,
    pub endpoint: &'static str,
    pub default_model: &'static str,
    pub supports: ImageCapabilities,
}

pub enum ImageApiType {
    ComfyUI,           // WebSocket + HTTP
    Automatic1111,     // HTTP API
    Kandinsky,         // HTTP API (local)
    CustomOpenAI,      // OpenAI-compatible image endpoint
}

pub struct ImageCapabilities {
    pub txt2img: bool,
    pub img2img: bool,
    pub inpainting: bool,
    pub controlnet: bool,
    pub upscale: bool,
    pub batch: bool,
}

pub const IMAGE_GEN_PRESETS: [ImageGenPreset; 5] = [
    ImageGenPreset {
        name: "ComfyUI",
        api_type: ImageApiType::ComfyUI,
        endpoint: "http://localhost:8188",
        default_model: "sd_xl_base_1.0.safetensors",
        supports: ImageCapabilities { txt2img: true, img2img: true, inpainting: true, controlnet: true, upscale: true, batch: true },
    },
    ImageGenPreset {
        name: "Automatic1111",
        api_type: ImageApiType::Automatic1111,
        endpoint: "http://localhost:7860",
        default_model: "v1-5-pruned.ckpt",
        supports: ImageCapabilities { txt2img: true, img2img: true, inpainting: true, controlnet: true, upscale: true, batch: true },
    },
    ImageGenPreset {
        name: "Kandinsky (local)",
        api_type: ImageApiType::Kandinsky,
        endpoint: "http://localhost:8000",
        default_model: "kandinsky-2.2",
        supports: ImageCapabilities { txt2img: true, img2img: true, inpainting: false, controlnet: false, upscale: false, batch: false },
    },
    ImageGenPreset {
        name: "Custom OpenAI-compatible",
        api_type: ImageApiType::CustomOpenAI,
        endpoint: "http://localhost:8000/v1",
        default_model: "stable-diffusion",
        supports: ImageCapabilities { txt2img: true, img2img: false, inpainting: false, controlnet: false, upscale: false, batch: false },
    },
    ImageGenPreset {
        name: "Direct (diffusers-rs)",
        api_type: ImageApiType::Direct,
        endpoint: "",
        default_model: "stabilityai/stable-diffusion-xl-base-1.0",
        supports: ImageCapabilities { txt2img: true, img2img: true, inpainting: true, controlnet: false, upscale: false, batch: false },
    },
];
```

### Configuration

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageGenConfig {
    pub enabled: bool,
    pub provider: String,           // Preset name or "Custom"
    pub endpoint: String,
    pub model: String,
    pub api_key: String,            // Optional, for authenticated endpoints
    pub default_params: GenerationParams,
    pub output_dir: Option<PathBuf>, // Where to save generated images
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenerationParams {
    pub width: u32,
    pub height: u32,
    pub steps: u32,
    pub cfg_scale: f32,
    pub sampler: String,
    pub scheduler: String,
    pub seed: i64,                  // -1 = random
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
            negative_prompt: "low quality, blurry, distorted, ugly, bad anatomy".to_owned(),
        }
    }
}
```

---

## Generation Pipeline

### Request Flow

```
User Action → ImageGenRequest → Background Task → Provider Adapter → Local Model
                                                              ↓
Generated Image ← Save to Output Dir ← Process Response ← Provider Adapter
                                                              ↓
                                              Update UI (texture + path)
```

### Provider Adapters

Each API type has an adapter implementing:

```rust
trait ImageGenProvider: Send + Sync {
    fn generate(&self, request: &GenerationRequest) -> Result<Vec<GeneratedImage>, String>;
    fn get_models(&self) -> Result<Vec<String>, String>;
    fn get_samplers(&self) -> Result<Vec<String>, String>;
    fn interrupt(&self) -> Result<(), String>;
    fn progress(&self) -> Option<GenerationProgress>;
}

struct GenerationRequest {
    prompt: String,
    negative_prompt: String,
    params: GenerationParams,
    init_image: Option<PathBuf>,      // For img2img
    mask_image: Option<PathBuf>,      // For inpainting
    controlnet_inputs: Vec<ControlNetInput>,
}

struct GeneratedImage {
    data: Vec<u8>,           // PNG bytes
    metadata: ImageMetadata,
    seed: u64,
}

struct ImageMetadata {
    prompt: String,
    negative_prompt: String,
    params: GenerationParams,
    model: String,
    timestamp: DateTime<Utc>,
}
```

---

## UI Integration

### New Menu: "Generate → Image"

Located in the pane menu and workspace menu:

```
┌─────────────────────────────────────┐
│ Generate Image                      │
├─────────────────────────────────────┤
│ Prompt: [________________________]  │
│ Negative: [________________________]│
│                                     │
│ Preset: [ComfyUI          ▼]        │
│ Model:  [sd_xl_base_1.0   ▼]        │
│                                     │
│ ┌─ Advanced ─────────────────────┐  │
│ │ Steps:     [20]  CFG: [7.0]    │  │
│ │ Sampler:   [euler_a ▼]         │  │
│ │ Scheduler: [karras  ▼]         │  │
│ │ Size:      [1024] x [1024]     │  │
│ │ Batch:     [1]   Seed: [-1]    │  │
│ └────────────────────────────────┘  │
│                                     │
│ [Generate]  [Interrupt]  [Close]    │
└─────────────────────────────────────┘
```

### Quick Actions (Right-click pane / workspace)

- "Generate Background" → Opens dialog with pane/workspace dimensions pre-filled
- "Re-generate" → Uses last prompt + params
- "Variations" → Generates 4 variations with different seeds

### Gallery / History

Side panel showing recent generations:
- Thumbnail preview
- Prompt + params on hover
- Click to apply as pane/workspace background
- Right-click: Save As, Copy Path, Delete, Re-use Prompt

---

## Background Processing

Using the same pattern as Observer:

```rust
pub struct ImageGenerator {
    config: ImageGenConfig,
    provider: Box<dyn ImageGenProvider>,
    pending: HashMap<u64, GenerationTask>,
    results: mpsc::Receiver<GenerationResult>,
    sender: mpsc::Sender<GenerationResult>,
}

struct GenerationTask {
    id: u64,
    request: GenerationRequest,
    target: GenerationTarget,  // PaneBackground, WorkspaceBackground, Gallery
    pane_id: Option<usize>,
    started: Instant,
}

enum GenerationTarget {
    PaneBackground(usize),
    WorkspaceBackground,
    Gallery,
}

enum GenerationResult {
    Progress(u64, GenerationProgress),
    Complete(u64, Vec<GeneratedImage>),
    Error(u64, String),
}
```

### Progress Reporting

For ComfyUI/Automatic1111: WebSocket or polling for progress
For Direct: Callback from diffusers-rs

UI shows:
- Progress bar in generation dialog
- Toast notification on completion
- Gallery updates live

---

## Applying Generated Images

### As Pane Background

```rust
// In Pane struct
background_image: Option<PaneImage>,
background_source: BackgroundSource,

enum BackgroundSource {
    File(PathBuf),
    Generated { prompt: String, seed: u64, timestamp: DateTime<Utc> },
}
```

When generation completes for `PaneBackground(pane_id)`:
1. Save image to output dir: `aura-apis/generated/{pane_id}_{timestamp}_{seed}.png`
2. Load as `PaneImage` texture
3. Set `pane.background_image` and `pane.background_source`
4. Persist in pane settings (workspace config)

### As Workspace Wallpaper

Similar flow, applies to `self.wallpaper.image`

---

## Persistence

### Workspace Config (per-pane)

```toml
# ~/.config/aura-apis/workspace.toml
[[panes]]
id = 1
background_image = "generated/pane_1_20250115_143022_12345.png"
background_opacity = 0.3
background_source = { type = "Generated", prompt = "cyberpunk terminal aesthetic", seed = 12345 }
```

### Generation History

```toml
# ~/.local/state/aura-apis/generation_history.toml
[[generations]]
id = "20250115_143022_12345"
timestamp = "2025-01-15T14:30:22Z"
prompt = "cyberpunk terminal aesthetic, neon lights, dark atmosphere"
negative_prompt = "low quality, blurry"
model = "sd_xl_base_1.0.safetensors"
params = { width = 1024, height = 1024, steps = 20, cfg_scale = 7.0, sampler = "euler_a", scheduler = "karras", seed = 12345 }
file = "generated/20250115_143022_12345.png"
target = "PaneBackground"
pane_id = 1
```

---

## Security

- API keys stored in config with `0o600` permissions (like Observer)
- No telemetry; all requests local unless user configures remote endpoint
- Generated images stored locally only
- No prompt logging unless user enables debug logging

---

## Dependencies

Add to `aura-app/Cargo.toml`:

```toml
[dependencies]
reqwest = { version = "0.12", features = ["json", "websocket", "rustls-tls"] }
tokio = { version = "1", features = ["rt-multi-thread", "time", "sync"] }
serde_json = "1"
uuid = { version = "1", features = ["v4", "serde"] }
chrono = { version = "0.4", features = ["serde"] }
image = { version = "0.25", features = ["png", "jpeg", "webp"] }  # Already present
```

Optional (for direct inference):
```toml
# Only if building with direct support
[target.'cfg(feature = "direct-inference")'.dependencies]
candle-core = "0.8"
candle-nn = "0.8"
candle-transformers = "0.8"
tokenizers = "0.19"
hf-hub = "0.4"
```

---

## Phased Implementation

### Phase 1: ComfyUI + Automatic1111 Support
- Provider adapters for both
- Basic UI dialog
- Generate → Apply to pane/workspace
- Gallery/history

### Phase 2: Direct Inference (candle-rs)
- Optional feature flag
- Model download/cache management
- Progress callbacks

### Phase 3: Advanced Features
- ControlNet support (ComfyUI)
- Inpainting/Outpainting
- Batch generation with grid preview
- Prompt templates/presets
- LoRA management

### Phase 4: Integration
- "Generate from terminal output" (Observer + ImageGen)
- Agent-aware prompts (coding context → diagram generation)
- Workspace theme generation (full color palette from image)

---

## Example: ComfyUI Adapter

```rust
pub struct ComfyUIProvider {
    client: reqwest::Client,
    base_url: String,
    ws_url: String,
}

impl ComfyUIProvider {
    pub fn new(endpoint: &str) -> Self {
        let base = endpoint.trim_end_matches('/');
        let ws = base.replace("http", "ws") + "/ws";
        Self {
            client: reqwest::Client::new(),
            base_url: base.to_owned(),
            ws_url: ws,
        }
    }

    fn build_workflow(&self, request: &GenerationRequest) -> serde_json::Value {
        // Build ComfyUI workflow JSON
        // Uses KSampler, CLIPTextEncode, VAEEncode, SaveImage nodes
        json!({
            "3": { "class_type": "KSampler", "inputs": { ... } },
            "4": { "class_type": "CLIPTextEncode", "inputs": { "text": request.prompt, ... } },
            "5": { "class_type": "CLIPTextEncode", "inputs": { "text": request.negative_prompt, ... } },
            "6": { "class_type": "VAEEncode", "inputs": { ... } },
            "8": { "class_type": "SaveImage", "inputs": { "filename_prefix": "aura", ... } },
        })
    }
}

impl ImageGenProvider for ComfyUIProvider {
    fn generate(&self, request: &GenerationRequest) -> Result<Vec<GeneratedImage>, String> {
        let workflow = self.build_workflow(request);
        let prompt_id = self.queue_prompt(workflow)?;
        self.wait_for_completion(prompt_id)?;
        self.fetch_results(prompt_id)
    }

    fn get_models(&self) -> Result<Vec<String>, String> {
        let resp = self.client.get(format!("{}/object_info/CheckpointLoaderSimple", self.base_url))
            .send().map_err(|e| e.to_string())?
            .json::<serde_json::Value>().map_err(|e| e.to_string())?;
        // Extract model list from response
        Ok(vec![])
    }

    fn interrupt(&self) -> Result<(), String> {
        self.client.post(format!("{}/interrupt", self.base_url))
            .send().map_err(|e| e.to_string())?;
        Ok(())
    }
}
```

---

## User Experience Flow

1. **User right-clicks pane** → "Generate Background"
2. **Dialog opens** with pane dimensions pre-filled
3. **User types prompt** → "futuristic terminal, neon cyan on dark, subtle grid lines"
4. **User clicks Generate** → Progress bar appears
5. **Generation completes** → Toast: "Generated 1 image (seed: 12345)"
6. **Image applied** → Pane background updates instantly
7. **History updated** → Available in Gallery for reuse

---

## Configuration File Location

```
$XDG_CONFIG_HOME/aura-apis/image_gen.toml     # Config (with API key, 0o600)
$XDG_STATE_HOME/aura-apis/generation_history.toml  # History
$XDG_DATA_HOME/aura-apis/generated/           # Generated images
```

---

## Testing Strategy

- Unit tests for each provider adapter (mock HTTP)
- Integration test with local ComfyUI (marked `ignore` by default)
- UI tests for dialog interactions
- Property tests for parameter validation

---

## Future: Prompt Enhancement via Observer

```
Terminal Output → Observer (local LLM) → Enhanced Prompt → ImageGen
```

Example: User is debugging Rust code → Observer summarizes "fixing borrow checker error in async handler" → ImageGen creates "rustacean debugging code, magical syntax highlighting, ethereal blue glow"