use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use kashy_core::{decode, encode_csv, encode_json, Backup, Currency, NewEntry, Result as StoreResult, Snapshot, Store};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::Data;

/// Far above any real backup; stops a wrong file (a video, say) from being read whole into memory.
const MAX_IMPORT_BYTES: u64 = 32 * 1024 * 1024;

fn with<T>(data: &Data, f: impl FnOnce(&mut Store) -> StoreResult<T>) -> Result<T, String> {
    let mut store = data.0.lock().map_err(|e| e.to_string())?;
    f(store.as_mut().map_err(|e| e.clone())?).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn snapshot(data: State<'_, Data>) -> Result<Snapshot, String> {
    with(&data, |s| s.snapshot())
}

#[tauri::command(async)]
pub fn save_entry(data: State<'_, Data>, entry: NewEntry) -> Result<bool, String> {
    with(&data, |s| s.save_entry(&entry))
}

#[tauri::command(async)]
pub fn delete_entries(data: State<'_, Data>, ids: Vec<i64>) -> Result<(), String> {
    with(&data, |s| s.delete_entries(&ids))
}

#[tauri::command(async)]
pub fn restore_entries(data: State<'_, Data>, ids: Vec<i64>) -> Result<(), String> {
    with(&data, |s| s.restore_entries(&ids))
}

#[tauri::command(async)]
pub fn delete_forever(data: State<'_, Data>, id: i64) -> Result<(), String> {
    with(&data, |s| s.delete_forever(id))
}

#[tauri::command(async)]
pub fn empty_deleted(data: State<'_, Data>) -> Result<(), String> {
    with(&data, |s| s.empty_deleted())
}

#[tauri::command(async)]
pub fn create_wallet(data: State<'_, Data>, name: String, emoji: String, currency: Currency) -> Result<i64, String> {
    with(&data, |s| s.create_wallet(&name, &emoji, currency))
}

#[tauri::command(async)]
pub fn update_wallet(data: State<'_, Data>, id: i64, name: String, emoji: String) -> Result<(), String> {
    with(&data, |s| s.update_wallet(id, &name, &emoji))
}

#[tauri::command(async)]
pub fn delete_wallet(data: State<'_, Data>, id: i64) -> Result<(), String> {
    with(&data, |s| s.delete_wallet(id))
}

#[tauri::command(async)]
pub fn set_setting(data: State<'_, Data>, key: String, value: Value) -> Result<(), String> {
    with(&data, |s| s.set_setting(&key, &value))
}

/// Asks where to save, and returns how many entries were written. None when the person changed their mind.
#[tauri::command(async)]
pub fn export_data(app: AppHandle, data: State<'_, Data>, csv: bool, day: String) -> Result<Option<usize>, String> {
    let extension = if csv { "csv" } else { "json" };
    let Some(path) = app.dialog().file().add_filter("Kashy", &[extension]).set_file_name(format!("kashy-{day}.{extension}")).blocking_save_file() else { return Ok(None) };
    let backup = with(&data, |s| s.export())?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let text = if csv { encode_csv(&backup) } else { encode_json(&backup, now).map_err(|e| e.to_string())? };
    std::fs::write(path.into_path().map_err(|e| e.to_string())?, text).map_err(|e| e.to_string())?;
    Ok(Some(backup.entry_count()))
}

/// The file picked last, read and waiting for the person to say how to import it.
#[derive(Default)]
pub struct PendingImport(Mutex<Option<Backup>>);

#[derive(Serialize)]
pub struct ImportPreview {
    name: String,
    wallets: usize,
    entries: usize,
}

fn read_backup(path: &PathBuf) -> Result<Backup, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > MAX_IMPORT_BYTES {
        return Err("the file is too large".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    decode(&String::from_utf8_lossy(&bytes)).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn choose_import(app: AppHandle, pending: State<'_, PendingImport>) -> Result<Option<ImportPreview>, String> {
    let Some(path) = app.dialog().file().add_filter("Kashy", &["json", "csv"]).blocking_pick_file() else { return Ok(None) };
    let path = path.into_path().map_err(|e| e.to_string())?;
    let backup = read_backup(&path)?;
    let preview = ImportPreview { name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(), wallets: backup.wallet_count(), entries: backup.entry_count() };
    *pending.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(backup);
    Ok(Some(preview))
}

#[tauri::command(async)]
pub fn import_data(data: State<'_, Data>, pending: State<'_, PendingImport>, replace: bool) -> Result<usize, String> {
    let backup = pending.0.lock().unwrap_or_else(PoisonError::into_inner).take().ok_or("no file was chosen")?;
    with(&data, |s| s.import(&backup, replace))
}
