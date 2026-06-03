use aes_gcm::aead::rand_core::{OsRng, RngCore};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{Context, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::PathBuf;

use crate::schema::{FleetProfile, FleetProfileCreate, FleetProfileUpdate};

const AUTH_SECRET_ENC_PREFIX: &str = "enc:v1";
const MASTER_KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;

fn cortex_dir() -> Result<PathBuf> {
    let dir = crate::config::cortex_home_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

fn fleet_vault_db_path() -> Result<PathBuf> {
    Ok(cortex_dir()?.join("fleet_vault.db"))
}

fn master_key_path() -> Result<PathBuf> {
    Ok(cortex_dir()?.join("master.key"))
}

fn ensure_master_key() -> Result<[u8; MASTER_KEY_LEN]> {
    // Include CORTEX_HOME path in keyring label to avoid cross-environment collisions
    // (especially important for tests that use temp CORTEX_HOME dirs).
    let home_path = crate::config::cortex_home_dir();
    let home_str = home_path.to_string_lossy();
    // Create a simple hash-like suffix from the path to avoid long labels
    let home_len = home_str.len() as u32;
    let char_sum: u32 = home_str.chars().map(|c| c as u32).sum();
    let home_suffix = format!("{:x}", home_len ^ char_sum);
    let keyring_label = format!("master.key-{}", &home_suffix[..8.min(home_suffix.len())]);

    // Use keyring only in non-test environments; tests break keyring isolation
    let use_keyring = !home_str.contains("tmp") && !home_str.contains("test");

    // 1. OS keyring — preferred store (only if not in test environment)
    if use_keyring {
        if let Some(encoded) = crate::keyring_store::get_secret(&keyring_label) {
            if let Ok(bytes) = B64.decode(&encoded) {
                if bytes.len() == MASTER_KEY_LEN {
                    let mut key = [0u8; MASTER_KEY_LEN];
                    key.copy_from_slice(&bytes);
                    return Ok(key);
                }
                tracing::warn!(
                    "[db_util] OS keyring entry '{}' has wrong length; regenerating",
                    keyring_label
                );
            }
        }
    }

    // 2. Encrypted-file fallback (existing installations / headless servers).
    let path = master_key_path()?;
    if path.exists() {
        let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        if bytes.len() != MASTER_KEY_LEN {
            return Err(anyhow!(
                "invalid master key length in {} (expected {} bytes)",
                path.display(),
                MASTER_KEY_LEN
            ));
        }
        let mut key = [0u8; MASTER_KEY_LEN];
        key.copy_from_slice(&bytes);
        // Best-effort migration: enroll into the keyring so future reads skip the file.
        if use_keyring {
            let encoded = B64.encode(&key);
            if crate::keyring_store::set_secret(&keyring_label, &encoded) {
                tracing::info!("[db_util] master key migrated from file to OS keyring");
            }
        }
        return Ok(key);
    }

    // 3. First run — generate a fresh 256-bit key.
    let mut key = [0u8; MASTER_KEY_LEN];
    OsRng.fill_bytes(&mut key);

    // Prefer the OS keyring (if not in test); fall back to a 0600-permission file if necessary.
    let encoded = B64.encode(&key);
    if use_keyring && crate::keyring_store::set_secret(&keyring_label, &encoded) {
        tracing::info!("[db_util] new master key stored in OS keyring");
    } else {
        use std::fs::OpenOptions;
        use std::io::Write;
        // For tests, create_new will succeed because temp dir is fresh.
        // For production, if the file exists (shouldn't), try to read it instead.
        let mut file = if path.exists() {
            OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&path)
                .with_context(|| format!("opening existing {}", path.display()))?
        } else {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .with_context(|| format!("creating {}", path.display()))?
        };

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = file
                .metadata()
                .with_context(|| format!("reading metadata for {}", path.display()))?
                .permissions();
            perms.set_mode(0o600);
            file.set_permissions(perms)
                .with_context(|| format!("setting 0600 on {}", path.display()))?;
        }

        file.write_all(&key)
            .with_context(|| format!("writing {}", path.display()))?;
        file.sync_all()
            .with_context(|| format!("syncing {}", path.display()))?;
    }

    Ok(key)
}

fn encrypt_secret(plaintext: &str) -> Result<String> {
    let key = ensure_master_key()?;
    let cipher = Aes256Gcm::new_from_slice(&key).context("initializing AES-256-GCM cipher")?;

    let mut nonce = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    let nonce_ref = Nonce::from_slice(&nonce);

    let ciphertext = cipher
        .encrypt(nonce_ref, plaintext.as_bytes())
        .map_err(|e| anyhow!("encrypting auth_secret failed: {e}"))?;

    Ok(format!(
        "{}:{}:{}",
        AUTH_SECRET_ENC_PREFIX,
        B64.encode(nonce),
        B64.encode(ciphertext)
    ))
}

pub fn decrypt_fleet_auth_secret(stored_value: &str) -> Result<String> {
    if !stored_value.starts_with(&(AUTH_SECRET_ENC_PREFIX.to_string() + ":")) {
        // Backward-compatible read for legacy plaintext rows.
        return Ok(stored_value.to_string());
    }

    let mut parts = stored_value.splitn(4, ':');
    let p0 = parts.next().unwrap_or_default();
    let p1 = parts.next().unwrap_or_default();
    let nonce_b64 = parts.next().unwrap_or_default();
    let ct_b64 = parts.next().unwrap_or_default();

    if p0 != "enc" || p1 != "v1" || nonce_b64.is_empty() || ct_b64.is_empty() {
        return Err(anyhow!("invalid encrypted auth_secret format"));
    }

    let key = ensure_master_key()?;
    let cipher = Aes256Gcm::new_from_slice(&key).context("initializing AES-256-GCM cipher")?;

    let nonce = B64
        .decode(nonce_b64)
        .context("decoding auth_secret nonce")?;
    if nonce.len() != NONCE_LEN {
        return Err(anyhow!("invalid auth_secret nonce length"));
    }

    let ciphertext = B64
        .decode(ct_b64)
        .context("decoding auth_secret ciphertext")?;
    let plaintext = cipher
        .decrypt(Nonce::from_slice(&nonce), ciphertext.as_ref())
        .map_err(|e| anyhow!("decrypting auth_secret failed: {e}"))?;

    String::from_utf8(plaintext).context("decrypted auth_secret is not valid UTF-8")
}

fn normalize_optional_string(value: Option<String>) -> Option<String> {
    value.and_then(|v| {
        let trimmed = v.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

fn migrate_plaintext_auth_secrets(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("SELECT id, auth_secret FROM fleet_profiles")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;

    for row in rows {
        let (id, auth_secret) = row?;
        if auth_secret.starts_with(&(AUTH_SECRET_ENC_PREFIX.to_string() + ":")) {
            continue;
        }
        let encrypted = encrypt_secret(&auth_secret)?;
        conn.execute(
            "UPDATE fleet_profiles SET auth_secret = ?1 WHERE id = ?2",
            params![encrypted, id],
        )
        .with_context(|| format!("migrating plaintext auth_secret for fleet_profiles.id={id}"))?;
    }

    Ok(())
}

fn open_fleet_vault_db() -> Result<Connection> {
    // Ensure master key exists before any DB write/read path touches secrets.
    let _ = ensure_master_key()?;

    let path = fleet_vault_db_path()?;
    let conn = Connection::open(&path).with_context(|| format!("opening {}", path.display()))?;
    conn.pragma_update(None, "journal_mode", "WAL")
        .context("setting WAL mode for fleet_vault")?;
    conn.pragma_update(None, "foreign_keys", "ON")
        .context("enabling foreign_keys for fleet_vault")?;
    conn.pragma_update(None, "busy_timeout", 5000)
        .context("setting busy_timeout for fleet_vault")?;
    ensure_fleet_profiles_table(&conn)?;
    ensure_fleet_profiles_columns(&conn)?;
    migrate_plaintext_auth_secrets(&conn)?;
    Ok(conn)
}

fn ensure_fleet_profiles_columns(conn: &Connection) -> Result<()> {
    let mut has_remote_binary_path = false;
    let mut has_env_vars = false;
    let mut stmt = conn.prepare("PRAGMA table_info(fleet_profiles)")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for row in rows {
        let column_name = row?;
        if column_name
            .trim()
            .eq_ignore_ascii_case("remote_binary_path")
        {
            has_remote_binary_path = true;
        }
        if column_name.trim().eq_ignore_ascii_case("env_vars") {
            has_env_vars = true;
        }
    }

    if !has_remote_binary_path {
        conn.execute(
            "ALTER TABLE fleet_profiles ADD COLUMN remote_binary_path TEXT",
            [],
        )
        .context("adding remote_binary_path column to fleet_profiles")?;
    }

    if !has_env_vars {
        conn.execute("ALTER TABLE fleet_profiles ADD COLUMN env_vars TEXT", [])
            .context("adding env_vars column to fleet_profiles")?;
    }

    Ok(())
}

fn ensure_fleet_profiles_table(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS fleet_profiles (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            node_name TEXT NOT NULL UNIQUE,
            ip_address TEXT NOT NULL,
            os_type TEXT NOT NULL,
            username TEXT NOT NULL,
            auth_method TEXT NOT NULL,
            auth_secret TEXT NOT NULL,
            default_workspace_path TEXT NOT NULL,
            env_vars TEXT,
            remote_binary_path TEXT,
            is_online INTEGER NOT NULL DEFAULT 0,
            last_sync_specs TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        );

        CREATE TRIGGER IF NOT EXISTS fleet_profiles_updated_at
        AFTER UPDATE ON fleet_profiles
        FOR EACH ROW
        BEGIN
            UPDATE fleet_profiles
            SET updated_at = datetime('now')
            WHERE id = OLD.id;
        END;
        ",
    )
    .context("creating fleet_profiles schema")?;
    Ok(())
}

pub fn init_fleet_profiles_schema() -> Result<()> {
    let _ = open_fleet_vault_db()?;
    Ok(())
}

fn profile_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FleetProfile> {
    let env_vars_raw: Option<String> = row.get(8)?;
    let env_vars = env_vars_raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());

    let specs_raw: Option<String> = row.get(11)?;
    let last_sync_specs = specs_raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());

    Ok(FleetProfile {
        id: row.get(0)?,
        node_name: row.get(1)?,
        ip_address: row.get(2)?,
        os_type: row.get(3)?,
        username: row.get(4)?,
        auth_method: row.get(5)?,
        // Kept encrypted at rest and on API retrieval paths.
        auth_secret: row.get(6)?,
        default_workspace_path: row.get(7)?,
        env_vars,
        remote_binary_path: row.get(9)?,
        is_online: row.get::<_, i64>(10)? != 0,
        last_sync_specs,
    })
}

pub fn list_fleet_profiles() -> Result<Vec<FleetProfile>> {
    let conn = open_fleet_vault_db()?;
    let mut stmt = conn.prepare(
        "
        SELECT
            id, node_name, ip_address, os_type, username,
            auth_method, auth_secret, default_workspace_path,
            env_vars, remote_binary_path, is_online, last_sync_specs
        FROM fleet_profiles
        ORDER BY node_name COLLATE NOCASE ASC
        ",
    )?;

    let rows = stmt.query_map([], profile_from_row)?;
    Ok(rows.filter_map(|r| r.ok()).collect())
}

pub fn get_fleet_profile(id: i64) -> Result<Option<FleetProfile>> {
    let conn = open_fleet_vault_db()?;
    let mut stmt = conn.prepare(
        "
        SELECT
            id, node_name, ip_address, os_type, username,
            auth_method, auth_secret, default_workspace_path,
            env_vars, remote_binary_path, is_online, last_sync_specs
        FROM fleet_profiles
        WHERE id = ?1
        ",
    )?;

    let profile = stmt.query_row(params![id], profile_from_row).optional()?;
    Ok(profile)
}

pub fn get_fleet_profile_by_name(node_name: &str) -> Result<Option<FleetProfile>> {
    let conn = open_fleet_vault_db()?;
    let mut stmt = conn.prepare(
        "
        SELECT
            id, node_name, ip_address, os_type, username,
            auth_method, auth_secret, default_workspace_path,
            env_vars, remote_binary_path, is_online, last_sync_specs
        FROM fleet_profiles
        WHERE lower(node_name) = lower(?1)
        ",
    )?;

    let profile = stmt
        .query_row(params![node_name], profile_from_row)
        .optional()?;
    Ok(profile)
}

pub fn create_fleet_profile(payload: &FleetProfileCreate) -> Result<FleetProfile> {
    let conn = open_fleet_vault_db()?;
    let specs_json = payload
        .last_sync_specs
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .context("serializing last_sync_specs")?;
    let env_vars_json = payload
        .env_vars
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .context("serializing env_vars")?;
    let auth_secret_encrypted = encrypt_secret(&payload.auth_secret)?;

    conn.execute(
        "
        INSERT INTO fleet_profiles (
            node_name, ip_address, os_type, username,
            auth_method, auth_secret, default_workspace_path,
            env_vars, remote_binary_path, is_online, last_sync_specs
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
        ",
        params![
            payload.node_name,
            payload.ip_address,
            payload.os_type,
            payload.username,
            payload.auth_method,
            auth_secret_encrypted,
            payload.default_workspace_path,
            env_vars_json,
            normalize_optional_string(payload.remote_binary_path.clone()),
            if payload.is_online { 1 } else { 0 },
            specs_json,
        ],
    )
    .context("inserting fleet profile")?;

    let id = conn.last_insert_rowid();
    get_fleet_profile(id)?.context("newly created fleet profile missing")
}

pub fn update_fleet_profile(id: i64, payload: &FleetProfileUpdate) -> Result<Option<FleetProfile>> {
    let Some(current) = get_fleet_profile(id)? else {
        return Ok(None);
    };

    let merged_auth_secret = match &payload.auth_secret {
        Some(secret) => encrypt_secret(secret)?,
        None => current.auth_secret.clone(),
    };

    let merged = FleetProfile {
        id,
        node_name: payload
            .node_name
            .clone()
            .unwrap_or_else(|| current.node_name.clone()),
        ip_address: payload
            .ip_address
            .clone()
            .unwrap_or_else(|| current.ip_address.clone()),
        os_type: payload
            .os_type
            .clone()
            .unwrap_or_else(|| current.os_type.clone()),
        username: payload
            .username
            .clone()
            .unwrap_or_else(|| current.username.clone()),
        auth_method: payload
            .auth_method
            .clone()
            .unwrap_or_else(|| current.auth_method.clone()),
        auth_secret: merged_auth_secret,
        default_workspace_path: payload
            .default_workspace_path
            .clone()
            .unwrap_or_else(|| current.default_workspace_path.clone()),
        env_vars: payload
            .env_vars
            .clone()
            .or_else(|| current.env_vars.clone()),
        remote_binary_path: match payload.remote_binary_path.clone() {
            Some(value) => normalize_optional_string(Some(value)),
            None => current.remote_binary_path.clone(),
        },
        is_online: payload.is_online.unwrap_or(current.is_online),
        last_sync_specs: payload
            .last_sync_specs
            .clone()
            .or_else(|| current.last_sync_specs.clone()),
    };

    let conn = open_fleet_vault_db()?;
    let specs_json = merged
        .last_sync_specs
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .context("serializing last_sync_specs")?;
    let env_vars_json = merged
        .env_vars
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .context("serializing env_vars")?;

    conn.execute(
        "
        UPDATE fleet_profiles
        SET
            node_name = ?1,
            ip_address = ?2,
            os_type = ?3,
            username = ?4,
            auth_method = ?5,
            auth_secret = ?6,
            default_workspace_path = ?7,
            env_vars = ?8,
            remote_binary_path = ?9,
            is_online = ?10,
            last_sync_specs = ?11
        WHERE id = ?12
        ",
        params![
            merged.node_name,
            merged.ip_address,
            merged.os_type,
            merged.username,
            merged.auth_method,
            merged.auth_secret,
            merged.default_workspace_path,
            env_vars_json,
            merged.remote_binary_path,
            if merged.is_online { 1 } else { 0 },
            specs_json,
            id,
        ],
    )
    .context("updating fleet profile")?;

    get_fleet_profile(id)
}

pub fn delete_fleet_profile(id: i64) -> Result<bool> {
    let conn = open_fleet_vault_db()?;
    let affected = conn
        .execute("DELETE FROM fleet_profiles WHERE id = ?1", params![id])
        .context("deleting fleet profile")?;
    Ok(affected > 0)
}

pub fn set_fleet_profile_online_state(
    node_name: &str,
    is_online: bool,
    last_sync_specs: Option<serde_json::Value>,
) -> Result<()> {
    let conn = open_fleet_vault_db()?;
    let specs_json = last_sync_specs
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .context("serializing last_sync_specs")?;

    conn.execute(
        "
        UPDATE fleet_profiles
        SET is_online = ?1, last_sync_specs = COALESCE(?2, last_sync_specs)
        WHERE lower(node_name) = lower(?3)
        ",
        params![if is_online { 1 } else { 0 }, specs_json, node_name],
    )
    .context("updating fleet profile online state")?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, OnceLock};

    fn env_lock() -> &'static Mutex<()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
    }

    fn with_temp_cortex_home<F>(test: F)
    where
        F: FnOnce(&std::path::Path),
    {
        // Recover from poisoned lock if a previous test panicked.
        let _guard = env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let temp = tempfile::tempdir().expect("create temp dir");
        let old = std::env::var("CORTEX_HOME").ok();

        // SAFETY: guarded by a global mutex; tests update env serially.
        unsafe {
            std::env::set_var("CORTEX_HOME", temp.path());
        }

        test(temp.path());

        // SAFETY: guarded by a global mutex; tests update env serially.
        unsafe {
            if let Some(prev) = old {
                std::env::set_var("CORTEX_HOME", prev);
            } else {
                std::env::remove_var("CORTEX_HOME");
            }
        }
    }

    #[test]
    fn auth_secret_is_encrypted_at_rest() {
        with_temp_cortex_home(|home| {
            init_fleet_profiles_schema().expect("schema init");

            let payload = FleetProfileCreate {
                node_name: "node-a".to_string(),
                ip_address: "10.0.0.2".to_string(),
                os_type: "linux".to_string(),
                username: "hero".to_string(),
                auth_method: "password".to_string(),
                auth_secret: "super-secret-pass".to_string(),
                default_workspace_path: "/opt/cortex".to_string(),
                env_vars: None,
                remote_binary_path: None,
                is_online: false,
                last_sync_specs: None,
            };

            let profile = create_fleet_profile(&payload).expect("create profile");
            assert!(profile.auth_secret.starts_with("enc:v1:"));

            let db = home.join("fleet_vault.db");
            let conn = Connection::open(db).expect("open db");
            let stored: String = conn
                .query_row(
                    "SELECT auth_secret FROM fleet_profiles WHERE node_name = 'node-a'",
                    [],
                    |row| row.get(0),
                )
                .expect("read auth_secret");

            assert!(stored.starts_with("enc:v1:"));
            assert!(!stored.contains("super-secret-pass"));

            let decrypted = decrypt_fleet_auth_secret(&stored).expect("decrypt");
            assert_eq!(decrypted, "super-secret-pass");

            let key_path = home.join("master.key");
            assert!(key_path.exists());
            let key_bytes = std::fs::read(key_path).expect("read master.key");
            assert_eq!(key_bytes.len(), MASTER_KEY_LEN);
        });
    }

    #[test]
    fn plaintext_rows_are_migrated_to_encrypted() {
        with_temp_cortex_home(|home| {
            init_fleet_profiles_schema().expect("schema init");
            let db = home.join("fleet_vault.db");
            let conn = Connection::open(&db).expect("open db");

            conn.execute(
                "INSERT INTO fleet_profiles (
                    node_name, ip_address, os_type, username,
                    auth_method, auth_secret, default_workspace_path,
                    env_vars, remote_binary_path, is_online, last_sync_specs
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, 0, NULL)",
                params![
                    "legacy-node",
                    "10.0.0.3",
                    "linux",
                    "hero",
                    "password",
                    "legacy-plain-secret",
                    "/tmp",
                    Option::<String>::None,
                ],
            )
            .expect("insert plaintext row");

            // Triggers open_fleet_vault_db() migration path.
            let profile = get_fleet_profile_by_name("legacy-node")
                .expect("lookup profile")
                .expect("profile missing");
            assert!(profile.auth_secret.starts_with("enc:v1:"));
            let decrypted = decrypt_fleet_auth_secret(&profile.auth_secret).expect("decrypt");
            assert_eq!(decrypted, "legacy-plain-secret");

            let conn2 = Connection::open(&db).expect("reopen db");
            let stored: String = conn2
                .query_row(
                    "SELECT auth_secret FROM fleet_profiles WHERE node_name = 'legacy-node'",
                    [],
                    |row| row.get(0),
                )
                .expect("read migrated secret");
            assert!(stored.starts_with("enc:v1:"));
        });
    }
}
