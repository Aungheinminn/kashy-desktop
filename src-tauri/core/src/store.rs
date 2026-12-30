use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

const DELETED_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// The wallet every install starts with, so a new device's empty one becomes the account's instead of a second.
pub(crate) const DEFAULT_WALLET_UID: &str = "default";
/// The version of the default wallet while nobody has touched it: older than any change.
pub(crate) const UNTOUCHED: i64 = 0;

/// Settings that follow the account through sync, by the names the Android app uses. The rest stay on this PC.
pub(crate) const SYNCED_SETTINGS: [&str; 9] =
    ["theme", "language", "shortAmounts", "kyatLabel", "digitGrouping", "myanmarDigits", "totalCurrency", "rateUSD", "rateJPY"];
pub(crate) const SYNCED_CHANGED_AT: &str = "syncedChangedAt";
/// Synced settings only a newer version knows, kept so this one doesn't erase them for the other devices.
pub(crate) const SYNCED_UNKNOWN: &str = "syncedUnknown";

/// `uid` names a row across devices, since `id` is only unique on one. `changedAt` moves for every change, which is
/// what merging needs. Amounts are hundredths in every currency. `history` is the entry's earlier amounts as JSON,
/// oldest first.
///
/// `synced` holds each item as the server last had it: a row here whose `changedAt` differs has changes to send, and
/// one with nothing left here was deleted for good since. `sync_meta` survives signing out so the same account carries
/// on after. `account` is encrypted for this Windows account.
const SCHEMA_1: &str = "
CREATE TABLE wallets (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    emoji TEXT NOT NULL,
    currency TEXT NOT NULL,
    uid TEXT NOT NULL UNIQUE,
    changedAt INTEGER NOT NULL
);
CREATE TABLE entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    walletId INTEGER NOT NULL REFERENCES wallets(id) ON DELETE CASCADE,
    type TEXT NOT NULL,
    amount INTEGER NOT NULL,
    note TEXT NOT NULL,
    timestamp INTEGER NOT NULL,
    history TEXT NOT NULL DEFAULT '[]',
    deletedAt INTEGER,
    uid TEXT NOT NULL UNIQUE,
    changedAt INTEGER NOT NULL
);
CREATE INDEX entries_wallet ON entries(walletId);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE synced (
    kind TEXT NOT NULL,
    uid TEXT NOT NULL,
    changedAt INTEGER NOT NULL,
    PRIMARY KEY (kind, uid)
);
CREATE TABLE sync_meta (
    id INTEGER PRIMARY KEY CHECK (id = 0),
    cursor INTEGER NOT NULL,
    lastSyncAt INTEGER NOT NULL,
    settingsAt INTEGER NOT NULL,
    userId TEXT
);
CREATE TABLE account (id INTEGER PRIMARY KEY CHECK (id = 0), sealed TEXT NOT NULL);
INSERT INTO wallets (id, name, emoji, currency, uid, changedAt) VALUES (1, 'Cash', '💵', 'MMK', 'default', 0);
";

/// The Notenest note an entry was added from. Notenest reads these columns itself, and tells they are there by the
/// version being at least 2.
const SCHEMA_2: &str = "
ALTER TABLE entries ADD COLUMN noteUid TEXT NOT NULL DEFAULT '';
ALTER TABLE entries ADD COLUMN noteTitle TEXT NOT NULL DEFAULT '';
";

/// Each brings the database one version on. Only ever add to the end.
const MIGRATIONS: [&str; 2] = [SCHEMA_1, SCHEMA_2];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("this data was saved by a newer version of Kashy")]
    NewerSchema,
    #[error("encryption: {0}")]
    Crypto(&'static str),
    /// Something the screens shouldn't have allowed.
    #[error("{0}")]
    Invalid(&'static str),
    /// Not a backup this version can read.
    #[error("backup: {0}")]
    Backup(String),
    #[error("inbox: {0}")]
    Inbox(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Encryption only this Windows account can undo.
pub trait Protect: Send {
    fn protect(&self, plain: &[u8]) -> Option<Vec<u8>>;
    fn unprotect(&self, sealed: &[u8]) -> Option<Vec<u8>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Currency {
    Mmk,
    Usd,
    Jpy,
}

impl Currency {
    pub fn name(self) -> &'static str {
        match self {
            Currency::Mmk => "MMK",
            Currency::Usd => "USD",
            Currency::Jpy => "JPY",
        }
    }
    pub fn parse(name: &str) -> Option<Currency> {
        [Currency::Mmk, Currency::Usd, Currency::Jpy].into_iter().find(|c| c.name().eq_ignore_ascii_case(name))
    }
    pub(crate) fn decimals(self) -> usize {
        if self == Currency::Usd { 2 } else { 0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum EntryType {
    In,
    Out,
}

impl EntryType {
    pub fn name(self) -> &'static str {
        if self == EntryType::In { "IN" } else { "OUT" }
    }
}

/// An amount an entry had until `changed_at`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AmountChange {
    pub amount: i64,
    pub changed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Wallet {
    pub id: i64,
    pub name: String,
    pub emoji: String,
    pub currency: Currency,
    #[serde(skip)]
    pub uid: String,
    #[serde(skip)]
    pub changed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: i64,
    pub wallet_id: i64,
    #[serde(rename = "type")]
    pub kind: EntryType,
    pub amount: i64,
    pub note: String,
    pub timestamp: i64,
    pub history: Vec<AmountChange>,
    pub deleted_at: Option<i64>,
    #[serde(skip)]
    pub uid: String,
    #[serde(skip)]
    pub changed_at: i64,
    /// The Notenest note it was added from, or empty.
    #[serde(skip)]
    pub note_uid: String,
    /// Empty while that note is locked, too.
    pub note_title: String,
}

/// What the entry form holds. Without an `id` it is a new entry.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewEntry {
    pub id: Option<i64>,
    pub wallet_id: i64,
    #[serde(rename = "type")]
    pub kind: EntryType,
    pub amount: i64,
    pub note: String,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Snapshot {
    pub wallets: Vec<Wallet>,
    pub entries: Vec<Entry>,
    pub settings: Map<String, Value>,
}

pub struct Store {
    pub(crate) db: Connection,
    pub(crate) protect: Box<dyn Protect>,
    clock: Box<dyn Fn() -> i64 + Send>,
}

fn unknown(what: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, format!("unknown {what}").into())
}

fn wallet(r: &Row) -> rusqlite::Result<Wallet> {
    let currency: String = r.get("currency")?;
    Ok(Wallet {
        id: r.get("id")?,
        name: r.get("name")?,
        emoji: r.get("emoji")?,
        currency: Currency::parse(&currency).ok_or_else(|| unknown("currency"))?,
        uid: r.get("uid")?,
        changed_at: r.get("changedAt")?,
    })
}

pub(crate) fn entry(r: &Row) -> rusqlite::Result<Entry> {
    let kind: String = r.get("type")?;
    let history: String = r.get("history")?;
    Ok(Entry {
        id: r.get("id")?,
        wallet_id: r.get("walletId")?,
        kind: if kind == "IN" { EntryType::In } else { EntryType::Out },
        amount: r.get("amount")?,
        note: r.get("note")?,
        timestamp: r.get("timestamp")?,
        history: serde_json::from_str(&history).map_err(|_| unknown("history"))?,
        deleted_at: r.get("deletedAt")?,
        uid: r.get("uid")?,
        changed_at: r.get("changedAt")?,
        note_uid: r.get("noteUid")?,
        note_title: r.get("noteTitle")?,
    })
}

pub(crate) fn wallets(db: &Connection) -> Result<Vec<Wallet>> {
    Ok(db.prepare_cached("SELECT * FROM wallets ORDER BY id")?.query_map([], wallet)?.collect::<rusqlite::Result<_>>()?)
}

/// Including those in Recently deleted.
pub(crate) fn entries(db: &Connection) -> Result<Vec<Entry>> {
    Ok(db.prepare_cached("SELECT * FROM entries ORDER BY timestamp DESC, id DESC")?.query_map([], entry)?.collect::<rusqlite::Result<_>>()?)
}

/// Inserts, or replaces the row with the same `id`. An `id` of 0 is a new row. Returns the id.
pub(crate) fn put_entry(db: &Connection, e: &Entry) -> Result<i64> {
    db.prepare_cached(
        "INSERT INTO entries (id, walletId, type, amount, note, timestamp, history, deletedAt, uid, changedAt, noteUid, noteTitle)
         VALUES (NULLIF(?1, 0), ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(id) DO UPDATE SET walletId = excluded.walletId, type = excluded.type, amount = excluded.amount, note = excluded.note,
             timestamp = excluded.timestamp, history = excluded.history, deletedAt = excluded.deletedAt, changedAt = excluded.changedAt,
             noteUid = excluded.noteUid, noteTitle = excluded.noteTitle",
    )?
    .execute(params![
        e.id,
        e.wallet_id,
        e.kind.name(),
        e.amount,
        e.note,
        e.timestamp,
        serde_json::to_string(&e.history)?,
        e.deleted_at,
        e.uid,
        e.changed_at,
        e.note_uid,
        e.note_title
    ])?;
    Ok(if e.id == 0 { db.last_insert_rowid() } else { e.id })
}

pub(crate) fn put_wallet(db: &Connection, w: &Wallet) -> Result<i64> {
    db.execute(
        "INSERT INTO wallets (id, name, emoji, currency, uid, changedAt) VALUES (NULLIF(?1, 0), ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, emoji = excluded.emoji, currency = excluded.currency, changedAt = excluded.changedAt",
        params![w.id, w.name, w.emoji, w.currency.name(), w.uid, w.changed_at],
    )?;
    Ok(if w.id == 0 { db.last_insert_rowid() } else { w.id })
}

pub(crate) fn new_uid() -> String {
    Uuid::new_v4().to_string()
}

/// There is always a wallet to add entries to.
pub(crate) fn keep_a_wallet(db: &Connection, now: i64) -> Result<()> {
    if wallets(db)?.is_empty() {
        put_wallet(db, &Wallet { id: 0, name: "Cash".into(), emoji: "💵".into(), currency: Currency::Mmk, uid: new_uid(), changed_at: now })?;
    }
    Ok(())
}

impl Store {
    pub fn open(path: &Path, protect: Box<dyn Protect>) -> Result<Store> {
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        Store::with(Connection::open(path)?, protect, Box::new(now))
    }

    pub(crate) fn with(mut db: Connection, protect: Box<dyn Protect>, clock: Box<dyn Fn() -> i64 + Send>) -> Result<Store> {
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        let version: usize = db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
        if version > MIGRATIONS.len() {
            return Err(Error::NewerSchema);
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = db.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)?;
            tx.commit()?;
        }
        Ok(Store { db, protect, clock })
    }

    pub(crate) fn now(&self) -> i64 {
        (self.clock)()
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        Ok(Snapshot { wallets: wallets(&self.db)?, entries: entries(&self.db)?, settings: self.settings()? })
    }

    /// Returns false when a sync took the entry or its wallet away while the form was open.
    pub fn save_entry(&mut self, new: &NewEntry) -> Result<bool> {
        if new.amount <= 0 {
            return Err(Error::Invalid("the amount must be more than zero"));
        }
        let now = self.now();
        if !wallets(&self.db)?.iter().any(|w| w.id == new.wallet_id) {
            return Ok(false);
        }
        let base = match new.id {
            None => Entry {
                id: 0,
                wallet_id: new.wallet_id,
                kind: new.kind,
                amount: new.amount,
                note: String::new(),
                timestamp: 0,
                history: vec![],
                deleted_at: None,
                uid: new_uid(),
                changed_at: now - 1,
                note_uid: String::new(),
                note_title: String::new(),
            },
            Some(id) => match self.db.query_row("SELECT * FROM entries WHERE id = ?1", [id], entry).optional()? {
                Some(stored) => stored,
                None => return Ok(false),
            },
        };
        let mut history = base.history.clone();
        if base.amount != new.amount {
            history.push(AmountChange { amount: base.amount, changed_at: now });
        }
        put_entry(
            &self.db,
            &Entry { kind: new.kind, amount: new.amount, note: new.note.trim().into(), timestamp: new.timestamp, history, changed_at: now.max(base.changed_at + 1), ..base },
        )?;
        Ok(true)
    }

    fn change_deleted(&mut self, ids: &[i64], deleted: bool) -> Result<()> {
        let now = self.now();
        let tx = self.db.transaction()?;
        for id in ids {
            tx.execute("UPDATE entries SET deletedAt = ?2, changedAt = MAX(?3, changedAt + 1) WHERE id = ?1", params![id, deleted.then_some(now), now])?;
        }
        Ok(tx.commit()?)
    }

    /// Moves entries to Recently deleted.
    pub fn delete_entries(&mut self, ids: &[i64]) -> Result<()> {
        self.change_deleted(ids, true)
    }

    pub fn restore_entries(&mut self, ids: &[i64]) -> Result<()> {
        self.change_deleted(ids, false)
    }

    /// Only touches entries already in Recently deleted, so a stale id can never remove a live entry.
    pub fn delete_forever(&mut self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM entries WHERE id = ?1 AND deletedAt IS NOT NULL", [id])?;
        Ok(())
    }

    pub fn empty_deleted(&mut self) -> Result<()> {
        self.db.execute("DELETE FROM entries WHERE deletedAt IS NOT NULL", [])?;
        Ok(())
    }

    pub fn purge_expired(&mut self) -> Result<()> {
        self.db.execute("DELETE FROM entries WHERE deletedAt < ?1", [self.now() - DELETED_RETENTION_MS])?;
        Ok(())
    }

    pub fn create_wallet(&mut self, name: &str, emoji: &str, currency: Currency) -> Result<i64> {
        put_wallet(&self.db, &Wallet { id: 0, name: name.trim().into(), emoji: emoji.into(), currency, uid: new_uid(), changed_at: self.now() })
    }

    pub fn update_wallet(&mut self, id: i64, name: &str, emoji: &str) -> Result<()> {
        self.db.execute(
            "UPDATE wallets SET name = ?2, emoji = ?3, changedAt = MAX(?4, changedAt + 1) WHERE id = ?1",
            params![id, name.trim(), emoji, self.now()],
        )?;
        Ok(())
    }

    /// Its entries go with it. The last wallet is kept.
    pub fn delete_wallet(&mut self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM wallets WHERE id = ?1 AND (SELECT count(*) FROM wallets) > 1", [id])?;
        Ok(())
    }

    pub(crate) fn settings(&self) -> Result<Map<String, Value>> {
        let mut query = self.db.prepare_cached("SELECT key, value FROM settings")?;
        let rows = query.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        rows.map(|row| {
            let (key, value) = row?;
            Ok((key, serde_json::from_str(&value)?))
        })
        .collect()
    }

    pub(crate) fn put_setting(&self, key: &str, value: &Value) -> Result<()> {
        self.db.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", params![key, value.to_string()])?;
        Ok(())
    }

    /// Whether this PC syncs once the account may.
    pub fn sync_is_on(&self) -> Result<bool> {
        Ok(self.settings()?.get("syncOn") != Some(&Value::Bool(false)))
    }

    pub(crate) fn settings_version(&self) -> Result<i64> {
        Ok(self.settings()?.get(SYNCED_CHANGED_AT).and_then(Value::as_i64).unwrap_or(0))
    }

    pub fn set_setting(&mut self, key: &str, value: &Value) -> Result<()> {
        self.put_setting(key, value)?;
        if SYNCED_SETTINGS.contains(&key) {
            let version = self.now().max(self.settings_version()? + 1);
            self.put_setting(SYNCED_CHANGED_AT, &version.into())?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::Arc;

    use super::*;

    pub(crate) struct FakeProtect;

    impl Protect for FakeProtect {
        fn protect(&self, plain: &[u8]) -> Option<Vec<u8>> {
            Some(plain.iter().map(|b| b ^ 0x5a).collect())
        }
        fn unprotect(&self, sealed: &[u8]) -> Option<Vec<u8>> {
            self.protect(sealed)
        }
    }

    pub(crate) fn store(now: i64) -> (Store, Arc<AtomicI64>) {
        let clock = Arc::new(AtomicI64::new(now));
        let read = clock.clone();
        let store = Store::with(Connection::open_in_memory().unwrap(), Box::new(FakeProtect), Box::new(move || read.load(Ordering::SeqCst))).unwrap();
        (store, clock)
    }

    pub(crate) fn new_entry(wallet_id: i64, note: &str, amount: i64) -> NewEntry {
        NewEntry { id: None, wallet_id, kind: EntryType::Out, amount, note: note.into(), timestamp: 1 }
    }

    #[test]
    fn starts_with_a_cash_wallet() {
        let (s, _) = store(1_000);
        let w = &s.snapshot().unwrap().wallets[0];
        assert_eq!((w.name.as_str(), w.uid.as_str(), w.changed_at), ("Cash", DEFAULT_WALLET_UID, UNTOUCHED));
    }

    #[test]
    fn editing_an_amount_keeps_the_old_one() {
        let (mut s, clock) = store(1_000);
        s.save_entry(&new_entry(1, " Tea ", 100)).unwrap();
        let id = s.snapshot().unwrap().entries[0].id;
        clock.store(2_000, Ordering::SeqCst);
        s.save_entry(&NewEntry { id: Some(id), ..new_entry(1, "Tea", 250) }).unwrap();
        s.save_entry(&NewEntry { id: Some(id), ..new_entry(1, "Green tea", 250) }).unwrap();
        let e = &s.snapshot().unwrap().entries[0];
        assert_eq!((e.note.as_str(), e.amount, e.changed_at), ("Green tea", 250, 2_001));
        assert_eq!(e.history, [AmountChange { amount: 100, changed_at: 2_000 }]);
        assert!(s.save_entry(&new_entry(1, "", 0)).is_err());
        assert!(!s.save_entry(&new_entry(99, "", 1)).unwrap());
    }

    #[test]
    fn deleted_entries_can_come_back_for_thirty_days() {
        let (mut s, clock) = store(1_000);
        s.save_entry(&new_entry(1, "Tea", 100)).unwrap();
        s.save_entry(&new_entry(1, "Rice", 100)).unwrap();
        let ids: Vec<i64> = s.snapshot().unwrap().entries.iter().map(|e| e.id).collect();
        s.delete_forever(ids[0]).unwrap();
        assert_eq!(s.snapshot().unwrap().entries.len(), 2);
        s.delete_entries(&ids).unwrap();
        s.restore_entries(&ids[..1]).unwrap();
        clock.store(1_000 + DELETED_RETENTION_MS, Ordering::SeqCst);
        s.purge_expired().unwrap();
        assert_eq!(s.snapshot().unwrap().entries.len(), 2);
        clock.store(1_001 + DELETED_RETENTION_MS, Ordering::SeqCst);
        s.purge_expired().unwrap();
        assert_eq!(s.snapshot().unwrap().entries.iter().map(|e| e.id).collect::<Vec<_>>(), ids[..1]);
    }

    #[test]
    fn a_wallet_takes_its_entries_but_the_last_one_stays() {
        let (mut s, _) = store(1_000);
        let bank = s.create_wallet("Bank", "🏦", Currency::Usd).unwrap();
        s.save_entry(&new_entry(bank, "Rent", 100)).unwrap();
        s.delete_wallet(bank).unwrap();
        s.delete_wallet(1).unwrap();
        let now = s.snapshot().unwrap();
        assert_eq!((now.wallets.len(), now.entries.len()), (1, 0));
    }

    #[test]
    fn only_shared_settings_count_as_a_change() {
        let (mut s, _) = store(1_000);
        s.set_setting("walletId", &3.into()).unwrap();
        assert_eq!(s.settings_version().unwrap(), 0);
        s.set_setting("theme", &"DARK".into()).unwrap();
        s.set_setting("theme", &"LIGHT".into()).unwrap();
        assert_eq!(s.settings_version().unwrap(), 1_001);
    }

    #[test]
    fn data_from_before_notes_opens_with_none_named() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA_1).unwrap();
        db.pragma_update(None, "user_version", 1).unwrap();
        db.execute("INSERT INTO entries (walletId, type, amount, note, timestamp, uid, changedAt) VALUES (1, 'OUT', 100, 'Tea', 1, 'e', 5)", []).unwrap();
        let s = Store::with(db, Box::new(FakeProtect), Box::new(|| 1_000)).unwrap();
        let e = &s.snapshot().unwrap().entries[0];
        assert_eq!((e.note.as_str(), e.amount, e.changed_at, e.note_uid.as_str(), e.note_title.as_str()), ("Tea", 100, 5, "", ""));
        assert_eq!(s.db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    }

    #[test]
    fn an_entry_keeps_its_note_through_edit_delete_and_restore() {
        let (mut s, _) = store(1_000);
        s.save_entry(&new_entry(1, "Food", 100)).unwrap();
        s.db.execute("UPDATE entries SET noteUid = 'n', noteTitle = 'Bagan trip'", []).unwrap();
        let id = s.snapshot().unwrap().entries[0].id;
        s.save_entry(&NewEntry { id: Some(id), ..new_entry(1, "Dinner", 250) }).unwrap();
        s.delete_entries(&[id]).unwrap();
        s.restore_entries(&[id]).unwrap();
        let e = &s.snapshot().unwrap().entries[0];
        assert_eq!((e.note.as_str(), e.note_uid.as_str(), e.note_title.as_str()), ("Dinner", "n", "Bagan trip"));
    }

    #[test]
    fn data_from_a_newer_version_is_left_alone() {
        let db = Connection::open_in_memory().unwrap();
        db.pragma_update(None, "user_version", 99).unwrap();
        assert!(matches!(Store::with(db, Box::new(FakeProtect), Box::new(|| 0)), Err(Error::NewerSchema)));
    }
}
