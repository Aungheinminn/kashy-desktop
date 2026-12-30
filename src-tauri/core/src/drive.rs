//! Backups in the app's hidden Google Drive folder, as the Android app's DriveBackups.kt makes them: the same file,
//! merged by the same rules as syncing with the server. A Google Sheet in My Drive is kept up to date for reading.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};

use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};

use crate::account::HttpError;
use crate::backup::encode_csv;
use crate::store::{Error, Result, Store};
use crate::sync::{Db, Deleted, Items, SyncError, DRIVE};

const NAME: &str = "kashy-backup.json.gz";
const APP: &str = "kashy-drive";
const VERSION: i64 = 1;
/// The Android app's folder for exports.
const FOLDER: &str = "ရငွေ ပေးငွေ";
const SHEET: &str = "Kashy entries";

/// Settings that stay on this PC. The screens read them, too.
const OWNER: &str = "driveOwner";
const LAST_BACKUP: &str = "lastBackupAt";
const PAUSED: &str = "autoBackupPaused";

type Http<T> = std::result::Result<T, HttpError>;

pub trait Drive {
    /// The newest file of that name in the app's hidden folder.
    fn read(&self, name: &str) -> Http<Option<Vec<u8>>>;
    /// Uploads a new hidden file, then deletes the older ones. A cut short upload leaves the old file in place.
    fn replace(&self, name: &str, bytes: &[u8], mime: &str) -> Http<()>;
    /// Deletes every hidden file of that name but the newest, for when a `replace` was cut short before its deletes.
    fn delete_older(&self, name: &str) -> Http<()>;
    /// Makes the Google Sheet `name` in `folder` in My Drive hold `csv`. Unless `changed`, only when it isn't there.
    fn write_sheet(&self, folder: &str, name: &str, csv: &str, changed: bool) -> Http<()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RestoreMode {
    Merge,
    Replace,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DriveOutcome {
    /// `added` and `updated` entries came from what other devices had backed up.
    #[serde(rename_all = "camelCase")]
    BackedUp { up_to_date: bool, added: usize, updated: usize, sheet_failed: bool },
    Restored { added: usize, updated: usize },
    Replaced,
    NoBackup,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AutoResult {
    Done,
    Retry,
    /// It needs the person, so automatic backup waits until they back up by hand.
    Paused,
    Skipped,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    app: String,
    version: i64,
    exported_at: i64,
    #[serde(flatten)]
    items: Items,
}

fn encode(items: &Items, now: i64) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(&File { app: APP.into(), version: VERSION, exported_at: now, items: items.clone() })?;
    let mut out = GzEncoder::new(Vec::new(), Compression::default());
    out.write_all(&json).and_then(|_| out.finish()).map_err(|e| Error::Backup(e.to_string()))
}

fn decode(bytes: &[u8]) -> Result<Items> {
    let bad = |e: &dyn ToString| Error::Backup(e.to_string());
    let mut json = Vec::new();
    GzDecoder::new(bytes).read_to_end(&mut json).map_err(|e| bad(&e))?;
    let file: File = serde_json::from_slice(&json).map_err(|e| bad(&e))?;
    if file.app != APP || file.version != VERSION {
        return Err(bad(&"not a backup this version reads"));
    }
    Ok(file.items)
}

/// What other devices deleted for good stays deleted for those that haven't seen it yet.
fn with_old_deletions(mut now: Items, remote: Option<&Items>) -> Items {
    let here: HashSet<(&str, &str)> = now.wallets.iter().map(|w| ("wallet", w.uid.as_str())).chain(now.entries.iter().map(|e| ("entry", e.uid.as_str()))).collect();
    let mut all: HashMap<(String, String), Deleted> = HashMap::new();
    for d in now.deleted.iter().chain(remote.iter().flat_map(|r| &r.deleted)) {
        let key = (d.kind.clone(), d.uid.clone());
        if !here.contains(&(d.kind.as_str(), d.uid.as_str())) && all.get(&key).is_none_or(|old| old.deleted_at < d.deleted_at) {
            all.insert(key, d.clone());
        }
    }
    now.deleted = all.into_values().collect();
    now
}

fn sorted(items: &Items) -> Items {
    let mut items = items.clone();
    // An older app's file has no notes. That is only worth a new upload when there is one to add.
    for e in &mut items.entries {
        e.note_uid.get_or_insert_default();
        e.note_title.get_or_insert_default();
    }
    items.wallets.sort_by(|a, b| a.uid.cmp(&b.uid));
    items.entries.sort_by(|a, b| a.uid.cmp(&b.uid));
    items.deleted.sort_by(|a, b| (&a.kind, &a.uid).cmp(&(&b.kind, &b.uid)));
    items
}

impl Store {
    /// Makes what is remembered about Drive the signed-in account's.
    fn claim_drive(&mut self) -> Result<Option<String>> {
        let Some(email) = self.account()?.and_then(|a| a.profile.email) else { return Ok(None) };
        if self.settings()?.get(OWNER).and_then(|o| o.as_str()) != Some(&email) {
            self.forget_side(DRIVE)?;
            self.put_setting(OWNER, &email.clone().into())?;
        }
        Ok(Some(email))
    }

    pub(crate) fn forget_drive_status(&mut self) -> Result<()> {
        self.db.execute("DELETE FROM settings WHERE key IN (?1, ?2)", [LAST_BACKUP, PAUSED])?;
        Ok(())
    }

    pub fn pause_auto_backup(&mut self) -> Result<()> {
        self.put_setting(PAUSED, &true.into())
    }
}

fn claim(db: &impl Db) -> std::result::Result<i64, SyncError> {
    let (now, owner) = db.run(|s| Ok((s.now(), s.claim_drive()?)))?;
    owner.map(|_| now).ok_or(SyncError::Stopped)
}

fn read(drive: &impl Drive) -> std::result::Result<Option<Items>, SyncError> {
    Ok(drive.read(NAME)?.map(|bytes| decode(&bytes)).transpose()?)
}

pub fn back_up(db: &impl Db, drive: &impl Drive) -> std::result::Result<DriveOutcome, SyncError> {
    let started = claim(db)?;
    let remote = read(drive)?;
    let (added, updated) = match &remote {
        Some(items) => db.run(|s| s.merge(DRIVE, items.clone(), &HashSet::new()))?,
        None => (0, 0),
    };
    let now = with_old_deletions(db.run(|s| s.items(DRIVE, true))?, remote.as_ref());
    let up_to_date = remote.as_ref().is_some_and(|r| sorted(r) == sorted(&now));
    if up_to_date {
        drive.delete_older(NAME)?;
    } else {
        drive.replace(NAME, &encode(&now, started)?, "application/gzip")?;
    }
    let csv = db.run(|s| {
        // Deletions stay on record until a later backup finds them in Drive: another device may be writing it right now.
        s.record_sent(DRIVE, &Items { deleted: vec![], ..now })?;
        s.put_setting(LAST_BACKUP, &started.into())?;
        s.put_setting(PAUSED, &false.into())?;
        Ok(encode_csv(&s.export()?))
    })?;
    let sheet_failed = drive.write_sheet(FOLDER, SHEET, csv.trim_start_matches('\u{feff}'), !up_to_date).is_err();
    Ok(DriveOutcome::BackedUp { up_to_date, added, updated, sheet_failed })
}

pub fn restore(db: &impl Db, drive: &impl Drive, mode: RestoreMode) -> std::result::Result<DriveOutcome, SyncError> {
    claim(db)?;
    let Some(items) = read(drive)? else { return Ok(DriveOutcome::NoBackup) };
    Ok(match mode {
        RestoreMode::Merge => {
            let (added, updated) = db.run(|s| s.merge(DRIVE, items, &HashSet::new()))?;
            DriveOutcome::Restored { added, updated }
        }
        RestoreMode::Replace => {
            db.run(|s| s.replace_with(DRIVE, items))?;
            DriveOutcome::Replaced
        }
    })
}

/// The same as `back_up`, but pauses instead of failing when only the person can help.
pub fn auto_backup(db: &impl Db, drive: &impl Drive) -> AutoResult {
    let needs_person = match back_up(db, drive) {
        Ok(_) => return AutoResult::Done,
        Err(SyncError::Stopped) => return AutoResult::Skipped,
        Err(SyncError::Http(HttpError::Status { status: 401 | 403, .. })) | Err(SyncError::Store(Error::Backup(_))) => true,
        Err(_) => false,
    };
    if !needs_person {
        return AutoResult::Retry;
    }
    db.run(|s| s.pause_auto_backup()).map_or(AutoResult::Skipped, |_| AutoResult::Paused)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;
    use crate::account::{sign_in, Profile};
    use crate::net_stub::NoServer;
    use crate::sync::tests::{Device, FakeServer};

    #[derive(Default)]
    struct FakeDrive {
        file: RefCell<Option<Vec<u8>>>,
        sheet: RefCell<Option<String>>,
        uploads: Cell<usize>,
        fail: Cell<Option<u16>>,
        before_upload: RefCell<Option<Box<dyn FnOnce()>>>,
    }

    impl FakeDrive {
        fn check(&self) -> Http<()> {
            self.fail.get().map_or(Ok(()), |status| Err(HttpError::Status { status, code: None }))
        }
    }

    impl Drive for FakeDrive {
        fn read(&self, _: &str) -> Http<Option<Vec<u8>>> {
            self.check()?;
            Ok(self.file.borrow().clone())
        }
        fn replace(&self, _: &str, bytes: &[u8], _: &str) -> Http<()> {
            let before = self.before_upload.borrow_mut().take();
            if let Some(run) = before {
                run();
            }
            *self.file.borrow_mut() = Some(bytes.to_vec());
            self.uploads.set(self.uploads.get() + 1);
            Ok(())
        }
        fn delete_older(&self, _: &str) -> Http<()> {
            Ok(())
        }
        fn write_sheet(&self, _: &str, _: &str, csv: &str, changed: bool) -> Http<()> {
            if changed || self.sheet.borrow().is_none() {
                *self.sheet.borrow_mut() = Some(csv.into());
            }
            Ok(())
        }
    }

    fn device() -> Device {
        let d = Device::new(&Rc::new(FakeServer::default()), 1_000);
        as_account(&d, "mia@example.com");
        d
    }
    fn as_account(d: &Device, email: &str) {
        sign_in(&d.db, None::<&NoServer>, "t", &Profile { name: None, email: Some(email.into()) }).unwrap();
    }
    fn backed_up(d: &Device, drive: &FakeDrive) -> (bool, usize) {
        match back_up(&d.db, drive).unwrap() {
            DriveOutcome::BackedUp { up_to_date, added, .. } => (up_to_date, added),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn each_backup_keeps_the_other_devices_entries() {
        let (drive, a, b) = (FakeDrive::default(), device(), device());
        a.add("Tea", "Cash");
        assert_eq!(backed_up(&a, &drive), (false, 0));
        b.add("Rice", "Cash");
        assert_eq!(backed_up(&b, &drive), (false, 1));
        assert_eq!(backed_up(&a, &drive), (true, 1));
        assert_eq!((a.state(), drive.uploads.get()), (b.state(), 2));
        assert!(drive.sheet.borrow().as_ref().unwrap().contains("Rice"));
    }

    #[test]
    fn deletions_last_even_when_backups_overlap() {
        let (drive, a, b) = (Rc::new(FakeDrive::default()), Rc::new(device()), device());
        a.add("Tea", "Cash");
        backed_up(&a, &drive);
        backed_up(&b, &drive);
        a.at(2_000).erase("Tea");
        b.add("Rice", "Cash");
        let (other, same) = (a.clone(), drive.clone());
        *drive.before_upload.borrow_mut() = Some(Box::new(move || {
            backed_up(&other, &same);
        }));
        backed_up(&b, &drive);
        backed_up(&a, &drive);
        backed_up(&b, &drive);
        assert_eq!((a.state().1, b.state().1), (vec!["Rice".to_string()], vec!["Rice".to_string()]));
    }

    #[test]
    fn replacing_matches_the_backup_and_reaches_synced_devices() {
        let server = Rc::new(FakeServer::default());
        let (drive, a, b) = (FakeDrive::default(), Device::new(&server, 1_000), Device::new(&server, 1_000));
        as_account(&a, "mia@example.com");
        a.add("Tea", "Cash");
        backed_up(&a, &drive);
        a.at(2_000).edit("Tea", 900);
        a.add("Later", "Cash");
        a.sync();
        b.sync();
        a.at(3_000);
        assert_eq!(restore(&a.db, &drive, RestoreMode::Replace).unwrap(), DriveOutcome::Replaced);
        a.sync();
        b.sync();
        assert_eq!((a.state(), b.state().1, b.entry("Tea").amount), (b.state(), vec!["Tea".to_string()], 100));
    }

    #[test]
    fn a_backup_from_an_older_app_takes_no_note_away() {
        let (drive, a, b) = (FakeDrive::default(), device(), device());
        a.add("Food", "Cash");
        a.name_note("Food", "n", "Bagan trip");
        backed_up(&a, &drive);
        assert_eq!(backed_up(&b, &drive), (true, 1));
        assert_eq!(b.entry("Food").note_title, "Bagan trip");

        let strip = || {
            let mut items = decode(drive.file.borrow().as_ref().unwrap()).unwrap();
            for e in &mut items.entries {
                (e.note_uid, e.note_title) = (None, None);
            }
            *drive.file.borrow_mut() = Some(encode(&items, 1).unwrap());
        };
        strip();
        restore(&a.db, &drive, RestoreMode::Merge).unwrap();
        restore(&a.db, &drive, RestoreMode::Replace).unwrap();
        assert_eq!((a.entry("Food").note_uid.as_str(), a.entry("Food").note_title.as_str()), ("n", "Bagan trip"));

        assert_eq!(backed_up(&b, &drive), (false, 0));
        b.at(2_000).name_note("Food", "", "");
        backed_up(&b, &drive);
        strip();
        assert_eq!(backed_up(&b, &drive), (true, 0));
    }

    #[test]
    fn a_new_device_restores_everything() {
        let (drive, a, b) = (FakeDrive::default(), device(), device());
        assert_eq!(restore(&b.db, &drive, RestoreMode::Merge).unwrap(), DriveOutcome::NoBackup);
        a.add("Tea", "Cash");
        a.edit("Tea", 250);
        backed_up(&a, &drive);
        assert_eq!(restore(&b.db, &drive, RestoreMode::Merge).unwrap(), DriveOutcome::Restored { added: 1, updated: 0 });
        assert_eq!((b.entry("Tea").amount, b.entry("Tea").history.len()), (250, 1));
    }

    #[test]
    fn another_account_starts_over_and_signing_out_clears_the_status() {
        let (drive, a) = (FakeDrive::default(), device());
        a.add("Tea", "Cash");
        backed_up(&a, &drive);
        assert_eq!(a.with(|s| s.settings())[LAST_BACKUP], 1_000);
        a.with(|s| s.sign_out());
        assert!(!a.with(|s| s.settings()).contains_key(LAST_BACKUP));
        assert!(matches!(back_up(&a.db, &drive), Err(SyncError::Stopped)));
        a.erase("Tea");
        as_account(&a, "max@example.com");
        let theirs = FakeDrive::default();
        backed_up(&a, &theirs);
        assert!(decode(theirs.file.borrow().as_ref().unwrap()).unwrap().deleted.is_empty());
    }

    #[test]
    fn automatic_backup_pauses_only_when_the_person_is_needed() {
        let (drive, a) = (FakeDrive::default(), device());
        let paused = || a.with(|s| s.settings()).get(PAUSED) == Some(&true.into());
        drive.fail.set(Some(503));
        assert_eq!((auto_backup(&a.db, &drive), paused()), (AutoResult::Retry, false));
        drive.fail.set(Some(401));
        assert_eq!((auto_backup(&a.db, &drive), paused()), (AutoResult::Paused, true));
        drive.fail.set(None);
        assert_eq!((auto_backup(&a.db, &drive), paused()), (AutoResult::Done, false));
        *drive.file.borrow_mut() = Some(b"damaged".to_vec());
        assert_eq!((auto_backup(&a.db, &drive), drive.uploads.get()), (AutoResult::Paused, 1));
    }

    #[test]
    fn reads_the_android_apps_file() {
        let json = r#"{"since":0,"wallets":[{"uid":"default","name":"Cash","emoji":"💵","currency":"MMK","changedAt":0}],"entries":[{"uid":"e","walletUid":"default","type":"IN","amount":5,"note":"x","timestamp":1,"amountHistory":[],"changedAt":3,"deletedAt":null}],"deleted":[],"settings":null,"app":"kashy-drive","version":1,"exportedAt":9}"#;
        let mut out = GzEncoder::new(Vec::new(), Compression::default());
        out.write_all(json.as_bytes()).unwrap();
        let items = decode(&out.finish().unwrap()).unwrap();
        assert_eq!((items.wallets.len(), items.entries[0].uid.as_str()), (1, "e"));
        assert_eq!(decode(&encode(&items, 1).unwrap()).unwrap(), items);
    }
}
