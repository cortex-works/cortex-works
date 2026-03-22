use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
pub struct FleetBinaryAsset {
    pub os_type: String,
    pub filename: String,
    pub path: String,
    pub source_dir: String,
    pub size_bytes: u64,
}

#[derive(Debug)]
pub struct FleetBinaryLookup {
    pub asset: Option<FleetBinaryAsset>,
    pub searched_dirs: Vec<String>,
    pub expected_filenames: Vec<String>,
}

pub fn expected_filenames(os_type: &str) -> Vec<String> {
    match normalize_os_type(os_type).as_str() {
        "windows" => vec![
            "cortex-remote-windows-x64.exe".to_string(),
            "cortex-remote-windows.exe".to_string(),
            "cortex-remote.exe".to_string(),
        ],
        "macos" => vec![
            "cortex-remote-macos-arm64".to_string(),
            "cortex-remote-macos-x64".to_string(),
            "cortex-remote-macos".to_string(),
            "cortex-remote".to_string(),
        ],
        _ => vec![
            "cortex-remote-linux-x64".to_string(),
            "cortex-remote-linux-arm64".to_string(),
            "cortex-remote-linux".to_string(),
            "cortex-remote".to_string(),
        ],
    }
}

pub fn resolve_binary_for_os(os_type: &str) -> Result<FleetBinaryAsset, String> {
    let lookup = lookup_binary_for_os(os_type);
    if let Some(asset) = lookup.asset {
        return Ok(asset);
    }

    Err(format!(
        "no local cortex-remote binary found for os_type='{}'. searched_dirs=[{}], expected_filenames=[{}]",
        normalize_os_type(os_type),
        lookup.searched_dirs.join(", "),
        lookup.expected_filenames.join(", ")
    ))
}

pub fn lookup_binary_for_os(os_type: &str) -> FleetBinaryLookup {
    let normalized_os = normalize_os_type(os_type);
    let expected = expected_filenames(&normalized_os);
    let dirs = candidate_dirs();

    for dir in &dirs {
        for filename in &expected {
            let candidate = dir.join(filename);
            if !candidate.is_file() {
                continue;
            }

            let metadata = match std::fs::metadata(&candidate) {
                Ok(meta) => meta,
                Err(_) => continue,
            };

            let size_bytes = metadata.len();
            return FleetBinaryLookup {
                asset: Some(FleetBinaryAsset {
                    os_type: normalized_os.clone(),
                    filename: filename.clone(),
                    path: candidate.display().to_string(),
                    source_dir: dir.display().to_string(),
                    size_bytes,
                }),
                searched_dirs: dirs.iter().map(display_path).collect(),
                expected_filenames: expected,
            };
        }
    }

    FleetBinaryLookup {
        asset: None,
        searched_dirs: dirs.iter().map(display_path).collect(),
        expected_filenames: expected,
    }
}

fn normalize_os_type(raw: &str) -> String {
    let lowered = raw.trim().to_ascii_lowercase();
    if lowered.contains("win") {
        "windows".to_string()
    } else if lowered.contains("mac") || lowered.contains("darwin") {
        "macos".to_string()
    } else {
        "linux".to_string()
    }
}

fn display_path(path: &PathBuf) -> String {
    path.display().to_string()
}

fn push_candidate(out: &mut Vec<PathBuf>, path: PathBuf) {
    if !out.iter().any(|existing| existing == &path) {
        out.push(path);
    }
}

fn candidate_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();

    if let Ok(custom) = std::env::var("CORTEX_FLEET_BINARY_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            push_candidate(&mut out, PathBuf::from(trimmed));
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        push_candidate(&mut out, cwd.join("dist"));
        push_candidate(&mut out, cwd.join("bin"));
        push_candidate(&mut out, cwd.join("target").join("release"));
        push_candidate(&mut out, cwd.join("target").join("debug"));
    }

    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        let exe_dir = exe_dir.to_path_buf();
        push_candidate(&mut out, exe_dir.clone());
        push_candidate(&mut out, exe_dir.join("dist"));
        push_candidate(&mut out, exe_dir.join("bin"));
        if let Some(parent) = exe_dir.parent() {
            push_candidate(&mut out, parent.join("dist"));
            push_candidate(&mut out, parent.join("bin"));
        }
    }

    if let Some(home) = dirs::home_dir() {
        push_candidate(&mut out, home.join(".cortex").join("bin"));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::expected_filenames;

    #[test]
    fn os_filename_map_contains_baseline() {
        assert!(expected_filenames("linux").iter().any(|v| v == "cortex-remote"));
        assert!(expected_filenames("macos").iter().any(|v| v == "cortex-remote"));
        assert!(expected_filenames("windows").iter().any(|v| v == "cortex-remote.exe"));
    }
}
