use crate::avatar as avatars;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};

// Schema created at startup by `open_pool`. Older builds also ran this exact
// text as tauri-plugin-sql migrations, so existing databases already match it.
// To change the schema, add a new idempotent statement instead of editing these.
pub const CREATE_CONTACTS_TABLE: &str = "CREATE TABLE IF NOT EXISTS contacts (\n                iroh_node_id TEXT PRIMARY KEY,\n                name TEXT NOT NULL,\n                photo_path TEXT,\n                added_at DATETIME DEFAULT CURRENT_TIMESTAMP,\n                last_called_at DATETIME\n            );";
pub const CREATE_LOCAL_PROFILE_TABLE: &str = "CREATE TABLE IF NOT EXISTS local_profile (\n                id INTEGER PRIMARY KEY CHECK (id = 1),\n                name TEXT NOT NULL,\n                photo_path TEXT\n            );";

/// The single Rust-side connection pool, opened at startup and kept in managed state.
pub struct Db(pub SqlitePool);

#[derive(Debug, Clone, PartialEq, serde::Serialize, sqlx::FromRow)]
pub struct Contact {
    pub iroh_node_id: String,
    pub name: String,
    pub photo_path: Option<String>,
    pub added_at: Option<String>,
    pub last_called_at: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LocalProfile {
    pub name: String,
    pub photo_path: Option<String>,
}

/// The database file. Older builds opened it through tauri-plugin-sql as
/// `sqlite:contacts.db`, which resolves against app_config_dir, so keep it there.
pub fn get_db_path<R: tauri::Runtime>(app: &AppHandle<R>) -> anyhow::Result<PathBuf> {
    let app_config_dir = app.path().app_config_dir()?;
    Ok(app_config_dir.join("contacts.db"))
}

/// Opens (creating if needed) the database at `path` and ensures the tables
/// exist. `CREATE TABLE IF NOT EXISTS` is idempotent; a `_sqlx_migrations`
/// table left by older builds is unused and harmless.
pub async fn open_pool(path: &Path) -> anyhow::Result<SqlitePool> {
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(5));
    let pool = SqlitePool::connect_with(options).await?;
    for sql in [CREATE_CONTACTS_TABLE, CREATE_LOCAL_PROFILE_TABLE] {
        sqlx::query(sql).execute(&pool).await?;
    }
    Ok(pool)
}

pub async fn query_local_profile(pool: &SqlitePool) -> anyhow::Result<LocalProfile> {
    let row = sqlx::query("SELECT name, photo_path FROM local_profile WHERE id = 1")
        .fetch_optional(pool)
        .await?;

    if let Some(r) = row {
        use sqlx::Row;
        let name: String = r.get("name");
        let photo_path: Option<String> = r.get("photo_path");
        Ok(LocalProfile { name, photo_path })
    } else {
        Ok(LocalProfile {
            name: String::new(),
            photo_path: None,
        })
    }
}

pub async fn upsert_local_profile(
    pool: &SqlitePool,
    name: &str,
    photo_path: Option<&str>,
) -> anyhow::Result<LocalProfile> {
    sqlx::query("INSERT OR REPLACE INTO local_profile (id, name, photo_path) VALUES (1, $1, $2)")
        .bind(name)
        .bind(photo_path)
        .execute(pool)
        .await?;

    Ok(LocalProfile {
        name: name.to_string(),
        photo_path: photo_path.map(|s| s.to_string()),
    })
}

pub async fn upsert_contact(
    pool: &SqlitePool,
    node_id: &str,
    name: &str,
    photo_path: Option<&str>,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO contacts (iroh_node_id, name, photo_path, added_at)
         VALUES ($1, $2, $3, CURRENT_TIMESTAMP)
         ON CONFLICT(iroh_node_id) DO UPDATE SET
             name = excluded.name,
             photo_path = excluded.photo_path",
    )
    .bind(node_id)
    .bind(name)
    .bind(photo_path)
    .execute(pool)
    .await?;

    Ok(())
}

pub async fn query_contacts(pool: &SqlitePool) -> anyhow::Result<Vec<Contact>> {
    // CAST keeps the DATETIME columns as the plain text SQLite stored, which is
    // what the frontend parses.
    let contacts = sqlx::query_as::<_, Contact>(
        "SELECT iroh_node_id, name, photo_path,
                CAST(added_at AS TEXT) AS added_at,
                CAST(last_called_at AS TEXT) AS last_called_at
         FROM contacts ORDER BY added_at DESC",
    )
    .fetch_all(pool)
    .await?;
    Ok(contacts)
}

pub async fn touch_contact_last_called(pool: &SqlitePool, node_id: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE contacts SET last_called_at = CURRENT_TIMESTAMP WHERE iroh_node_id = $1")
        .bind(node_id)
        .execute(pool)
        .await?;
    Ok(())
}

#[tauri::command]
pub async fn list_contacts(db: State<'_, Db>) -> Result<Vec<Contact>, String> {
    query_contacts(&db.0)
        .await
        .map_err(|e| format!("Failed to load contacts: {e}"))
}

/// Inserts or updates a contact. The photo, when given, must be a file inside
/// our avatars directory (where `perform_handshake` stores the peer's avatar).
#[tauri::command]
pub async fn save_contact(
    node_id: String,
    name: String,
    photo_path: Option<String>,
    app: AppHandle,
    db: State<'_, Db>,
) -> Result<(), String> {
    let node_id = node_id.trim();
    let name = name.trim();
    if node_id.is_empty() || name.is_empty() {
        return Err("Both Iroh Node ID and Name are required.".to_string());
    }
    let photo_path = match photo_path.filter(|p| !p.trim().is_empty()) {
        Some(path) => {
            let dir = avatars::avatars_dir(&app)?;
            let canonical = avatars::ensure_within_dir(Path::new(&path), &dir).await?;
            Some(canonical.to_string_lossy().to_string())
        }
        None => None,
    };
    upsert_contact(&db.0, node_id, name, photo_path.as_deref())
        .await
        .map_err(|e| format!("Failed to save contact: {e}"))
}

#[tauri::command]
pub async fn mark_contact_called(node_id: String, db: State<'_, Db>) -> Result<(), String> {
    touch_contact_last_called(&db.0, &node_id)
        .await
        .map_err(|e| format!("Failed to update contact: {e}"))
}

#[tauri::command]
pub async fn get_local_profile(db: State<'_, Db>) -> Result<LocalProfile, String> {
    query_local_profile(&db.0)
        .await
        .map_err(|e| format!("Failed to get local profile: {e}"))
}

#[tauri::command]
pub async fn save_local_profile(
    name: String,
    photo_path: Option<String>,
    app: AppHandle,
    db: State<'_, Db>,
) -> Result<LocalProfile, String> {
    // The profile photo is sent to every peer, so only accept files inside our
    // own avatars directory (see avatar::ensure_within_dir).
    let photo_path = match photo_path.filter(|p| !p.trim().is_empty()) {
        Some(path) => {
            let dir = avatars::avatars_dir(&app)?;
            let canonical = avatars::ensure_within_dir(std::path::Path::new(&path), &dir).await?;
            Some(canonical.to_string_lossy().to_string())
        }
        None => None,
    };
    let saved = upsert_local_profile(&db.0, &name, photo_path.as_deref())
        .await
        .map_err(|e| format!("Failed to save local profile: {e}"))?;

    // Each pick imports a new profile-<uuid> file; drop the ones no longer used.
    if let Ok(dir) = avatars::avatars_dir(&app) {
        let keep = saved
            .photo_path
            .as_deref()
            .and_then(|p| std::path::Path::new(p).file_name())
            .map(|n| n.to_string_lossy().to_string());
        avatars::remove_stale_profile_avatars(&dir, keep.as_deref()).await;
    }
    Ok(saved)
}

/// Canonical node ID for filenames: the parsed EndpointId's string form when the
/// stored ID parses (rows added by hand may differ in case), else the raw ID.
fn canonical_node_id(node_id: &str) -> String {
    iroh::EndpointId::from_str(node_id.trim())
        .map(|id| id.to_string())
        .unwrap_or_else(|_| node_id.trim().to_string())
}

/// Deletes the contact row and its avatar file(s).
#[tauri::command]
pub async fn remove_contact(
    node_id: String,
    app: AppHandle,
    db: State<'_, Db>,
) -> Result<(), String> {
    use sqlx::Row;

    let pool = &db.0;
    let stored_photo: Option<String> =
        sqlx::query("SELECT photo_path FROM contacts WHERE iroh_node_id = $1")
            .bind(&node_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| format!("Failed to look up contact: {e}"))?
            .and_then(|row| row.get("photo_path"));
    sqlx::query("DELETE FROM contacts WHERE iroh_node_id = $1")
        .bind(&node_id)
        .execute(pool)
        .await
        .map_err(|e| format!("Failed to remove contact: {e}"))?;

    let dir = avatars::avatars_dir(&app)?;
    avatars::remove_contact_avatar_files(&dir, &canonical_node_id(&node_id), None).await;
    // Avatars saved before filenames were derived from the node ID used random
    // names; delete the stored one if it is a contact avatar in our directory.
    if let Some(stored) = stored_photo.map(PathBuf::from)
        && stored.parent() == Some(dir.as_path())
        && stored
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("contact-"))
        && let Err(err) = tokio::fs::remove_file(&stored).await
        && err.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("Unable to remove avatar {}: {err}", stored.display());
    }
    Ok(())
}

/// Best-effort startup sweep: deletes `avatars/contact-*` files that no contact
/// row references. Skips entirely if the contacts table can't be read, so a
/// locked or broken database never causes avatars to be deleted.
pub async fn cleanup_orphan_avatars(app: &AppHandle, pool: &SqlitePool) {
    use sqlx::Row;

    let referenced = async {
        let rows = sqlx::query("SELECT photo_path FROM contacts WHERE photo_path IS NOT NULL")
            .fetch_all(pool)
            .await?;
        anyhow::Ok(
            rows.iter()
                .filter_map(|row| row.get::<Option<String>, _>("photo_path"))
                .filter_map(|p| {
                    PathBuf::from(p)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                })
                .collect::<HashSet<String>>(),
        )
    }
    .await;
    let referenced = match referenced {
        Ok(set) => set,
        Err(err) => {
            log::info!("Skipping orphan avatar cleanup: {err}");
            return;
        }
    };

    let dir = match avatars::avatars_dir(app) {
        Ok(dir) => dir,
        Err(err) => {
            log::warn!("Skipping orphan avatar cleanup: {err}");
            return;
        }
    };
    match avatars::remove_orphan_contact_avatars(&dir, &referenced).await {
        Ok(count) => log::info!("Removed {count} orphan contact avatar file(s)"),
        Err(err) => log::warn!("Orphan avatar cleanup failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn open_pool_creates_schema_on_a_fresh_path() {
        let dir =
            std::env::temp_dir().join(format!("through-hoops-db-test-{}", uuid::Uuid::new_v4()));
        let path = dir.join("nested").join("contacts.db");

        let pool = open_pool(&path).await.unwrap();
        upsert_contact(&pool, "peer", "Peer", None).await.unwrap();
        assert_eq!(query_local_profile(&pool).await.unwrap().name, "");
        pool.close().await;

        // Reopening an existing database is a no-op for the schema.
        let pool = open_pool(&path).await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM contacts")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 1);
        pool.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn contacts_round_trip_with_text_timestamps() {
        let dir =
            std::env::temp_dir().join(format!("through-hoops-db-test-{}", uuid::Uuid::new_v4()));
        let pool = open_pool(&dir.join("contacts.db")).await.unwrap();

        upsert_contact(&pool, "peer", "Peer", Some("/a.png"))
            .await
            .unwrap();
        let contacts = query_contacts(&pool).await.unwrap();
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].name, "Peer");
        assert_eq!(contacts[0].photo_path.as_deref(), Some("/a.png"));
        assert!(contacts[0].added_at.is_some());
        assert_eq!(contacts[0].last_called_at, None);

        touch_contact_last_called(&pool, "peer").await.unwrap();
        upsert_contact(&pool, "peer", "Renamed", None)
            .await
            .unwrap();
        let contacts = query_contacts(&pool).await.unwrap();
        assert_eq!(contacts[0].name, "Renamed");
        assert_eq!(contacts[0].photo_path, None);
        // SQLite's CURRENT_TIMESTAMP text form, e.g. "2026-12-10 20:13:40".
        let called = contacts[0].last_called_at.as_deref().unwrap();
        assert_eq!(called.len(), 19, "unexpected timestamp {called}");

        pool.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
