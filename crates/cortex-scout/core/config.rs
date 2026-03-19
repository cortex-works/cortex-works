use std::path::Path;

// ---------------------------------------------------------------------------
// ShadowConfig — file-based config loader (cortex-scout.json)
// ---------------------------------------------------------------------------

/// Deep-research sub-config (mirrors the `deep_research` key in cortex-scout.json).
#[derive(serde::Deserialize, Default, Clone, Debug)]
pub struct ShadowDeepResearchConfig {
    /// Whether the deep_research tool is exposed at all. Defaults to `true`.
    pub enabled: Option<bool>,
    /// LLM endpoint — e.g. `https://api.openai.com/v1` or `http://localhost:11434/v1` (Ollama).
    pub llm_base_url: Option<String>,
    /// API key. Never logged. Leave blank for key-less local endpoints.
    pub llm_api_key: Option<String>,
    /// Model name — e.g. `gpt-4o-mini`, `llama3`, `mistral`.
    pub llm_model: Option<String>,
    /// Max source documents fed to the LLM synthesis step. Default: 8.
    pub synthesis_max_sources: Option<usize>,
    /// Max characters extracted per source for synthesis. Default: 2500.
    pub synthesis_max_chars_per_source: Option<usize>,
    /// Set to `false` to run search+scrape only, skipping LLM synthesis entirely.
    pub synthesis_enabled: Option<bool>,
    /// Max tokens the LLM may generate in the synthesis response.
    /// Tune this to fit your model's context window.
    /// Default: 1024. For small models (4k ctx) try 512–1024; for large models try 2048–4096.
    pub synthesis_max_tokens: Option<u32>,
}

impl ShadowDeepResearchConfig {
    /// API key comes strictly from `deep_research.llm_api_key` in `cortex-scout.json`.
    /// Empty string is valid for key-less local endpoints.
    pub fn resolve_api_key(&self) -> Result<String, String> {
        self.llm_api_key
            .as_ref()
            .map(|k| k.trim().to_string())
            .ok_or_else(|| {
                "Missing deep_research.llm_api_key in cortex-scout.json (synced from Leader inference settings)".to_string()
            })
    }

    /// LLM base URL comes strictly from `deep_research.llm_base_url` in `cortex-scout.json`.
    pub fn resolve_base_url(&self) -> Result<String, String> {
        self.llm_base_url
            .as_ref()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .ok_or_else(|| {
                "Missing deep_research.llm_base_url in cortex-scout.json (synced from Leader inference settings)".to_string()
            })
    }

    /// Model comes strictly from `deep_research.llm_model` in `cortex-scout.json`.
    pub fn resolve_model(&self) -> Result<String, String> {
        self.llm_model
            .as_ref()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .ok_or_else(|| {
                "Missing deep_research.llm_model in cortex-scout.json (synced from Leader inference settings)".to_string()
            })
    }

    /// Max synthesis sources: JSON field → default 8.
    pub fn resolve_max_sources(&self) -> usize {
        self.synthesis_max_sources.unwrap_or(8)
    }

    /// Max chars per source: JSON field → default 2500.
    pub fn resolve_max_chars_per_source(&self) -> usize {
        self.synthesis_max_chars_per_source.unwrap_or(2500)
    }

    /// Whether LLM synthesis is enabled: JSON field → default true.
    pub fn resolve_synthesis_enabled(&self) -> bool {
        self.synthesis_enabled.unwrap_or(true)
    }

    /// Max output tokens: JSON field → default 1024.
    pub fn resolve_max_tokens(&self) -> u32 {
        self.synthesis_max_tokens.unwrap_or(1024)
    }
}

/// Top-level config loaded from `cortex-scout.json`.
#[derive(serde::Deserialize, Default, Clone, Debug)]
pub struct ShadowConfig {
    pub deep_research: ShadowDeepResearchConfig,
    pub agent_rules: Option<String>,
}

/// Load `cortex-scout.json` from standard locations.
///
/// Search order (first found wins):
/// 1. `./cortex-scout.json`  (process cwd — inside the mcp-server dir during `cargo run`)
/// 2. `../cortex-scout.json` (one level up — repo root when running from `mcp-server/`)
/// 3. `~/.cortex/cortex-scout.json` (global per-user cache)
/// 4. `CORTEX_SCOUT_CONFIG` env var path
///
/// Missing file → `ShadowConfig::default()`.
/// Parse error → log a warning, return `ShadowConfig::default()`.
pub fn load_shadow_config() -> ShadowConfig {
    let candidates: Vec<std::path::PathBuf> = {
        let mut v = vec![
            std::path::PathBuf::from("cortex-scout.json"),
            std::path::PathBuf::from("../cortex-scout.json"),
        ];
        if let Some(home) = dirs::home_dir() {
            v.push(home.join(".cortex").join("cortex-scout.json"));
        }
        if let Ok(env_path) = std::env::var("CORTEX_SCOUT_CONFIG") {
            v.insert(0, std::path::PathBuf::from(env_path));
        }
        v
    };

    for path in &candidates {
        match std::fs::read_to_string(path) {
            Ok(contents) => match serde_json::from_str::<ShadowConfig>(&contents) {
                Ok(cfg) => {
                    tracing::info!("cortex-scout.json loaded from {}", path.display());
                    return cfg;
                }
                Err(e) => {
                    tracing::warn!(
                        "cortex-scout.json parse error at {}: {} — using defaults",
                        path.display(),
                        e
                    );
                    return ShadowConfig::default();
                }
            },
            Err(_) => continue, // file not found at this path — try next
        }
    }

    // No config file found anywhere — silently use defaults.
    ShadowConfig::default()
}

// ---------------------------------------------------------------------------

pub const ENV_CHROME_EXECUTABLE: &str = "CHROME_EXECUTABLE";
pub const ENV_LANCEDB_URI: &str = "LANCEDB_URI";
pub const ENV_NEUROSIPHON_ENABLED: &str = "CORTEX_SCOUT_NEUROSIPHON";
pub const ENV_MEMORY_DISABLED: &str = "CORTEX_SCOUT_MEMORY_DISABLED";

/// Optional override for the Chromium-family browser executable.
///
/// Default behavior is **auto-discovery** (see `scraping::browser_manager::find_chrome_executable()`).
/// This function only returns a value when `CHROME_EXECUTABLE` is set to an existing path.
pub fn chrome_executable_override() -> Option<String> {
    let p = std::env::var(ENV_CHROME_EXECUTABLE).ok()?;
    let p = p.trim();
    if p.is_empty() {
        return None;
    }
    if Path::new(p).exists() {
        Some(p.to_string())
    } else {
        None
    }
}

/// LanceDB directory/URI for semantic research memory.
///
/// Default behavior is **enabled** with a persistent on-disk store under
/// `~/.cortex-scout/lancedb` so `research_history` survives VS Code restarts.
///
/// Set `CORTEX_SCOUT_MEMORY_DISABLED=1` to disable semantic memory.
pub fn lancedb_uri() -> Option<String> {
    if let Ok(v) = std::env::var(ENV_MEMORY_DISABLED) {
        let v = v.trim().to_ascii_lowercase();
        if matches!(v.as_str(), "1" | "true" | "yes" | "on") {
            return None;
        }
    }

    match std::env::var(ENV_LANCEDB_URI) {
        Ok(v) => {
            let v = v.trim();
            if v.is_empty() {
                None
            } else {
                Some(v.to_string())
            }
        }
        Err(_) => {
            // Stable default path when unset.
            let home = dirs::home_dir()?;
            Some(
                home.join(".cortex-scout")
                    .join("lancedb")
                    .to_string_lossy()
                    .to_string(),
            )
        }
    }
}

/// Global toggle for NeuroSiphon-derived optimizations (content router, noise filter,
/// semantic shaving, import nuking, search rewrite/rerank, etc.).
///
/// Default: enabled. Set `CORTEX_SCOUT_NEUROSIPHON=0` (or `false`/`no`) to disable.
pub fn neurosiphon_enabled() -> bool {
    let Ok(v) = std::env::var(ENV_NEUROSIPHON_ENABLED) else {
        return true;
    };
    let v = v.trim().to_ascii_lowercase();
    if v.is_empty() {
        return true;
    }
    !matches!(v.as_str(), "0" | "false" | "no" | "off" | "disabled")
}
