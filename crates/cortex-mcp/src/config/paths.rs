use std::path::PathBuf;

fn home_dir_fallback() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

fn cortex_home_override() -> Option<PathBuf> {
    std::env::var("CORTEX_HOME")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Portable Cortex runtime home for mcp-owned files.
pub fn cortex_home_dir() -> PathBuf {
    cortex_home_override().unwrap_or_else(|| home_dir_fallback().join(".cortex"))
}

pub fn fleet_secret_path() -> PathBuf {
    cortex_home_dir().join("fleet_secret")
}

pub fn master_key_path() -> PathBuf {
    cortex_home_dir().join("master.key")
}

pub fn ssh_mux_dir() -> PathBuf {
    cortex_home_dir().join("ssh-mux")
}

pub fn default_fleet_ssh_private_key() -> PathBuf {
    home_dir_fallback()
        .join(".ssh")
        .join("cortex_fleet_ed25519")
}

pub fn workspaces_root() -> PathBuf {
    home_dir_fallback().join(".cortex-works").join("workspaces")
}

pub fn llm_config_path() -> PathBuf {
    cortex_home_dir().join("llm_config.json")
}

pub fn inference_settings_path() -> PathBuf {
    cortex_home_dir().join("inference_settings.json")
}
