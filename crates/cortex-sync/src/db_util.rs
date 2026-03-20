use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::PathBuf;

use crate::schema::{FleetProfile, FleetProfileCreate, FleetProfileUpdate};

fn fleet_vault_db_path() -> Result<PathBuf> {
    let home = dirs::home_dir().context("home directory not found")?;
    let cortex_dir = home.join(".cortex");
    std::fs::create_dir_all(&cortex_dir)
        .with_context(|| format!("creating {}", cortex_dir.display()))?;
    Ok(cortex_dir.join("fleet_vault.db"))
}

fn open_fleet_vault_db() -> Result<Connection> {
    let path = fleet_vault_db_path()?;
    let conn = Connection::open(&path).with_context(|| format!("opening {}", path.display()))?;
    conn.pragma_update(None, "journal_mode", "WAL")
        .context("setting WAL mode for fleet_vault")?;
    conn.pragma_update(None, "foreign_keys", "ON")
        .context("enabling foreign_keys for fleet_vault")?;
    conn.pragma_update(None, "busy_timeout", 5000)
        .context("setting busy_timeout for fleet_vault")?;
    ensure_fleet_profiles_table(&conn)?;
    Ok(conn)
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
    let specs_raw: Option<String> = row.get(9)?;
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
        auth_secret: row.get(6)?,
        default_workspace_path: row.get(7)?,
        is_online: row.get::<_, i64>(8)? != 0,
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
            is_online, last_sync_specs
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
            is_online, last_sync_specs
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
            is_online, last_sync_specs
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

    conn.execute(
        "
        INSERT INTO fleet_profiles (
            node_name, ip_address, os_type, username,
            auth_method, auth_secret, default_workspace_path,
            is_online, last_sync_specs
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        ",
        params![
            payload.node_name,
            payload.ip_address,
            payload.os_type,
            payload.username,
            payload.auth_method,
            payload.auth_secret,
            payload.default_workspace_path,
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
        os_type: payload.os_type.clone().unwrap_or_else(|| current.os_type.clone()),
        username: payload
            .username
            .clone()
            .unwrap_or_else(|| current.username.clone()),
        auth_method: payload
            .auth_method
            .clone()
            .unwrap_or_else(|| current.auth_method.clone()),
        auth_secret: payload
            .auth_secret
            .clone()
            .unwrap_or_else(|| current.auth_secret.clone()),
        default_workspace_path: payload
            .default_workspace_path
            .clone()
            .unwrap_or_else(|| current.default_workspace_path.clone()),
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
            is_online = ?8,
            last_sync_specs = ?9
        WHERE id = ?10
        ",
        params![
            merged.node_name,
            merged.ip_address,
            merged.os_type,
            merged.username,
            merged.auth_method,
            merged.auth_secret,
            merged.default_workspace_path,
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
