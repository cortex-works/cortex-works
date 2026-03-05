use std::{
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use futures_util::StreamExt;
use llama_cpp_2::{
    LlamaBackendDeviceType,
    LogOptions,
    context::params::LlamaContextParams,
    list_llama_ggml_backend_devices,
    llama_backend::LlamaBackend,
    llama_batch::LlamaBatch,
    model::{AddBos, LlamaModel, params::LlamaModelParams},
    sampling::LlamaSampler,
    send_logs_to_tracing,
};
use tokio::io::AsyncWriteExt;
use tracing::{info, warn};

const DEFAULT_MODEL_FILE: &str = "Qwen3-1.7B-Q4_K_M.gguf";
const DEFAULT_MODEL_URL: &str = "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf";

pub struct EmbeddedEngine {
    inner: Arc<Mutex<EngineCore>>,
}

impl Clone for EmbeddedEngine {
    fn clone(&self) -> Self {
        Self { inner: Arc::clone(&self.inner) }
    }
}

struct EngineCore {
    backend: LlamaBackend,
    model: LlamaModel,
    ctx_params: LlamaContextParams,
}

impl EmbeddedEngine {
    pub async fn initialize(model_hint: Option<&str>, repo_hint: Option<&str>) -> Result<Self, String> {
        let model_path = ensure_model_available(model_hint, repo_hint).await?;

        let core = tokio::task::spawn_blocking(move || {
            send_logs_to_tracing(LogOptions::default().with_logs_enabled(false));

            let backend = LlamaBackend::init().map_err(|e| e.to_string())?;
            let (model_params, runtime_mode) = select_model_params_gpu_first();
            info!("embedded engine runtime mode: {runtime_mode}");
            let model = LlamaModel::load_from_file(&backend, &model_path, &model_params)
                .map_err(|e| format!("failed loading GGUF {}: {e}", model_path.display()))?;

            let ctx_params =
                LlamaContextParams::default().with_n_ctx(Some(NonZeroU32::new(4096).unwrap()));

            Ok::<EngineCore, String>(EngineCore {
                backend,
                model,
                ctx_params,
            })
        })
        .await
        .map_err(|e| format!("engine init task join error: {e}"))??;

        Ok(Self {
            inner: Arc::new(Mutex::new(core)),
        })
    }

    pub async fn infer(
        &self,
        system_prompt: &str,
        user_text: &str,
        max_tokens: u32,
    ) -> Result<String, String> {
        let inner = Arc::clone(&self.inner);
        let system_prompt = system_prompt.to_string();
        let user_text = user_text.to_string();

        tokio::task::spawn_blocking(move || {
            let mut guard = inner.lock().map_err(|_| "engine mutex poisoned".to_string())?;
            guard.generate(&system_prompt, &user_text, max_tokens)
        })
        .await
        .map_err(|e| format!("engine inference task join error: {e}"))?
    }
}

fn select_model_params_gpu_first() -> (LlamaModelParams, String) {
    let devices = list_llama_ggml_backend_devices();
    let mut gpu_like = Vec::new();
    let mut cpu_like = Vec::new();

    for d in devices {
        match d.device_type {
            LlamaBackendDeviceType::Gpu
            | LlamaBackendDeviceType::IntegratedGpu
            | LlamaBackendDeviceType::Accelerator => {
                gpu_like.push(format!("{}:{:?}:{}", d.backend, d.device_type, d.name));
            }
            _ => {
                cpu_like.push(format!("{}:{:?}:{}", d.backend, d.device_type, d.name));
            }
        }
    }

    if !gpu_like.is_empty() {
        let mode = format!(
            "gpu-first | selected_gpu_devices={} | fallback_cpu_devices={}",
            gpu_like.join(","),
            cpu_like.join(",")
        );
        return (LlamaModelParams::default().with_n_gpu_layers(999), mode);
    }

    let mode = if cpu_like.is_empty() {
        "cpu-fallback | no backend devices reported".to_string()
    } else {
        format!("cpu-fallback | cpu_devices={}", cpu_like.join(","))
    };
    (LlamaModelParams::default().with_n_gpu_layers(0), mode)
}

impl EngineCore {
    fn generate(
        &mut self,
        system_prompt: &str,
        user_text: &str,
        max_tokens: u32,
    ) -> Result<String, String> {
        // Qwen3 supports "thinking mode" which wraps all reasoning in <think>…</think>.
        // For compression / decompression tasks we want a direct answer without CoT overhead.
        // Prefilling the assistant turn with an empty <think> block tells the model to skip
        // reasoning and output the response immediately.
        let prompt = format!(
            "<|im_start|>system\n{}\n<|im_end|>\n<|im_start|>user\n{}\n<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n",
            system_prompt, user_text
        );

        let mut ctx = self
            .model
            .new_context(&self.backend, self.ctx_params.clone())
            .map_err(|e| e.to_string())?;

        let tokens = self
            .model
            .str_to_token(&prompt, AddBos::Always)
            .map_err(|e| e.to_string())?;

        let mut batch = LlamaBatch::new(tokens.len().max(512), 1);
        let last_index = tokens.len().saturating_sub(1) as i32;

        for (i, token) in (0_i32..).zip(tokens.into_iter()) {
            batch
                .add(token, i, &[0], i == last_index)
                .map_err(|e| e.to_string())?;
        }

        ctx.decode(&mut batch).map_err(|e| e.to_string())?;

        // Greedy decoding — no temperature randomness (top_k=1 equivalent).
        // Matches DeltaNet + MTP architecture of Qwen3: deterministic sampling
        // prevents MTP lookahead from triggering repetition spirals.
        let mut sampler = LlamaSampler::chain_simple([
            LlamaSampler::penalties(64, 1.3, 0.0, 0.0),
            LlamaSampler::greedy(),
        ]);
        let mut decoder = encoding_rs::UTF_8.new_decoder();

        let mut n_cur = batch.n_tokens();
        let mut output = String::new();
        for _ in 0..max_tokens {
            let token = sampler.sample(&ctx, batch.n_tokens() - 1);
            sampler.accept(token);

            if self.model.is_eog_token(token) {
                break;
            }

            let piece = self
                .model
                .token_to_piece(token, &mut decoder, true, None)
                .map_err(|e| e.to_string())?;
            output.push_str(&piece);

            batch.clear();
            batch
                .add(token, n_cur, &[0], true)
                .map_err(|e| e.to_string())?;
            n_cur += 1;
            ctx.decode(&mut batch).map_err(|e| e.to_string())?;
        }

        Ok(strip_reasoning_tags(output.trim()))
    }
}

fn strip_reasoning_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    loop {
        let Some(start) = rest.find("<think>") else {
            out.push_str(rest);
            break;
        };

        out.push_str(&rest[..start]);
        let tail = &rest[start + "<think>".len()..];
        if let Some(end) = tail.find("</think>") {
            rest = &tail[end + "</think>".len()..];
        } else {
            break;
        }
    }

    // Strip any stray closing tags not matched by an opening tag (can occur when
    // the model is prefilled past <think>\n\n</think> and leaks the close token).
    let cleaned = out.replace("</think>", "");
    cleaned.trim().to_string()
}

async fn ensure_model_available(model_hint: Option<&str>, repo_hint: Option<&str>) -> Result<PathBuf, String> {
    let model_dir = default_model_dir()?;
    tokio::fs::create_dir_all(&model_dir)
        .await
        .map_err(|e| format!("failed creating model dir {}: {e}", model_dir.display()))?;

    let model_path = resolve_model_path(&model_dir, model_hint);
    if model_path.exists() {
        info!("embedded model present at {}", model_path.display());
        return Ok(model_path);
    }

    // Build download URL from the HF repo if provided, otherwise use the hardcoded default.
    let filename = model_path
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or(DEFAULT_MODEL_FILE);
    let url = match repo_hint.map(str::trim).filter(|r| !r.is_empty()) {
        Some(repo) => format!("https://huggingface.co/{}/resolve/main/{}", repo, filename),
        None => DEFAULT_MODEL_URL.to_string(),
    };

    info!(
        "embedded model missing at {}, downloading from {}",
        model_path.display(),
        url
    );
    download_model(&url, &model_path).await?;
    Ok(model_path)
}

fn default_model_dir() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or_else(|| "home directory not found".to_string())?;
    Ok(home.join(".cortex").join("models"))
}

fn resolve_model_path(model_dir: &Path, model_hint: Option<&str>) -> PathBuf {
    if let Some(hint) = model_hint {
        let trimmed = hint.trim();
        // Only treat as a file path when the hint ends with ".gguf".
        // HuggingFace repo strings like "unsloth/Qwen3-4B-GGUF" also contain '/'
        // but are NOT file paths — they are handled separately via repo_hint.
        if !trimmed.is_empty() && trimmed.ends_with(".gguf") {
            let p = PathBuf::from(trimmed);
            if p.is_absolute() {
                return p;
            }
            // Strip any directory prefix — only the bare filename matters here.
            let filename = p.file_name().unwrap_or_default();
            return model_dir.join(filename);
        }
    }
    model_dir.join(DEFAULT_MODEL_FILE)
}

async fn download_model(url: &str, destination: &Path) -> Result<(), String> {
    let tmp_path = destination.with_extension("gguf.part");

    // ── Attempt 1: reqwest (async, streaming) ────────────────────────────
    if let Ok(()) = download_via_reqwest(url, &tmp_path, destination).await {
        return Ok(());
    }

    // ── Attempt 2: curl fallback (system TLS, follows redirects) ────────
    warn!("reqwest download failed; retrying via curl system binary");
    download_via_curl(url, destination).await
}

async fn download_via_reqwest(url: &str, tmp_path: &Path, destination: &Path) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(0))
        .build()
        .map_err(|e| e.to_string())?;

    let response = client
        .get(url)
        .header("User-Agent", "cortex-proxy/2.0 (GGUF model downloader)")
        .send()
        .await
        .map_err(|e| format!("reqwest download failed: {e}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "download failed with status {} from {}",
            response.status(),
            url
        ));
    }

    let mut file = tokio::fs::File::create(tmp_path)
        .await
        .map_err(|e| format!("failed creating temp file {}: {e}", tmp_path.display()))?;

    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("download stream error: {e}"))?;
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("failed writing temp model: {e}"))?;
    }

    file.flush().await.map_err(|e| format!("failed flushing temp model: {e}"))?;
    drop(file);

    tokio::fs::rename(tmp_path, destination).await.map_err(|e| {
        format!(
            "failed moving temp model {} -> {}: {e}",
            tmp_path.display(),
            destination.display()
        )
    })?;

    warn!("embedded model downloaded to {}", destination.display());
    Ok(())
}

async fn download_via_curl(url: &str, destination: &Path) -> Result<(), String> {
    let tmp_path = destination.with_extension("gguf.part");

    let output = tokio::process::Command::new("curl")
        .args([
            "-L",            // follow redirects
            "--silent",      // no progress bar
            "--show-error",  // but do show errors
            "--fail",        // exit non-zero on HTTP errors
            "-A", "cortex-proxy/2.0",
            "-o", tmp_path.to_str().unwrap_or("/tmp/model.part"),
            url,
        ])
        .output()
        .await
        .map_err(|e| format!("failed to spawn curl: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(format!("curl download failed: {stderr}"));
    }

    tokio::fs::rename(&tmp_path, destination).await.map_err(|e| {
        format!(
            "failed moving curl temp model {} -> {}: {e}",
            tmp_path.display(),
            destination.display()
        )
    })?;

    warn!("embedded model downloaded via curl to {}", destination.display());
    Ok(())
}