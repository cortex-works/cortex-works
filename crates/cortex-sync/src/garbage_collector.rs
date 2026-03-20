use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

pub const GC_TTL: Duration = Duration::from_secs(24 * 60 * 60);
pub const GC_INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);

pub fn cortex_tmp_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cortex")
        .join("tmp")
}

pub fn sweep_once(tmp_dir: &PathBuf) {
    if fs::create_dir_all(tmp_dir).is_err() {
        return;
    }

    let now = SystemTime::now();
    let entries = match fs::read_dir(tmp_dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };

        if !metadata.is_file() {
            continue;
        }

        let modified = match metadata.modified() {
            Ok(modified) => modified,
            Err(_) => continue,
        };

        let age = match now.duration_since(modified) {
            Ok(age) => age,
            Err(_) => continue,
        };

        if age > GC_TTL {
            let _ = fs::remove_file(path);
        }
    }
}

pub async fn run_gc() {
    let tmp_dir = cortex_tmp_dir();

    loop {
        sweep_once(&tmp_dir);
        tokio::time::sleep(GC_INTERVAL).await;
    }
}
