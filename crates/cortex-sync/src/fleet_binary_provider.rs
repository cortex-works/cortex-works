use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

const SUPPORTED_CACHE_OSES: [&str; 3] = ["linux", "macos", "windows"];
const CHECKSUM_CANDIDATE_FILES: [&str; 3] = ["checksums.txt", "SHA256SUMS", "sha256sums.txt"];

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

#[derive(Debug, Clone, Serialize)]
pub struct FleetBinaryCacheWarmEntry {
    pub os_type: String,
    pub ok: bool,
    pub path: Option<String>,
    pub error: Option<String>,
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

    match download_latest_binary_for_os(os_type) {
        Ok(asset) => return Ok(asset),
        Err(download_error) => {
            return Err(format!(
                "no local cortex-remote binary found for os_type='{}'. searched_dirs=[{}], expected_filenames=[{}], download_error={}",
                normalize_os_type(os_type),
                lookup.searched_dirs.join(", "),
                lookup.expected_filenames.join(", "),
                download_error,
            ));
        }
    }
}

pub fn warm_local_binary_cache() -> Vec<FleetBinaryCacheWarmEntry> {
    let mut out = Vec::new();
    for os_type in SUPPORTED_CACHE_OSES {
        match resolve_binary_for_os(os_type) {
            Ok(asset) => out.push(FleetBinaryCacheWarmEntry {
                os_type: os_type.to_string(),
                ok: true,
                path: Some(asset.path),
                error: None,
            }),
            Err(error) => out.push(FleetBinaryCacheWarmEntry {
                os_type: os_type.to_string(),
                ok: false,
                path: None,
                error: Some(error),
            }),
        }
    }
    out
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

            if !binary_matches_os(&candidate, &normalized_os) {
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

fn binary_matches_os(path: &PathBuf, os_type: &str) -> bool {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return false,
    };

    let mut header = [0u8; 4];
    if file.read_exact(&mut header).is_err() {
        return false;
    }

    match os_type {
        "windows" => header[..2] == [0x4D, 0x5A], // MZ
        "macos" => {
            // Mach-O (32/64) + universal (fat)
            header == [0xFE, 0xED, 0xFA, 0xCE]
                || header == [0xFE, 0xED, 0xFA, 0xCF]
                || header == [0xCE, 0xFA, 0xED, 0xFE]
                || header == [0xCF, 0xFA, 0xED, 0xFE]
                || header == [0xCA, 0xFE, 0xBA, 0xBE]
                || header == [0xBE, 0xBA, 0xFE, 0xCA]
        }
        _ => header == [0x7F, 0x45, 0x4C, 0x46], // ELF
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

    push_candidate(&mut out, crate::config::cortex_home_dir().join("bin"));
    push_candidate(
        &mut out,
        crate::config::legacy_cortex_home_dir().join("bin"),
    );

    out
}

fn release_download_base_url() -> String {
    std::env::var("CORTEX_FLEET_BINARY_RELEASE_BASE")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            "https://github.com/DevsHero/cortex-works/releases/latest/download".to_string()
        })
}

fn standardized_bin_dir() -> PathBuf {
    crate::config::cortex_home_dir().join("bin")
}

fn download_latest_binary_for_os(os_type: &str) -> Result<FleetBinaryAsset, String> {
    let normalized_os = normalize_os_type(os_type);
    let expected = expected_filenames(&normalized_os);
    let base = release_download_base_url();
    let checksums = fetch_release_checksums(&base)?;
    let target_dir = standardized_bin_dir();
    std::fs::create_dir_all(&target_dir).map_err(|e| {
        format!(
            "failed creating fleet binary directory '{}': {e}",
            target_dir.display()
        )
    })?;

    let mut errors = Vec::new();
    for filename in expected {
        let expected_sha = checksums.get(&filename).ok_or_else(|| {
            format!(
                "checksum entry missing for '{}' in release checksum file",
                filename
            )
        })?;

        let url = format!("{}/{}", base.trim_end_matches('/'), filename);
        let destination = target_dir.join(&filename);

        match download_to_path(&url, &destination) {
            Ok(()) => {
                match compute_sha256_hex(&destination) {
                    Ok(actual_sha) if actual_sha.eq_ignore_ascii_case(expected_sha) => {}
                    Ok(actual_sha) => {
                        let _ = std::fs::remove_file(&destination);
                        errors.push(format!(
                            "{} checksum mismatch (expected {}, got {})",
                            url, expected_sha, actual_sha
                        ));
                        continue;
                    }
                    Err(error) => {
                        let _ = std::fs::remove_file(&destination);
                        errors.push(format!("{} checksum read error ({})", url, error));
                        continue;
                    }
                }

                if !binary_matches_os(&destination, &normalized_os) {
                    let _ = std::fs::remove_file(&destination);
                    errors.push(format!(
                        "{} downloaded but magic/header does not match target os '{}'",
                        url, normalized_os
                    ));
                    continue;
                }

                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Ok(meta) = std::fs::metadata(&destination) {
                        let mut perms = meta.permissions();
                        perms.set_mode(0o755);
                        let _ = std::fs::set_permissions(&destination, perms);
                    }
                }

                let size_bytes = std::fs::metadata(&destination)
                    .map(|m| m.len())
                    .unwrap_or_default();

                return Ok(FleetBinaryAsset {
                    os_type: normalized_os,
                    filename,
                    path: destination.display().to_string(),
                    source_dir: target_dir.display().to_string(),
                    size_bytes,
                });
            }
            Err(e) => errors.push(format!("{} ({e})", url)),
        }
    }

    Err(format!(
        "failed to download any matching release asset from '{}': {}",
        base,
        errors.join("; ")
    ))
}

fn download_to_path(url: &str, destination: &PathBuf) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("http client init failed: {e}"))?;

    let mut response = client
        .get(url)
        .header(
            reqwest::header::USER_AGENT,
            "cortex-sync/1.0 (+fleet-binary-provider)",
        )
        .send()
        .map_err(|e| format!("request failed: {e}"))?;

    if !response.status().is_success() {
        return Err(format!("http status {}", response.status()));
    }

    let tmp_path = destination.with_extension("download.tmp");
    let mut file = File::create(&tmp_path)
        .map_err(|e| format!("create temp file '{}': {e}", tmp_path.display()))?;
    std::io::copy(&mut response, &mut file)
        .map_err(|e| format!("writing temp file '{}': {e}", tmp_path.display()))?;
    file.flush()
        .map_err(|e| format!("flushing temp file '{}': {e}", tmp_path.display()))?;

    std::fs::rename(&tmp_path, destination).map_err(|e| {
        format!(
            "moving '{}' to '{}': {e}",
            tmp_path.display(),
            destination.display()
        )
    })?;

    Ok(())
}

fn fetch_release_checksums(base_url: &str) -> Result<HashMap<String, String>, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| format!("http client init failed: {e}"))?;

    let mut errors = Vec::new();
    for checksum_file in CHECKSUM_CANDIDATE_FILES {
        let url = format!("{}/{}", base_url.trim_end_matches('/'), checksum_file);
        let response = client
            .get(&url)
            .header(
                reqwest::header::USER_AGENT,
                "cortex-sync/1.0 (+fleet-binary-provider)",
            )
            .send();

        let Ok(resp) = response else {
            errors.push(format!("{} (request failed)", url));
            continue;
        };

        if !resp.status().is_success() {
            errors.push(format!("{} (http status {})", url, resp.status()));
            continue;
        }

        let text = resp
            .text()
            .map_err(|e| format!("failed reading checksum body from '{}': {e}", url))?;
        let parsed = parse_checksum_map(&text);
        if parsed.is_empty() {
            errors.push(format!("{} (no parseable checksum entries)", url));
            continue;
        }
        return Ok(parsed);
    }

    Err(format!(
        "unable to fetch release checksum file from '{}': {}",
        base_url,
        errors.join("; ")
    ))
}

fn parse_checksum_map(content: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        let mut parts = trimmed.split_whitespace();
        let Some(sha) = parts.next() else {
            continue;
        };
        let Some(name_raw) = parts.next() else {
            continue;
        };
        let filename = name_raw.trim_start_matches('*').to_string();
        if filename.is_empty() {
            continue;
        }

        out.insert(filename, sha.to_ascii_lowercase());
    }

    out
}

pub fn compute_sha256_hex(path: &PathBuf) -> Result<String, String> {
    let mut file =
        File::open(path).map_err(|e| format!("opening '{}' for sha256: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];

    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("reading '{}' for sha256: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }

    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::{binary_matches_os, expected_filenames};
    use std::path::PathBuf;

    #[test]
    fn os_filename_map_contains_baseline() {
        assert!(
            expected_filenames("linux")
                .iter()
                .any(|v| v == "cortex-remote")
        );
        assert!(
            expected_filenames("macos")
                .iter()
                .any(|v| v == "cortex-remote")
        );
        assert!(
            expected_filenames("windows")
                .iter()
                .any(|v| v == "cortex-remote.exe")
        );
    }

    #[test]
    fn binary_magic_check_works_for_missing_file() {
        let missing = PathBuf::from("/tmp/this-file-should-not-exist-cortex-works");
        assert!(!binary_matches_os(&missing, "linux"));
    }
}
