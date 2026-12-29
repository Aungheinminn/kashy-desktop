use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use kashy_core::{self as core, AutoResult, Db, HttpError, RestoreMode, SyncError};
use kashy_net::{GoogleDrive, GoogleError};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

use crate::account::{db, AppDb, Online, PageText};
use crate::{security, Data};

/// A token this close to its end isn't used for a new backup.
const TOKEN_MARGIN: Duration = Duration::from_secs(10 * 60);

struct Token {
    text: String,
    email: String,
    until: Instant,
}

#[derive(Default)]
pub struct Backups {
    /// Kept in memory only.
    token: Mutex<Option<Token>>,
    /// Automatic and manual backups can overlap, and each reads Drive, merges, then writes it.
    running: Mutex<()>,
    generation: AtomicU64,
}

fn hold<T>(slot: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Backups {
    /// For signing out: running work gives up before its next write, and everything kept for the account goes.
    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        *hold(&self.token) = None;
    }

    fn token_for(&self, email: &str) -> Option<String> {
        hold(&self.token).as_ref().filter(|t| t.email == email && t.until > Instant::now() + TOKEN_MARGIN).map(|t| t.text.clone())
    }

    fn keep_token(&self, email: &str, text: String, lasts: Duration) {
        *hold(&self.token) = Some(Token { text, email: email.into(), until: Instant::now() + lasts });
    }
}

/// The signed-in account's email. Nothing about Drive works without one.
fn signed_in(data: &Data) -> Option<String> {
    db(data).run(|s| s.account()).ok().flatten().and_then(|a| a.profile.email)
}

fn drive(online: &Online, token: &str) -> GoogleDrive {
    let drive = GoogleDrive::new(token);
    match &online.test_drive {
        Some(base) => drive.with_urls(format!("{base}/drive/v3"), format!("{base}/upload/drive/v3")),
        None => drive,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AccessResult {
    Ok,
    Cancelled,
    Failed,
    Offline,
    OtherAccount,
    SignedOut,
}

/// Renews access quietly. Ok(None) when only the person can give it.
fn renew(data: &Data, online: &Online, backups: &Backups, email: &str) -> Result<Option<String>, AccessResult> {
    if let Some(token) = backups.token_for(email) {
        return Ok(Some(token));
    }
    let google = online.google.as_ref().ok_or(AccessResult::Failed)?;
    let Some(refresh) = db(data).run(|s| s.drive_token()).map_err(|_| AccessResult::Failed)? else { return Ok(None) };
    match google.renew_drive(&refresh) {
        Ok(access) => {
            backups.keep_token(email, access.access_token.clone(), access.lasts);
            Ok(Some(access.access_token))
        }
        Err(GoogleError::NeedsPerson) => Ok(None),
        Err(GoogleError::Offline) => Err(AccessResult::Offline),
        Err(_) => Err(AccessResult::Failed),
    }
}

fn ask(app: &AppHandle, data: &Data, online: &Online, backups: &Backups, email: &str, page: PageText) -> AccessResult {
    let Some(google) = &online.google else { return AccessResult::Failed };
    let _ = app.emit("drive-browser", ());
    online.cancel_sign_in.store(false, Ordering::SeqCst);
    let open = |url: &str| app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string());
    let access = match google.ask_for_drive(email, &page.into(), open, || online.cancel_sign_in.load(Ordering::SeqCst)) {
        Ok(access) => access,
        Err(GoogleError::Cancelled) => return AccessResult::Cancelled,
        Err(GoogleError::Offline) => return AccessResult::Offline,
        Err(_) => return AccessResult::Failed,
    };
    // Another account's Drive would get this one's entries.
    if access.email.as_ref().is_none_or(|e| !e.eq_ignore_ascii_case(email)) {
        return AccessResult::OtherAccount;
    }
    match db(data).run(|s| s.set_drive_token(Some(email), access.refresh_token)) {
        Ok(true) => {
            backups.keep_token(email, access.access_token, access.lasts);
            AccessResult::Ok
        }
        Ok(false) => AccessResult::SignedOut,
        Err(_) => AccessResult::Failed,
    }
}

/// Makes sure the next Drive step has access, asking in the browser when Google wants the person.
#[tauri::command(async)]
pub fn drive_access(app: AppHandle, data: State<'_, Data>, online: State<'_, Online>, backups: State<'_, Backups>, page: PageText) -> AccessResult {
    let Some(email) = signed_in(&data) else { return AccessResult::SignedOut };
    match renew(&data, &online, &backups, &email) {
        Ok(Some(_)) => AccessResult::Ok,
        Ok(None) => ask(&app, &data, &online, &backups, &email, page),
        Err(result) => result,
    }
}

fn failure(reason: &str) -> Value {
    json!({ "kind": "failed", "reason": reason })
}

fn run(data: &Data, online: &Online, backups: &Backups, restore: Option<RestoreMode>) -> Result<Value, SyncError> {
    let Some(token) = signed_in(data).and_then(|email| backups.token_for(&email)) else { return Ok(failure("signedOut")) };
    let drive = drive(online, &token);
    let at = AppDb::until(data, &backups.generation);
    let outcome = match restore {
        None => core::back_up(&at, &drive)?,
        Some(mode) => core::restore(&at, &drive, mode)?,
    };
    Ok(serde_json::to_value(outcome).map_err(core::Error::from)?)
}

/// Backs up, or restores in the given way, after `drive_access`. Answers a `DriveOutcome` or why it failed.
#[tauri::command(async)]
pub fn drive_task(data: State<'_, Data>, online: State<'_, Online>, backups: State<'_, Backups>, restore: Option<RestoreMode>) -> Value {
    let _running = hold(&backups.running);
    run(&data, &online, &backups, restore).unwrap_or_else(|e| match e {
        SyncError::Stopped => failure("signedOut"),
        SyncError::Http(HttpError::Status { status: 401 | 403, .. }) => {
            *hold(&backups.token) = None;
            failure("access")
        }
        SyncError::Http(_) => failure("offline"),
        SyncError::Store(core::Error::Backup(_)) => failure("unreadable"),
        SyncError::Store(_) => failure("other"),
    })
}

/// One backup nobody asked for. It never opens the browser or asks anything: when it would have to, it pauses.
#[tauri::command(async)]
pub fn drive_auto(data: State<'_, Data>, online: State<'_, Online>, backups: State<'_, Backups>) -> AutoResult {
    let Some(email) = signed_in(&data) else { return AutoResult::Skipped };
    if online.google.is_none() {
        return AutoResult::Skipped;
    }
    if !security::good_time_for_backup() {
        return AutoResult::Retry;
    }
    let _running = hold(&backups.running);
    let at = AppDb::until(&data, &backups.generation);
    match renew(&data, &online, &backups, &email) {
        Ok(Some(token)) => core::auto_backup(&at, &drive(&online, &token)),
        Ok(None) => match at.run(|s| s.pause_auto_backup()) {
            Ok(()) => AutoResult::Paused,
            Err(_) => AutoResult::Skipped,
        },
        Err(_) => AutoResult::Retry,
    }
}
