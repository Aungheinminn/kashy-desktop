//! Syncs wallets, entries and account settings with kashy-backend, as the Android app's ServerSync.kt does. Each sync
//! first pulls what changed since the stored cursor, then sends what changed here, and only then stores the new
//! cursor. The latest change to an item wins.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::account::{HttpError, Server};
use crate::store::{entries, keep_a_wallet, put_entry, put_wallet, wallets, AmountChange, Currency, Entry, EntryType, Error, Result, Store, Wallet};
use crate::store::{DEFAULT_WALLET_UID, SYNCED_CHANGED_AT, SYNCED_SETTINGS, SYNCED_UNKNOWN, UNTOUCHED};

const WALLET: &str = "wallet";
const ENTRY: &str = "entry";

/// What wallets and entries are kept the same with. What it last had is remembered in `synced` under these kinds, so
/// an item missing here can be told from one that is new there.
#[derive(Clone, Copy)]
pub(crate) struct Side {
    wallet: &'static str,
    entry: &'static str,
}
const SERVER: Side = Side { wallet: WALLET, entry: ENTRY };
pub(crate) const DRIVE: Side = Side { wallet: "drive-wallet", entry: "drive-entry" };

/// The server takes up to 4 MB a request; staying near half leaves room for slow connections.
const MAX_BATCH_BYTES: usize = 2_000_000;
const MAX_BATCH_ITEMS: usize = 1000;
/// Bigger than the server accepts in one request, even alone, so it is left on this PC.
const MAX_ITEM_BYTES: usize = 3_900_000;
const MAX_ROUNDS: usize = 5;
pub(crate) const MAX_NOTE_UID: usize = 64;
pub(crate) const MAX_NOTE_TITLE: usize = 200;
/// The years 1 to 9999, which is what the server can store.
const MIN_TIME: i64 = -62_135_596_800_000;
const MAX_TIME: i64 = 253_402_300_799_999;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Http(#[from] HttpError),
    #[error(transparent)]
    Store(#[from] Error),
    /// Signed out, or switched off, while it was running.
    #[error("sync was stopped")]
    Stopped,
}

type Synced<T> = std::result::Result<T, SyncError>;

/// The store, borrowed one step at a time so entries keep saving while a sync waits for the network.
pub trait Db {
    fn run<T>(&self, step: impl FnOnce(&mut Store) -> Result<T>) -> Synced<T>;
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncInfo {
    pub last_sync_at: Option<i64>,
    /// Whether anything here has changed that the server doesn't have.
    pub has_changes: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteWallet {
    pub(crate) uid: String,
    name: String,
    emoji: String,
    currency: Currency,
    pub(crate) changed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteEntry {
    pub(crate) uid: String,
    wallet_uid: String,
    #[serde(rename = "type")]
    kind: EntryType,
    amount: i64,
    note: String,
    timestamp: i64,
    amount_history: Vec<AmountChange>,
    pub(crate) changed_at: i64,
    deleted_at: Option<i64>,
    /// These two are missing from a server or a backup older than they are, which doesn't mean the entry has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) note_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) note_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Deleted {
    pub(crate) kind: String,
    pub(crate) uid: String,
    pub(crate) deleted_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteSettings {
    values: Map<String, Value>,
    changed_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Items {
    #[serde(default)]
    pub(crate) wallets: Vec<RemoteWallet>,
    #[serde(default)]
    pub(crate) entries: Vec<RemoteEntry>,
    #[serde(default)]
    pub(crate) deleted: Vec<Deleted>,
    #[serde(default)]
    pub(crate) settings: Option<RemoteSettings>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Request {
    since: i64,
    #[serde(flatten)]
    items: Items,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Response {
    cursor: i64,
    more: bool,
    #[serde(flatten)]
    items: Items,
}

impl Items {
    fn count(&self) -> usize {
        self.wallets.len() + self.entries.len() + self.deleted.len()
    }
    fn is_empty(&self) -> bool {
        self.count() == 0 && self.settings.is_none()
    }
    /// The next page of the same answer. An item in both keeps its later copy.
    fn extend(&mut self, next: Items) {
        fn join<T>(all: &mut Vec<T>, next: Vec<T>, key: impl Fn(&T) -> String) {
            let newer: HashSet<String> = next.iter().map(&key).collect();
            all.retain(|item| !newer.contains(&key(item)));
            all.extend(next);
        }
        join(&mut self.wallets, next.wallets, |w| w.uid.clone());
        join(&mut self.entries, next.entries, |e| e.uid.clone());
        join(&mut self.deleted, next.deleted, |d| format!("{}:{}", d.kind, d.uid));
        self.settings = next.settings.or(self.settings.take());
    }
}

/// Splits `all` into requests of at most `max_bytes` of JSON: deletions and wallets first, so an entry never arrives
/// before its wallet. The settings go with the first.
fn batches(all: Items, max_bytes: usize) -> Result<Vec<Items>> {
    struct Packer {
        out: Vec<Items>,
        now: Items,
        size: usize,
        max: usize,
    }
    impl Packer {
        fn add(&mut self, bytes: usize, put: impl FnOnce(&mut Items)) {
            if bytes > MAX_ITEM_BYTES {
                return;
            }
            if self.now.count() > 0 && (self.size + bytes > self.max || self.now.count() >= MAX_BATCH_ITEMS) {
                self.out.push(std::mem::take(&mut self.now));
                self.size = 0;
            }
            put(&mut self.now);
            self.size += bytes;
        }
    }
    let mut p = Packer { out: vec![], now: Items { settings: all.settings, ..Default::default() }, size: 0, max: max_bytes };
    for d in all.deleted {
        p.add(serde_json::to_string(&d)?.len() + 1, |b| b.deleted.push(d));
    }
    for w in all.wallets {
        p.add(serde_json::to_string(&w)?.len() + 1, |b| b.wallets.push(w));
    }
    for e in all.entries {
        p.add(serde_json::to_string(&e)?.len() + 1, |b| b.entries.push(e));
    }
    if !p.now.is_empty() {
        p.out.push(p.now);
    }
    Ok(p.out)
}

#[derive(Debug, Clone, Default)]
struct Meta {
    cursor: i64,
    last_sync_at: i64,
    settings_at: i64,
    user_id: Option<String>,
}

fn synced(db: &Connection, kind: &str) -> Result<HashMap<String, i64>> {
    Ok(db.prepare_cached("SELECT uid, changedAt FROM synced WHERE kind = ?1")?.query_map([kind], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
}

fn put_synced(db: &Connection, kind: &str, uid: &str, changed_at: i64) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO synced (kind, uid, changedAt) VALUES (?1, ?2, ?3)")?.execute(params![kind, uid, changed_at])?;
    Ok(())
}

fn drop_synced(db: &Connection, kind: &str, uid: &str) -> Result<()> {
    db.prepare_cached("DELETE FROM synced WHERE kind = ?1 AND uid = ?2")?.execute([kind, uid])?;
    Ok(())
}

// The server rejects a request with a NUL character anywhere, which would stop every sync after it.
pub(crate) fn without_nul(text: &str) -> String {
    text.replace('\0', "")
}

/// At most `max` characters, which is how the server counts them.
pub(crate) fn cut(text: &str, max: usize) -> String {
    without_nul(text).chars().take(max).collect()
}

impl Store {
    fn meta(&self) -> Result<Meta> {
        let row = |r: &rusqlite::Row| Ok(Meta { cursor: r.get(0)?, last_sync_at: r.get(1)?, settings_at: r.get(2)?, user_id: r.get(3)? });
        Ok(self.db.query_row("SELECT cursor, lastSyncAt, settingsAt, userId FROM sync_meta", [], row).optional()?.unwrap_or_default())
    }

    fn put_meta(&self, m: &Meta) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO sync_meta (id, cursor, lastSyncAt, settingsAt, userId) VALUES (0, ?1, ?2, ?3, ?4)",
            params![m.cursor, m.last_sync_at, m.settings_at, m.user_id],
        )?;
        Ok(())
    }

    /// Makes the sync state `user_id`'s. Kept when it already is, so whatever was deleted for good while signed out
    /// still goes up; otherwise it starts from the beginning.
    fn claim(&mut self, user_id: &str) -> Result<Meta> {
        let meta = self.meta()?;
        if meta.user_id.as_deref() == Some(user_id) {
            return Ok(meta);
        }
        self.forget_side(SERVER)?;
        let meta = Meta { user_id: Some(user_id.into()), ..Default::default() };
        self.put_meta(&meta)?;
        Ok(meta)
    }

    pub(crate) fn forget_sync(&mut self) -> Result<()> {
        self.forget_side(SERVER)?;
        self.db.execute("DELETE FROM sync_meta", [])?;
        Ok(())
    }

    /// Starts over with `side`, as if it had nothing yet.
    pub(crate) fn forget_side(&self, side: Side) -> Result<()> {
        self.db.execute("DELETE FROM synced WHERE kind IN (?1, ?2)", [side.wallet, side.entry])?;
        Ok(())
    }

    pub fn sync_info(&self) -> Result<SyncInfo> {
        let meta = self.meta()?;
        Ok(SyncInfo { last_sync_at: (meta.last_sync_at > 0).then_some(meta.last_sync_at), has_changes: !self.pending(meta.settings_at)?.is_empty() })
    }

    /// Everything that differs from what the server last had.
    fn pending(&self, settings_at: i64) -> Result<Items> {
        let version = self.settings_version()?;
        let settings = if version > settings_at { Some(RemoteSettings { values: self.synced_values()?, changed_at: version }) } else { None };
        Ok(Items { settings, ..self.items(SERVER, false)? })
    }

    /// What differs from what `side` last had, or `all` there is. Either way with a deletion for each item deleted for
    /// good that it still has.
    pub(crate) fn items(&self, side: Side, all: bool) -> Result<Items> {
        let (sent_wallets, sent_entries) = (synced(&self.db, side.wallet)?, synced(&self.db, side.entry)?);
        let (wallets, entries) = (wallets(&self.db)?, entries(&self.db)?);
        let uids: HashMap<i64, &str> = wallets.iter().map(|w| (w.id, w.uid.as_str())).collect();
        let here: HashSet<(&str, &str)> = wallets.iter().map(|w| (WALLET, w.uid.as_str())).chain(entries.iter().map(|e| (ENTRY, e.uid.as_str()))).collect();
        // Only the version it had goes, so a later edit from another device wins.
        let gone = |kind: &'static str, sent: &HashMap<String, i64>| -> Vec<Deleted> {
            sent.iter().filter(|(uid, _)| !here.contains(&(kind, uid.as_str()))).map(|(uid, at)| Deleted { kind: kind.into(), uid: uid.clone(), deleted_at: *at }).collect()
        };
        Ok(Items {
            deleted: [gone(WALLET, &sent_wallets), gone(ENTRY, &sent_entries)].concat(),
            wallets: wallets
                .iter()
                .filter(|w| all || sent_wallets.get(&w.uid) != Some(&w.changed_at))
                .map(|w| RemoteWallet { uid: w.uid.clone(), name: without_nul(&w.name), emoji: without_nul(&w.emoji), currency: w.currency, changed_at: w.changed_at })
                .collect(),
            entries: entries
                .iter()
                .filter(|e| all || sent_entries.get(&e.uid) != Some(&e.changed_at))
                .map(|e| RemoteEntry {
                    uid: e.uid.clone(),
                    wallet_uid: uids[&e.wallet_id].into(),
                    kind: e.kind,
                    amount: e.amount,
                    note: without_nul(&e.note),
                    timestamp: e.timestamp.clamp(MIN_TIME, MAX_TIME),
                    amount_history: e.history.iter().map(|c| AmountChange { amount: c.amount, changed_at: c.changed_at.clamp(0, MAX_TIME) }).collect(),
                    changed_at: e.changed_at,
                    deleted_at: e.deleted_at,
                    note_uid: Some(cut(&e.note_uid, MAX_NOTE_UID)),
                    note_title: Some(cut(&e.note_title, MAX_NOTE_TITLE)),
                })
                .collect(),
            settings: None,
        })
    }

    fn synced_values(&self) -> Result<Map<String, Value>> {
        let all = self.settings()?;
        let mut values = all.get(SYNCED_UNKNOWN).and_then(Value::as_object).cloned().unwrap_or_default();
        values.extend(all.into_iter().filter(|(key, _)| SYNCED_SETTINGS.contains(&key.as_str())));
        Ok(values)
    }

    pub(crate) fn record_sent(&mut self, side: Side, batch: &Items) -> Result<()> {
        let tx = self.db.transaction()?;
        for w in &batch.wallets {
            put_synced(&tx, side.wallet, &w.uid, w.changed_at)?;
        }
        for e in &batch.entries {
            put_synced(&tx, side.entry, &e.uid, e.changed_at)?;
        }
        for d in &batch.deleted {
            drop_synced(&tx, if d.kind == WALLET { side.wallet } else { side.entry }, &d.uid)?;
        }
        Ok(tx.commit()?)
    }

    /// Merges what `side` has. Items deleted for good here are left out unless another device changed them since.
    /// `sent` are the entries sent just before this. Returns how many entries were added, and how many updated.
    pub(crate) fn merge(&mut self, side: Side, items: Items, sent: &HashSet<String>) -> Result<(usize, usize)> {
        let now = self.now();
        let tx = self.db.transaction()?;
        apply_wallets(&tx, side, items.wallets)?;
        let counts = apply_entries(&tx, side, items.entries)?;
        apply_deleted(&tx, side, &items.deleted, sent, now)?;
        keep_a_wallet(&tx, now)?;
        tx.commit()?;
        Ok(counts)
    }

    /// Makes this PC hold exactly `items`. They count as changed now, so they also replace what other devices have
    /// once they sync.
    pub(crate) fn replace_with(&mut self, side: Side, items: Items) -> Result<()> {
        let now = self.now();
        let mine: HashMap<String, Entry> = entries(&self.db)?.into_iter().map(|e| (e.uid.clone(), e)).collect();
        let had: HashMap<String, i64> = wallets(&self.db)?.into_iter().map(|w| (w.uid, w.changed_at)).chain(mine.values().map(|e| (e.uid.clone(), e.changed_at))).collect();
        let version = |uid: &str, stored: i64| now.max(stored + 1).max(had.get(uid).map_or(0, |at| at + 1));
        self.forget_side(side)?;
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM wallets", [])?;
        apply_wallets(&tx, side, items.wallets.iter().map(|w| RemoteWallet { changed_at: version(&w.uid, w.changed_at), ..w.clone() }).collect())?;
        let entries = items.entries.iter().map(|e| {
            let mine = mine.get(&e.uid);
            RemoteEntry {
                changed_at: version(&e.uid, e.changed_at),
                note_uid: e.note_uid.clone().or_else(|| mine.map(|m| m.note_uid.clone())),
                note_title: e.note_title.clone().or_else(|| mine.map(|m| m.note_title.clone())),
                ..e.clone()
            }
        });
        apply_entries(&tx, side, entries.collect())?;
        keep_a_wallet(&tx, now)?;
        tx.commit()?;
        // What the other side has are the versions from before.
        self.record_sent(side, &Items { deleted: vec![], ..items })
    }

    /// Merges what the server sent, settings included.
    fn apply(&mut self, mut items: Items, sent: &HashSet<String>) -> Result<()> {
        let settings = items.settings.take();
        self.merge(SERVER, items, sent)?;
        if let Some(remote) = settings.filter(|s| s.changed_at > 0) {
            if remote.changed_at > self.settings_version()? {
                let (known, unknown): (Map<_, _>, Map<_, _>) = remote.values.into_iter().partition(|(key, _)| SYNCED_SETTINGS.contains(&key.as_str()));
                for (key, value) in &known {
                    self.put_setting(key, value)?;
                }
                self.put_setting(SYNCED_UNKNOWN, &unknown.into())?;
                self.put_setting(SYNCED_CHANGED_AT, &remote.changed_at.into())?;
            }
        }
        Ok(())
    }
}

fn apply_wallets(db: &Connection, side: Side, remote: Vec<RemoteWallet>) -> Result<()> {
    let had = synced(db, side.wallet)?;
    let here: HashMap<String, Wallet> = wallets(db)?.into_iter().map(|w| (w.uid.clone(), w)).collect();
    let mut taken = HashSet::new();
    for w in remote {
        let mine = here.get(&w.uid);
        if mine.is_none() && had.get(&w.uid) == Some(&w.changed_at) {
            continue;
        }
        if mine.is_none_or(|m| w.changed_at > m.changed_at) {
            put_wallet(db, &Wallet { id: mine.map_or(0, |m| m.id), name: w.name, emoji: w.emoji, currency: w.currency, uid: w.uid.clone(), changed_at: w.changed_at })?;
        }
        put_synced(db, side.wallet, &w.uid, w.changed_at)?;
        taken.insert(w.uid);
    }
    // The empty wallet a new install starts with would only clutter an account that has its own.
    if let Some(starter) = here.get(DEFAULT_WALLET_UID) {
        let untouched = starter.changed_at == UNTOUCHED && !had.contains_key(DEFAULT_WALLET_UID) && !taken.contains(DEFAULT_WALLET_UID);
        if !taken.is_empty() && untouched {
            db.execute("DELETE FROM wallets WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM entries WHERE walletId = ?1)", [starter.id])?;
        }
    }
    Ok(())
}

fn apply_entries(db: &Connection, side: Side, remote: Vec<RemoteEntry>) -> Result<(usize, usize)> {
    let (mut added, mut updated) = (0, 0);
    if remote.is_empty() {
        return Ok((0, 0));
    }
    let had = synced(db, side.entry)?;
    let here: HashMap<String, Entry> = entries(db)?.into_iter().map(|e| (e.uid.clone(), e)).collect();
    let ids: HashMap<String, i64> = wallets(db)?.into_iter().map(|w| (w.uid, w.id)).collect();
    for e in remote {
        // Its wallet was deleted here, which removes it from the server too once that is sent.
        let Some(&wallet_id) = ids.get(&e.wallet_uid) else { continue };
        let mine = here.get(&e.uid);
        if mine.is_none() && had.get(&e.uid) == Some(&e.changed_at) {
            continue;
        }
        put_synced(db, side.entry, &e.uid, e.changed_at)?;
        if mine.is_none_or(|m| e.changed_at > m.changed_at) {
            *(if mine.is_none() { &mut added } else { &mut updated }) += 1;
            let (id, note_uid, note_title) = mine.map(|m| (m.id, m.note_uid.clone(), m.note_title.clone())).unwrap_or_default();
            put_entry(
                db,
                &Entry {
                    id,
                    wallet_id,
                    kind: e.kind,
                    amount: e.amount,
                    note: e.note,
                    timestamp: e.timestamp,
                    history: e.amount_history,
                    deleted_at: e.deleted_at,
                    uid: e.uid,
                    changed_at: e.changed_at,
                    note_uid: e.note_uid.unwrap_or(note_uid),
                    note_title: e.note_title.unwrap_or(note_title),
                },
            )?;
        }
    }
    Ok((added, updated))
}

fn apply_deleted(db: &Connection, side: Side, deleted: &[Deleted], sent: &HashSet<String>, now: i64) -> Result<()> {
    if deleted.is_empty() {
        return Ok(());
    }
    for d in deleted.iter().filter(|d| d.kind == ENTRY) {
        db.execute("DELETE FROM entries WHERE uid = ?1 AND changedAt <= ?2", params![d.uid, d.deleted_at])?;
        drop_synced(db, side.entry, &d.uid)?;
    }
    let here: HashMap<String, Wallet> = wallets(db)?.into_iter().map(|w| (w.uid.clone(), w)).collect();
    let had = synced(db, side.entry)?;
    let left = entries(db)?;
    for d in deleted.iter().filter(|d| d.kind == WALLET) {
        if let Some(wallet) = here.get(&d.uid).filter(|w| w.changed_at <= d.deleted_at) {
            // Whoever deleted the wallet never saw these, so they and their wallet stay, everywhere.
            let unseen = left.iter().any(|e| e.wallet_id == wallet.id && e.deleted_at.is_none() && (had.get(&e.uid) != Some(&e.changed_at) || sent.contains(&e.uid)));
            if unseen {
                put_wallet(db, &Wallet { changed_at: now.max(d.deleted_at + 1), ..wallet.clone() })?;
            } else {
                db.execute("DELETE FROM wallets WHERE id = ?1", [wallet.id])?;
            }
        }
        drop_synced(db, side.wallet, &d.uid)?;
    }
    Ok(())
}

struct Run<'a, D, S> {
    db: &'a D,
    server: &'a S,
    token: &'a str,
    cursor: i64,
    settings_at: i64,
    sent: HashSet<String>,
}

impl<D: Db, S: Server> Run<'_, D, S> {
    fn post(&mut self, items: Items) -> Synced<Response> {
        let body = serde_json::to_string(&Request { since: self.cursor, items }).map_err(Error::from)?;
        let reply: Response = serde_json::from_str(&self.server.sync(self.token, &body)?).map_err(|e| HttpError::Format(e.to_string()))?;
        if reply.more && reply.cursor <= self.cursor {
            return Err(HttpError::Format("the sync cursor didn't move".into()).into());
        }
        self.cursor = reply.cursor;
        Ok(reply)
    }

    /// Sends `batch` and merges everything the server has after the cursor, however many pages that takes.
    fn exchange(&mut self, batch: Items) -> Synced<()> {
        let mut reply = self.post(batch.clone())?;
        self.db.run(|s| s.record_sent(SERVER, &batch))?;
        self.sent.extend(batch.entries.into_iter().map(|e| e.uid));
        if let Some(settings) = batch.settings {
            self.settings_at = self.settings_at.max(settings.changed_at);
        }
        let mut items = std::mem::take(&mut reply.items);
        while reply.more {
            reply = self.post(Items::default())?;
            items.extend(std::mem::take(&mut reply.items));
        }
        if let Some(settings) = &items.settings {
            self.settings_at = self.settings_at.max(settings.changed_at);
        }
        self.db.run(|s| s.apply(items, &self.sent))
    }
}

pub(crate) fn sync(db: &impl Db, server: &impl Server, token: &str, user_id: &str) -> Synced<()> {
    let (started, meta) = db.run(|s| Ok((s.now(), s.claim(user_id)?)))?;
    let mut run = Run { db, server, token, cursor: meta.cursor, settings_at: meta.settings_at, sent: HashSet::new() };
    run.exchange(Items::default())?;
    // Applying an answer can leave something new to send, such as a wallet kept for entries added offline.
    for _ in 0..MAX_ROUNDS {
        let settings_at = run.settings_at;
        let batches = db.run(|s| batches(s.pending(settings_at)?, MAX_BATCH_BYTES))?;
        if batches.is_empty() {
            break;
        }
        for batch in batches {
            run.exchange(batch)?;
        }
    }
    let done = Meta { cursor: run.cursor, last_sync_at: started, settings_at: run.settings_at, user_id: Some(user_id.into()) };
    db.run(|s| s.put_meta(&done))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::Arc;

    use super::*;
    use crate::account::{AuthMode, AuthSession, SyncAccess};
    use crate::store::tests::{new_entry, store};
    use crate::store::NewEntry;

    /// `POST /api/sync` in memory, following kashy-backend's pkg/cashsync/postgres.go for one user.
    #[derive(Default)]
    pub(crate) struct FakeServer {
        state: RefCell<State>,
        page: Option<usize>,
        /// Runs once, before the first request that sends an entry.
        before_entries: RefCell<Option<Box<dyn FnOnce()>>>,
        lose_answer: RefCell<bool>,
    }

    #[derive(Default)]
    struct State {
        seq: i64,
        wallets: BTreeMap<String, (i64, RemoteWallet)>,
        entries: BTreeMap<String, (i64, RemoteEntry)>,
        deleted: BTreeMap<(String, String), (i64, Deleted)>,
        settings: Option<(i64, RemoteSettings)>,
    }

    impl State {
        fn next(&mut self) -> i64 {
            self.seq += 1;
            self.seq
        }
        fn bury(&mut self, d: Deleted) {
            let key = (d.kind.clone(), d.uid.clone());
            if self.deleted.get(&key).is_none_or(|(_, old)| old.deleted_at < d.deleted_at) {
                let seq = self.next();
                self.deleted.insert(key, (seq, d));
            }
        }
        fn accepts(&mut self, kind: &str, uid: &str, at: i64, stored: Option<i64>) -> bool {
            let key = (kind.to_owned(), uid.to_owned());
            if self.deleted.get(&key).is_some_and(|(_, d)| d.deleted_at >= at) || stored.is_some_and(|s| s >= at) {
                return false;
            }
            self.deleted.remove(&key);
            true
        }
        fn write(&mut self, items: Items) {
            for d in items.deleted {
                self.bury(d.clone());
                if d.kind == ENTRY {
                    if self.entries.get(&d.uid).is_some_and(|(_, e)| e.changed_at <= d.deleted_at) {
                        self.entries.remove(&d.uid);
                    }
                    continue;
                }
                if self.wallets.get(&d.uid).is_some_and(|(_, w)| w.changed_at <= d.deleted_at) {
                    self.wallets.remove(&d.uid);
                }
                if !self.wallets.contains_key(&d.uid) {
                    let swept: Vec<RemoteEntry> = self.entries.values().filter(|(_, e)| e.wallet_uid == d.uid).map(|(_, e)| e.clone()).collect();
                    for e in swept {
                        self.entries.remove(&e.uid);
                        self.bury(Deleted { kind: ENTRY.into(), uid: e.uid, deleted_at: e.changed_at });
                    }
                }
            }
            for w in items.wallets {
                let stored = self.wallets.get(&w.uid).map(|(_, w)| w.changed_at);
                if self.accepts(WALLET, &w.uid, w.changed_at, stored) {
                    let seq = self.next();
                    self.wallets.insert(w.uid.clone(), (seq, w));
                }
            }
            for e in items.entries {
                let stored = self.entries.get(&e.uid).map(|(_, e)| e.changed_at);
                if self.accepts(ENTRY, &e.uid, e.changed_at, stored) {
                    let seq = self.next();
                    self.entries.insert(e.uid.clone(), (seq, e));
                }
            }
            if let Some(s) = items.settings.filter(|s| self.settings.as_ref().is_none_or(|(_, old)| old.changed_at < s.changed_at)) {
                let seq = self.next();
                self.settings = Some((seq, s));
            }
        }
        fn read(&self, since: i64, page: usize) -> Response {
            let mut seqs: Vec<i64> = self.wallets.values().map(|x| x.0).chain(self.entries.values().map(|x| x.0)).chain(self.deleted.values().map(|x| x.0)).chain(self.settings.iter().map(|x| x.0)).filter(|s| *s > since).collect();
            seqs.sort();
            let cursor = seqs.iter().take(page).last().copied().unwrap_or(since);
            fn pick<'a, T: Clone + 'a>(rows: impl Iterator<Item = &'a (i64, T)>, since: i64, to: i64) -> Vec<T> {
                rows.filter(|(s, _)| *s > since && *s <= to).map(|(_, x)| x.clone()).collect()
            }
            Response {
                cursor,
                more: seqs.len() > page,
                items: Items {
                    wallets: pick(self.wallets.values(), since, cursor),
                    entries: pick(self.entries.values(), since, cursor),
                    deleted: pick(self.deleted.values(), since, cursor),
                    settings: pick(self.settings.iter(), since, cursor).pop(),
                },
            }
        }
    }

    impl Server for FakeServer {
        fn authenticate(&self, _: &str, _: AuthMode) -> std::result::Result<AuthSession, HttpError> {
            unreachable!()
        }
        fn me(&self, _: &str) -> std::result::Result<SyncAccess, HttpError> {
            unreachable!()
        }
        fn delete_me(&self, _: &str) -> std::result::Result<(), HttpError> {
            unreachable!()
        }
        fn sync(&self, _: &str, body: &str) -> std::result::Result<String, HttpError> {
            let request: Request = serde_json::from_str(body).unwrap();
            if !request.items.entries.is_empty() {
                let before = self.before_entries.borrow_mut().take();
                if let Some(run) = before {
                    run();
                }
            }
            assert!(request.items.count() <= MAX_BATCH_ITEMS);
            let sends = !request.items.is_empty();
            self.state.borrow_mut().write(request.items);
            if sends && self.lose_answer.take() {
                return Err(HttpError::Network("connection lost".into()));
            }
            Ok(serde_json::to_string(&self.state.borrow().read(request.since, self.page.unwrap_or(500))).unwrap())
        }
    }

    pub(crate) struct FakeDb(pub(crate) RefCell<Store>);

    impl Db for FakeDb {
        fn run<T>(&self, step: impl FnOnce(&mut Store) -> Result<T>) -> Synced<T> {
            Ok(step(&mut self.0.borrow_mut())?)
        }
    }

    pub(crate) struct Device {
        pub(crate) db: FakeDb,
        clock: Arc<AtomicI64>,
        server: Rc<FakeServer>,
    }

    impl Device {
        pub(crate) fn new(server: &Rc<FakeServer>, now: i64) -> Device {
            let (store, clock) = store(now);
            Device { db: FakeDb(RefCell::new(store)), clock, server: server.clone() }
        }
        pub(crate) fn at(&self, now: i64) -> &Device {
            self.clock.store(now, Ordering::SeqCst);
            self
        }
        pub(crate) fn sync(&self) {
            sync(&self.db, &*self.server, "token", "me").unwrap();
        }
        pub(crate) fn with<T>(&self, f: impl FnOnce(&mut Store) -> Result<T>) -> T {
            f(&mut self.db.0.borrow_mut()).unwrap()
        }
        pub(crate) fn add(&self, note: &str, wallet: &str) {
            let id = self.wallet(wallet);
            assert!(self.with(|s| s.save_entry(&new_entry(id, note, 100))));
        }
        fn wallet(&self, name: &str) -> i64 {
            self.with(|s| s.snapshot()).wallets.iter().find(|w| w.name == name).unwrap().id
        }
        pub(crate) fn entry(&self, note: &str) -> Entry {
            self.with(|s| s.snapshot()).entries.into_iter().find(|e| e.note == note).unwrap()
        }
        pub(crate) fn edit(&self, note: &str, amount: i64) {
            let e = self.entry(note);
            self.with(|s| s.save_entry(&NewEntry { id: Some(e.id), amount, ..new_entry(e.wallet_id, note, amount) }));
        }
        pub(crate) fn name_note(&self, note: &str, uid: &str, title: &str) {
            let e = self.entry(note);
            let now = self.clock.load(Ordering::SeqCst);
            self.with(|s| put_entry(&s.db, &Entry { note_uid: uid.into(), note_title: title.into(), changed_at: now.max(e.changed_at + 1), ..e }));
        }
        pub(crate) fn erase(&self, note: &str) {
            let id = self.entry(note).id;
            self.with(|s| s.delete_entries(&[id]));
            self.with(|s| s.delete_forever(id));
        }
        /// Wallet names, then notes that aren't deleted.
        pub(crate) fn state(&self) -> (Vec<String>, Vec<String>) {
            let s = self.with(|s| s.snapshot());
            let mut wallets: Vec<String> = s.wallets.into_iter().map(|w| w.name).collect();
            let mut notes: Vec<String> = s.entries.into_iter().filter(|e| e.deleted_at.is_none()).map(|e| e.note).collect();
            wallets.sort();
            notes.sort();
            (wallets, notes)
        }
        pub(crate) fn waiting(&self) -> bool {
            self.with(|s| s.sync_info()).has_changes
        }
    }

    fn pair() -> (Rc<FakeServer>, Device, Device) {
        let server = Rc::new(FakeServer::default());
        let (a, b) = (Device::new(&server, 1_000), Device::new(&server, 1_000));
        (server, a, b)
    }

    fn state(wallets: &[&str], notes: &[&str]) -> (Vec<String>, Vec<String>) {
        (wallets.iter().map(|s| s.to_string()).collect(), notes.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn an_entry_reaches_the_other_device_with_its_history() {
        let (_, a, b) = pair();
        a.add("Tea", "Cash");
        a.at(2_000).edit("Tea", 250);
        assert!(a.waiting());
        a.sync();
        assert!(!a.waiting());
        b.sync();
        let e = b.entry("Tea");
        assert_eq!((e.amount, e.history), (250, vec![AmountChange { amount: 100, changed_at: 2_000 }]));
        assert_eq!(b.state(), state(&["Cash"], &["Tea"]));
        assert!(!b.waiting());
    }

    #[test]
    fn the_latest_edit_wins() {
        let (_, a, b) = pair();
        a.add("Tea", "Cash");
        a.sync();
        b.sync();
        a.at(2_000).edit("Tea", 200);
        b.at(3_000).edit("Tea", 300);
        b.sync();
        a.sync();
        b.sync();
        assert_eq!((a.entry("Tea").amount, b.entry("Tea").amount), (300, 300));
        assert!(!a.waiting() && !b.waiting());
    }

    #[test]
    fn deleting_for_good_follows_unless_edited_since() {
        let (_, a, b) = pair();
        a.add("Tea", "Cash");
        a.add("Rice", "Cash");
        a.sync();
        b.sync();
        a.at(2_000).erase("Tea");
        a.erase("Rice");
        b.at(3_000).edit("Rice", 900);
        a.sync();
        b.sync();
        a.sync();
        assert_eq!((a.state(), b.state()), (state(&["Cash"], &["Rice"]), state(&["Cash"], &["Rice"])));
    }

    #[test]
    fn a_deleted_wallet_goes_everywhere_but_stays_for_entries_nobody_saw() {
        let (_, a, b) = pair();
        for name in ["Bank", "Old"] {
            a.with(|s| s.create_wallet(name, "🏦", Currency::Mmk));
            a.add(&format!("in {name}"), name);
        }
        a.sync();
        b.sync();
        b.at(2_000).add("offline", "Bank");
        for name in ["Bank", "Old"] {
            let id = a.wallet(name);
            a.with(|s| s.delete_wallet(id));
        }
        a.sync();
        b.sync();
        a.sync();
        assert_eq!(a.state(), state(&["Bank", "Cash"], &["offline"]));
        assert_eq!(b.state(), a.state());
        assert!(!a.waiting() && !b.waiting());
    }

    #[test]
    fn a_wallet_deleted_while_an_entry_is_being_sent_stays_too() {
        let (server, a, b) = pair();
        a.with(|s| s.create_wallet("Bank", "🏦", Currency::Mmk));
        a.sync();
        b.sync();
        let id = a.wallet("Bank");
        a.with(|s| s.delete_wallet(id));
        b.at(2_000).add("just now", "Bank");
        let a = Rc::new(a);
        let other = a.clone();
        *server.before_entries.borrow_mut() = Some(Box::new(move || other.sync()));
        b.sync();
        a.sync();
        assert_eq!((a.state().1, b.state().1), (vec!["just now".to_string()], vec!["just now".to_string()]));
    }

    #[test]
    fn a_new_device_drops_its_empty_starter_wallet() {
        let (_, a, b) = pair();
        a.with(|s| s.create_wallet("Bank", "🏦", Currency::Mmk));
        a.with(|s| s.delete_wallet(1));
        a.sync();
        b.sync();
        assert_eq!(b.state(), state(&["Bank"], &[]));
        let c = Device::new(&a.server, 5_000);
        c.add("Tea", "Cash");
        c.sync();
        a.sync();
        assert_eq!(a.state(), state(&["Bank", "Cash"], &["Tea"]));
    }

    #[test]
    fn a_lost_answer_duplicates_nothing() {
        let (server, a, _) = pair();
        a.add("Tea", "Cash");
        *server.lose_answer.borrow_mut() = true;
        assert!(sync(&a.db, &*server, "token", "me").is_err());
        a.sync();
        assert_eq!(a.state().1, ["Tea"]);
        assert_eq!(server.state.borrow().entries.len(), 1);
        assert!(!a.waiting());
    }

    #[test]
    fn many_entries_go_in_batches_and_come_back_in_pages() {
        let server = Rc::new(FakeServer { page: Some(7), ..Default::default() });
        let (a, b) = (Device::new(&server, 1_000), Device::new(&server, 1_000));
        for i in 0..1_100 {
            a.add(&format!("n{i}"), "Cash");
        }
        a.sync();
        b.sync();
        assert_eq!(b.state().1.len(), 1_100);
        assert_eq!(a.state(), b.state());
    }

    #[test]
    fn deletions_made_while_signed_out_never_reach_another_account() {
        let (_, a, _) = pair();
        a.add("Tea", "Cash");
        a.sync();
        a.erase("Tea");
        a.add("Bread", "Cash");
        let other = FakeServer::default();
        sync(&a.db, &other, "token", "someone else").unwrap();
        assert!(other.state.borrow().deleted.is_empty());
        assert_eq!(other.state.borrow().entries.len(), 1);
    }

    #[test]
    fn settings_follow_the_latest_change_and_keep_what_only_newer_apps_know() {
        let (server, a, b) = pair();
        let values = serde_json::from_str(r#"{"theme":"DARK","fromTheFuture":"kept"}"#).unwrap();
        server.state.borrow_mut().write(Items { settings: Some(RemoteSettings { values, changed_at: 500 }), ..Default::default() });
        a.sync();
        assert_eq!(a.with(|s| s.settings())["theme"], "DARK");
        a.with(|s| s.set_setting("theme", &"LIGHT".into()));
        a.sync();
        b.sync();
        assert_eq!(b.with(|s| s.settings())["theme"], "LIGHT");
        assert_eq!(server.state.borrow().settings.as_ref().unwrap().1.values["fromTheFuture"], "kept");
        assert!(!a.waiting() && !b.waiting());
    }

    #[test]
    fn the_note_an_entry_came_from_follows_it() {
        let (server, a, b) = pair();
        a.add("Food", "Cash");
        a.name_note("Food", "n", &"ခ".repeat(201));
        a.sync();
        b.sync();
        assert_eq!((b.entry("Food").note_uid.as_str(), b.entry("Food").note_title.chars().count()), ("n", 200));
        b.at(2_000).name_note("Food", "n", "");
        b.sync();
        a.sync();
        assert_eq!((a.entry("Food").note_uid.as_str(), a.entry("Food").note_title.as_str()), ("n", ""));
        assert_eq!(server.state.borrow().entries.values().next().unwrap().1.note_title.as_deref(), Some(""));
    }

    #[test]
    fn a_server_that_knows_nothing_of_notes_takes_none_away() {
        let (server, a, b) = pair();
        a.add("Food", "Cash");
        a.name_note("Food", "n", "Bagan trip");
        a.sync();
        let mut old = server.state.borrow().entries.values().next().unwrap().1.clone();
        (old.amount, old.changed_at, old.note_uid, old.note_title) = (900, 5_000, None, None);
        server.state.borrow_mut().write(Items { entries: vec![old], ..Default::default() });
        a.sync();
        b.sync();
        assert_eq!((a.entry("Food").amount, a.entry("Food").note_uid.as_str(), a.entry("Food").note_title.as_str()), (900, "n", "Bagan trip"));
        assert_eq!((b.entry("Food").amount, b.entry("Food").note_uid.as_str()), (900, ""));
        let nulls = r#"{"uid":"e","walletUid":"w","type":"OUT","amount":1,"note":"","timestamp":1,"amountHistory":[],"changedAt":3,"deletedAt":null,"noteUid":null,"noteTitle":null}"#;
        assert_eq!(serde_json::from_str::<RemoteEntry>(nulls).unwrap().note_uid, None);
    }

    #[test]
    fn reads_and_writes_what_the_android_app_does() {
        let text = r#"{"cursor":4,"more":false,"wallets":[{"uid":"w","name":"Cash","emoji":"💵","currency":"MMK","changedAt":1}],"entries":[{"uid":"e","walletUid":"w","type":"OUT","amount":9007199254740993,"note":"လက်ဖက်ရည်","timestamp":-5,"amountHistory":[{"amount":1,"changedAt":2}],"changedAt":3,"deletedAt":null,"noteUid":"n","noteTitle":"ပုဂံခရီး"}],"deleted":[{"kind":"wallet","uid":"x","deletedAt":4}],"settings":null}"#;
        let read: Response = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), serde_json::from_str::<Value>(text).unwrap());
    }
}
