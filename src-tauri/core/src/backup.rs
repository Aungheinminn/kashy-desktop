//! Backup files, in the Android app's own formats (Backup.kt), so either app reads the other's.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::store::{entries, keep_a_wallet, new_uid, put_entry, put_wallet, wallets, AmountChange, Currency, Entry, EntryType, Error, Result, Store, Wallet};

const APP: &str = "kashy";
const HEADER: [&str; 7] = ["date", "wallet", "currency", "type", "amount", "note", "earlier_amounts"];
const UNTIL: &str = " until ";
const BOM: char = '\u{feff}';

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct FileWallet {
    id: i64,
    name: String,
    #[serde(default)]
    emoji: String,
    currency: Currency,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileEntry {
    wallet: i64,
    #[serde(rename = "type")]
    kind: EntryType,
    amount: i64,
    #[serde(default)]
    note: String,
    timestamp: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    amount_history: Vec<AmountChange>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    note_uid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    note_title: String,
}

/// Wallets and entries from a file. An entry's `wallet` is an id within the same backup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Backup {
    wallets: Vec<FileWallet>,
    entries: Vec<FileEntry>,
}

impl Backup {
    pub fn wallet_count(&self) -> usize {
        self.wallets.len()
    }
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }
}

fn bad(message: impl Into<String>) -> Error {
    Error::Backup(message.into())
}

pub fn encode_json(backup: &Backup, now: i64) -> Result<String> {
    Ok(serde_json::to_string_pretty(&json!({ "app": APP, "version": 1, "exportedAt": now, "wallets": backup.wallets, "entries": backup.entries }))?)
}

fn date(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map(|d| d.to_rfc3339_opts(SecondsFormat::Secs, false)).unwrap_or_default()
}

fn plain(minor: i64, currency: Currency) -> String {
    match currency.decimals() {
        0 => ((minor + 50) / 100).to_string(),
        _ => format!("{}.{:02}", minor / 100, minor % 100),
    }
}

/// A note like "=HYPERLINK(...)" would run as a formula once the file is opened in a spreadsheet. A leading apostrophe
/// makes it plain text; `restore` drops it.
fn neutralize(text: &str) -> String {
    if text.starts_with(['=', '+', '-', '@', '\t', '\r', '\'']) { format!("'{text}") } else { text.into() }
}

fn restore(text: &str) -> &str {
    text.strip_prefix('\'').unwrap_or(text)
}

fn field(value: &str) -> String {
    if value.contains([',', '"', '\n', '\r']) { format!("\"{}\"", value.replace('"', "\"\"")) } else { value.into() }
}

pub fn encode_csv(backup: &Backup) -> String {
    let wallets: HashMap<i64, &FileWallet> = backup.wallets.iter().map(|w| (w.id, w)).collect();
    let mut rows: Vec<&FileEntry> = backup.entries.iter().collect();
    rows.sort_by_key(|e| e.timestamp);
    // The mark makes Excel read the file as UTF-8, so Burmese and Japanese notes show correctly.
    let mut out = format!("{BOM}{}\r\n", HEADER.join(","));
    for e in rows {
        let w = wallets[&e.wallet];
        let earlier: Vec<String> = e.amount_history.iter().map(|c| format!("{}{UNTIL}{}", plain(c.amount, w.currency), date(c.changed_at))).collect();
        let cells = [
            date(e.timestamp),
            neutralize(&w.name),
            w.currency.name().into(),
            e.kind.name().to_lowercase(),
            plain(e.amount, w.currency),
            neutralize(&e.note),
            earlier.join("; "),
        ];
        out += &(cells.map(|c| field(&c)).join(",") + "\r\n");
    }
    out
}

/// Reads either format.
pub fn decode(text: &str) -> Result<Backup> {
    let text = text.trim_start_matches(BOM).trim();
    if text.is_empty() {
        return Err(bad("empty file"));
    }
    if text.starts_with('{') { from_json(text) } else { from_csv(text) }
}

fn from_json(text: &str) -> Result<Backup> {
    let root: serde_json::Value = serde_json::from_str(text).map_err(|e| bad(e.to_string()))?;
    if root["app"] != APP {
        return Err(bad("not a Kashy backup"));
    }
    let backup: Backup = serde_json::from_value(root).map_err(|e| bad(e.to_string()))?;
    let ids: HashSet<i64> = backup.wallets.iter().map(|w| w.id).collect();
    for e in &backup.entries {
        if !ids.contains(&e.wallet) {
            return Err(bad("an entry points at a missing wallet"));
        }
        if e.amount <= 0 || e.amount_history.iter().any(|c| c.amount <= 0) {
            return Err(bad("amounts must be more than zero"));
        }
    }
    Ok(backup)
}

fn rows(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell, mut quoted) = (vec![], vec![], String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => cell.push(chars.next().unwrap()),
            (true, '"') => quoted = false,
            (true, c) => cell.push(c),
            (false, '"') => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut cell)),
            (false, '\r') => {}
            (false, '\n') => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            (false, c) => cell.push(c),
        }
    }
    row.push(cell);
    rows.push(row);
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    rows
}

fn minor(text: &str, currency: Currency) -> Option<i64> {
    let text = text.replace(',', "");
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let part = part.trim_end_matches('0');
    if part.len() > currency.decimals() || ![whole, part].iter().all(|t| t.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let cents: i64 = format!("{part:0<2}").parse().ok()?;
    whole.parse::<i64>().ok()?.checked_mul(100)?.checked_add(cents).filter(|m| *m > 0)
}

fn moment(text: &str) -> Option<i64> {
    let text = text.replacen(' ', "T", 1);
    if let Ok(at) = DateTime::parse_from_rfc3339(&text) {
        return Some(at.timestamp_millis());
    }
    let local = ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(&text, f).ok())
        .or_else(|| NaiveDate::parse_from_str(&text, "%Y-%m-%d").ok()?.and_hms_opt(0, 0, 0))?;
    Local.from_local_datetime(&local).earliest().map(|d| d.timestamp_millis())
}

fn from_csv(text: &str) -> Result<Backup> {
    let rows = rows(text);
    let header: Vec<String> = rows[0].iter().map(|c| c.trim().to_lowercase()).collect();
    let column = |name: &str| header.iter().position(|h| h == name);
    let (Some(date), Some(kind), Some(amount)) = (column("date"), column("type"), column("amount")) else {
        return Err(bad("missing date, type or amount column"));
    };
    let (wallet, currency, note, earlier) = (column("wallet"), column("currency"), column("note"), column("earlier_amounts"));
    let mut backup = Backup { wallets: vec![], entries: vec![] };
    for (i, row) in rows.iter().enumerate().skip(1) {
        let wrong = |what: &str| bad(format!("row {}: {what}", i + 1));
        let cell = |i: Option<usize>| i.and_then(|i| row.get(i)).map_or("", |c| c.trim());
        let currency = match cell(currency) {
            "" => Currency::Mmk,
            name => Currency::parse(name).ok_or_else(|| wrong("unknown currency"))?,
        };
        let name = Some(restore(cell(wallet))).filter(|n| !n.is_empty()).unwrap_or("Imported");
        let id = match backup.wallets.iter().find(|w| w.name == name && w.currency == currency) {
            Some(w) => w.id,
            None => {
                let id = backup.wallets.len() as i64 + 1;
                backup.wallets.push(FileWallet { id, name: name.into(), emoji: String::new(), currency });
                id
            }
        };
        let amount_history = cell(earlier)
            .split(';')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (old, at) = p.split_once(UNTIL.trim())?;
                Some(AmountChange { amount: minor(old.trim(), currency)?, changed_at: moment(at.trim())? })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| wrong("bad earlier amount"))?;
        backup.entries.push(FileEntry {
            wallet: id,
            kind: match cell(Some(kind)).to_lowercase().as_str() {
                "in" | "cash in" => EntryType::In,
                "out" | "cash out" => EntryType::Out,
                _ => return Err(wrong("type must be in or out")),
            },
            amount: minor(cell(Some(amount)), currency).ok_or_else(|| wrong("bad amount"))?,
            note: restore(cell(note)).into(),
            timestamp: moment(cell(Some(date))).ok_or_else(|| wrong("bad date"))?,
            amount_history,
            note_uid: String::new(),
            note_title: String::new(),
        });
    }
    if backup.entries.is_empty() {
        return Err(bad("no entries"));
    }
    Ok(backup)
}

impl Store {
    /// Everything but Recently deleted.
    pub fn export(&self) -> Result<Backup> {
        Ok(Backup {
            wallets: wallets(&self.db)?.into_iter().map(|w| FileWallet { id: w.id, name: w.name, emoji: w.emoji, currency: w.currency }).collect(),
            entries: entries(&self.db)?
                .into_iter()
                .filter(|e| e.deleted_at.is_none())
                .map(|e| FileEntry {
                    wallet: e.wallet_id,
                    kind: e.kind,
                    amount: e.amount,
                    note: e.note,
                    timestamp: e.timestamp,
                    amount_history: e.history,
                    note_uid: e.note_uid,
                    note_title: e.note_title,
                })
                .collect(),
        })
    }

    /// Adds `backup` to what is here, or replaces it. Wallets with the same name and currency are merged, and entries
    /// identical to one already here are skipped. Returns how many entries were added.
    pub fn import(&mut self, backup: &Backup, replace: bool) -> Result<usize> {
        let now = self.now();
        let tx = self.db.transaction()?;
        // CSV files and backups from older apps don't say which note an entry came from.
        let mut notes = HashMap::new();
        if replace {
            let mine: HashMap<i64, Wallet> = wallets(&tx)?.into_iter().map(|w| (w.id, w)).collect();
            for e in entries(&tx)?.into_iter().filter(|e| e.deleted_at.is_none() && !e.note_uid.is_empty()) {
                let w = &mine[&e.wallet_id];
                notes.insert((w.name.clone(), w.currency, e.kind, e.amount, e.note, e.timestamp), (e.note_uid, e.note_title));
            }
            tx.execute("DELETE FROM wallets", [])?;
        }
        let named: HashMap<i64, &FileWallet> = backup.wallets.iter().map(|w| (w.id, w)).collect();
        let mut here = wallets(&tx)?;
        let mut ids = HashMap::new();
        for w in &backup.wallets {
            let id = match here.iter().find(|h| h.name == w.name && h.currency == w.currency) {
                Some(h) => h.id,
                None => {
                    let mut new = Wallet { id: 0, name: w.name.clone(), emoji: w.emoji.clone(), currency: w.currency, uid: new_uid(), changed_at: now };
                    new.id = put_wallet(&tx, &new)?;
                    here.push(new.clone());
                    new.id
                }
            };
            ids.insert(w.id, id);
        }
        let mut seen: HashSet<_> = entries(&tx)?.into_iter().filter(|e| e.deleted_at.is_none()).map(|e| (e.wallet_id, e.kind, e.amount, e.note, e.timestamp)).collect();
        let mut added = 0;
        for e in &backup.entries {
            let wallet_id = ids[&e.wallet];
            if !seen.insert((wallet_id, e.kind, e.amount, e.note.clone(), e.timestamp)) {
                continue;
            }
            let w = named[&e.wallet];
            let (note_uid, note_title) = Some((e.note_uid.clone(), e.note_title.clone()))
                .filter(|(uid, _)| !uid.is_empty())
                .or_else(|| notes.get(&(w.name.clone(), w.currency, e.kind, e.amount, e.note.clone(), e.timestamp)).cloned())
                .unwrap_or_default();
            put_entry(
                &tx,
                &Entry {
                    id: 0,
                    wallet_id,
                    kind: e.kind,
                    amount: e.amount,
                    note: e.note.clone(),
                    timestamp: e.timestamp,
                    history: e.amount_history.clone(),
                    deleted_at: None,
                    uid: new_uid(),
                    changed_at: now,
                    note_uid,
                    note_title,
                },
            )?;
            added += 1;
        }
        keep_a_wallet(&tx, now)?;
        tx.commit()?;
        Ok(added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{new_entry, store};
    use crate::store::NewEntry;

    fn sample() -> Backup {
        let entry = |wallet, amount, note: &str, timestamp, amount_history| FileEntry { wallet, kind: EntryType::Out, amount, note: note.into(), timestamp, amount_history, note_uid: String::new(), note_title: String::new() };
        Backup {
            wallets: vec![
                FileWallet { id: 1, name: "Cash".into(), emoji: "💵".into(), currency: Currency::Mmk },
                FileWallet { id: 7, name: "=Savings, USD".into(), emoji: String::new(), currency: Currency::Usd },
            ],
            entries: vec![
                entry(1, 1_200_000, "ထမင်း \"lunch\"", 1_764_000_000_000, vec![AmountChange { amount: 1_000_000, changed_at: 1_764_000_060_000 }]),
                entry(7, 125_050, "line one\nline two", 1_764_100_000_000, vec![]),
            ],
        }
    }

    #[test]
    fn both_formats_read_back() {
        let b = sample();
        assert_eq!(decode(&encode_json(&b, 5).unwrap()).unwrap(), b);
        let csv = encode_csv(&b);
        assert!(csv.contains("\"'=Savings, USD\"") && csv.contains("1250.50"));
        let read = decode(&csv).unwrap();
        assert_eq!(read.wallets.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["Cash", "=Savings, USD"]);
        assert_eq!(read.entries[0], b.entries[0]);
        assert_eq!((read.entries[1].amount, read.entries[1].note.as_str()), (125_050, "line one\nline two"));
    }

    #[test]
    fn a_plain_spreadsheet_is_enough() {
        let b = decode("Date,Type,Amount\n2026-12-01,out,\"12,000\"\n2026-12-01 09:30,Cash in,500\n").unwrap();
        assert_eq!((b.wallets[0].name.as_str(), b.entries[0].amount, b.entries[1].kind), ("Imported", 1_200_000, EntryType::In));
        for wrong in ["", "hello", "date,type,amount\n2026-12-01,out,12.5", "date,type,amount\n2026-12-01,up,1", "date,type,amount\nsoon,in,1", "{\"app\":\"other\"}"] {
            assert!(decode(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn importing_twice_adds_nothing_and_replacing_starts_over() {
        let (mut s, _) = store(1_000);
        s.save_entry(&NewEntry { timestamp: 9, ..new_entry(1, "Mine", 100) }).unwrap();
        assert_eq!(s.import(&sample(), false).unwrap(), 2);
        assert_eq!(s.import(&sample(), false).unwrap(), 0);
        let now = s.snapshot().unwrap();
        assert_eq!((now.wallets.len(), now.entries.len()), (2, 3));
        assert_eq!(s.import(&sample(), true).unwrap(), 2);
        assert_eq!(s.snapshot().unwrap().entries.len(), 2);
        assert_eq!(s.export().unwrap().entries.len(), 2);
    }

    #[test]
    fn the_note_an_entry_came_from_is_backed_up_and_never_lost_to_a_file_without_it() {
        let (mut s, _) = store(1_000);
        s.save_entry(&new_entry(1, "Food", 100)).unwrap();
        s.db.execute("UPDATE entries SET noteUid = 'n', noteTitle = 'Bagan trip'", []).unwrap();
        let note = |s: &Store| {
            let e = s.snapshot().unwrap().entries.remove(0);
            (e.note_uid, e.note_title)
        };
        let bagan = ("n".to_string(), "Bagan trip".to_string());
        let backup = s.export().unwrap();
        let json = encode_json(&backup, 5).unwrap();
        assert!(json.contains("\"noteTitle\": \"Bagan trip\""));

        let (mut other, _) = store(1_000);
        other.import(&decode(&json).unwrap(), false).unwrap();
        assert_eq!(note(&other), bagan);

        let csv = decode(&encode_csv(&Backup { entries: vec![FileEntry { timestamp: 0, ..backup.entries[0].clone() }], ..backup })).unwrap();
        s.db.execute("UPDATE entries SET timestamp = 0", []).unwrap();
        assert_eq!(s.import(&csv, false).unwrap(), 0);
        assert_eq!(s.import(&csv, true).unwrap(), 1);
        assert_eq!(note(&s), bagan);
        assert!(!encode_json(&sample(), 5).unwrap().contains("noteUid"));
    }
}
