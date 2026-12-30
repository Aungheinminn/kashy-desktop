//! What Notenest asks for: payments saved, deleted, or their note's name changed. It leaves each as a file in the
//! `inbox` folder next to the database, whether Kashy is running or not.

use std::io::ErrorKind;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;

use crate::store::{entry, put_entry, wallets, AmountChange, Currency, Entry, EntryType, Error, Result, Store, Wallet};
use crate::sync::{cut, without_nul, MAX_NOTE_TITLE, MAX_NOTE_UID};

const VERSION: i64 = 1;
/// The file applied last. One that couldn't be removed isn't applied again, over what the person changed since.
const LAST: &str = "inboxLast";

#[derive(Deserialize)]
struct File {
    v: i64,
    #[serde(flatten)]
    op: Op,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum Op {
    Save { uid: String, amount: i64, name: String, note_uid: String, note_title: String, wallet_uid: String, timestamp: i64 },
    Delete { uid: String },
    Title { note_uid: String, note_title: String },
}

fn failed(e: std::io::Error) -> Error {
    Error::Inbox(e.to_string())
}

/// The server turns down a whole sync over one bad id.
fn valid_id(id: &str) -> bool {
    !id.is_empty() && !id.contains('\0') && id.chars().count() <= MAX_NOTE_UID
}

fn parse(bytes: &[u8]) -> Option<Op> {
    let file: File = serde_json::from_slice(bytes).ok()?;
    let valid = match &file.op {
        Op::Save { uid, amount, note_uid, .. } => valid_id(uid) && valid_id(note_uid) && *amount > 0,
        Op::Delete { uid } => valid_id(uid),
        Op::Title { note_uid, .. } => valid_id(note_uid),
    };
    (file.v == VERSION && valid).then_some(file.op)
}

fn find(db: &Connection, uid: &str) -> Result<Option<Entry>> {
    Ok(db.query_row("SELECT * FROM entries WHERE uid = ?1", [uid], entry).optional()?)
}

/// Payments are in kyat, so only a kyat wallet can take one.
fn wallet_for(all: &[Wallet], uid: &str, current: Option<i64>, selected: Option<i64>) -> Option<i64> {
    let mut kyat = all.iter().filter(|w| w.currency == Currency::Mmk);
    let first = kyat.clone().next();
    let with_id = |id: Option<i64>| kyat.clone().find(|w| Some(w.id) == id);
    let (current, selected) = (with_id(current), with_id(selected));
    kyat.find(|w| w.uid == uid).or(current).or(selected).or(first).map(|w| w.id)
}

/// Whether anything changed, or None when it can't be done.
fn apply(db: &Connection, op: Op, now: i64, selected: Option<i64>) -> Result<Option<bool>> {
    Ok(match op {
        Op::Save { uid, amount, name, note_uid, note_title, wallet_uid, timestamp } => {
            let stored = find(db, &uid)?;
            if stored.as_ref().is_some_and(|e| e.note_uid.is_empty()) {
                return Ok(None);
            }
            let Some(wallet_id) = wallet_for(&wallets(db)?, &wallet_uid, stored.as_ref().map(|e| e.wallet_id), selected) else { return Ok(None) };
            let note = without_nul(&name).trim().to_string();
            let entry = match stored {
                None => Entry {
                    id: 0,
                    wallet_id,
                    kind: EntryType::Out,
                    amount,
                    note,
                    timestamp,
                    history: vec![],
                    deleted_at: None,
                    uid,
                    changed_at: now,
                    note_uid,
                    note_title: cut(&note_title, MAX_NOTE_TITLE),
                },
                Some(e) if (e.amount, e.note.as_str(), e.wallet_id) == (amount, note.as_str(), wallet_id) => return Ok(Some(false)),
                Some(mut e) => {
                    if e.amount != amount {
                        e.history.push(AmountChange { amount: e.amount, changed_at: now });
                    }
                    Entry { amount, note, wallet_id, changed_at: now.max(e.changed_at + 1), ..e }
                }
            };
            put_entry(db, &entry)?;
            Some(true)
        }
        Op::Delete { uid } => {
            let sql = "UPDATE entries SET deletedAt = ?2, changedAt = MAX(?2, changedAt + 1) WHERE uid = ?1 AND noteUid <> '' AND deletedAt IS NULL";
            Some(db.execute(sql, params![uid, now])? > 0)
        }
        Op::Title { note_uid, note_title } => {
            let sql = "UPDATE entries SET noteTitle = ?2, changedAt = MAX(?3, changedAt + 1) WHERE noteUid = ?1 AND noteTitle <> ?2";
            Some(db.execute(sql, params![note_uid, cut(&note_title, MAX_NOTE_TITLE), now])? > 0)
        }
    })
}

impl Store {
    /// Applies every file in `dir`, in the order they were written, and removes it. Broken ones are set aside as
    /// `.bad`. Returns whether anything changed. Stops at a file that can't be read or removed right now, as later
    /// ones may build on it.
    pub fn apply_inbox(&mut self, dir: &Path) -> Result<bool> {
        let found = match std::fs::read_dir(dir) {
            Ok(found) => found,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(failed(e)),
        };
        let mut files = Vec::new();
        for file in found {
            let file = file.map_err(failed)?;
            if file.path().extension().is_some_and(|e| e == "json") && file.file_type().map_err(failed)?.is_file() {
                files.push(file.path());
            }
        }
        files.sort();

        let mut changed = false;
        for path in files {
            match self.apply_file(&path) {
                Ok((done, removed)) => {
                    changed |= done;
                    if !removed {
                        break;
                    }
                }
                Err(_) if changed => break,
                Err(e) => return Err(e),
            }
        }
        Ok(changed)
    }

    /// Whether anything changed, and whether the file is out of the way.
    fn apply_file(&mut self, path: &Path) -> Result<(bool, bool)> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (now, settings) = (self.now(), self.settings()?);
        let mut changed = false;
        if settings.get(LAST).and_then(|l| l.as_str()) != Some(&name) {
            let op = parse(&std::fs::read(path).map_err(failed)?);
            let tx = self.db.transaction()?;
            let done = match op {
                Some(op) => apply(&tx, op, now, settings.get("walletId").and_then(|id| id.as_i64()))?,
                None => None,
            };
            let Some(done) = done else {
                std::fs::rename(path, path.with_extension("bad")).map_err(failed)?;
                return Ok((false, true));
            };
            tx.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", params![LAST, serde_json::to_string(&name)?])?;
            tx.commit()?;
            changed = done;
        }
        Ok((changed, std::fs::remove_file(path).is_ok()))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;

    use super::*;
    use crate::store::tests::{new_entry, store};
    use crate::store::{new_uid, NewEntry};

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Folder {
            let dir = std::env::temp_dir().join(format!("kashy-inbox-{}", new_uid()));
            std::fs::create_dir(&dir).unwrap();
            Folder(dir)
        }
        fn put(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name), text).unwrap();
        }
        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(&self.0).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn save(uid: &str, amount: i64, name: &str, wallet: &str) -> String {
        format!(r#"{{"v":1,"op":"save","uid":"{uid}","amount":{amount},"name":"{name}","noteUid":"n","noteTitle":"Bagan trip","walletUid":"{wallet}","timestamp":7,"at":8}}"#)
    }
    fn delete(uid: &str) -> String {
        format!(r#"{{"v":1,"op":"delete","uid":"{uid}","at":8}}"#)
    }
    fn title(title: &str) -> String {
        format!(r#"{{"v":1,"op":"title","noteUid":"n","noteTitle":"{title}","at":8}}"#)
    }
    fn only(s: &Store) -> Entry {
        let mut all = s.snapshot().unwrap().entries;
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    #[test]
    fn files_apply_in_the_order_they_were_written() {
        let (dir, (mut s, _)) = (Folder::new(), store(1_000));
        dir.put("0000000000002-0001-b.json", &save("e", 250, " Dinner ", "default"));
        dir.put("0000000000001-0002-a.json", &save("e", 100, "Food", "default"));
        dir.put("0000000000002-0002-a.json", &title("Bagan"));
        dir.put("0000000000003-0001-a.tmp", "half wri");
        assert!(s.apply_inbox(&dir.0).unwrap());
        let e = only(&s);
        assert_eq!((e.kind, e.amount, e.note.as_str(), e.timestamp), (EntryType::Out, 250, "Dinner", 7));
        assert_eq!((e.uid.as_str(), e.note_uid.as_str(), e.note_title.as_str(), e.wallet_id), ("e", "n", "Bagan", 1));
        assert_eq!((e.history, e.changed_at), (vec![AmountChange { amount: 100, changed_at: 1_000 }], 1_002));
        assert_eq!(dir.names(), ["0000000000003-0001-a.tmp"]);
        assert!(!s.apply_inbox(&dir.0).unwrap());
        assert!(!s.apply_inbox(&dir.0.join("missing")).unwrap());
    }

    #[test]
    fn the_same_payment_again_changes_nothing() {
        let (dir, (mut s, clock)) = (Folder::new(), store(1_000));
        dir.put("1.json", &save("e", 100, "Food", "default"));
        s.apply_inbox(&dir.0).unwrap();
        let before = only(&s);
        clock.store(9_000, Ordering::SeqCst);
        dir.put("2.json", &save("e", 100, "Food", "default"));
        assert!(!s.apply_inbox(&dir.0).unwrap());
        assert_eq!((only(&s), dir.names().len()), (before, 0));
    }

    #[test]
    fn a_file_that_could_not_be_removed_is_not_applied_twice() {
        let (dir, (mut s, _)) = (Folder::new(), store(1_000));
        dir.put("1.json", &save("e", 100, "Food", "default"));
        s.apply_inbox(&dir.0).unwrap();
        let id = only(&s).id;
        s.save_entry(&NewEntry { id: Some(id), ..new_entry(1, "Lunch", 300) }).unwrap();
        dir.put("1.json", &save("e", 100, "Food", "default"));
        assert!(!s.apply_inbox(&dir.0).unwrap());
        assert_eq!((only(&s).amount, dir.names().len()), (300, 0));
    }

    #[test]
    fn broken_and_unknown_files_are_set_aside_without_stopping_the_rest() {
        let (dir, (mut s, _)) = (Folder::new(), store(1_000));
        let good = save("e", 100, "Food", "default");
        let broken = [
            "{".to_string(),
            good.replace("\"v\":1", "\"v\":2"),
            good.replace("save", "burn"),
            good.replace("100", "0"),
            good.replace("\"uid\":\"e\"", "\"uid\":\"\""),
            good.replace("\"noteUid\":\"n\"", "\"noteUid\":\"\""),
            good.replace("\"noteUid\":\"n\"", &format!("\"noteUid\":\"{}\"", "n".repeat(65))),
            title("x").replace("\"noteUid\":\"n\"", "\"noteUid\":\"\""),
        ];
        for (i, text) in broken.iter().enumerate() {
            dir.put(&format!("{i}.json"), text);
        }
        dir.put("9.json", &good);
        assert!(s.apply_inbox(&dir.0).unwrap());
        assert_eq!((only(&s).amount, dir.names()), (100, (0..broken.len()).map(|i| format!("{i}.bad")).collect::<Vec<_>>()));
        assert!(!s.apply_inbox(&dir.0).unwrap());
    }

    #[test]
    fn only_a_kyat_wallet_takes_a_payment() {
        let (dir, (mut s, _)) = (Folder::new(), store(1_000));
        let dollars = s.create_wallet("Dollars", "💵", Currency::Usd).unwrap();
        let bank = s.create_wallet("Bank", "🏦", Currency::Mmk).unwrap();
        let uid = |s: &Store, id| wallets(&s.db).unwrap().into_iter().find(|w| w.id == id).unwrap().uid;
        let wallet = |s: &Store, uid: &str| find(&s.db, uid).unwrap().unwrap().wallet_id;
        s.set_setting("walletId", &dollars.into()).unwrap();
        dir.put("1.json", &save("first", 1, "", "gone"));
        dir.put("2.json", &save("dollars", 1, "", &uid(&s, dollars)));
        dir.put("3.json", &save("named", 1, "", &uid(&s, bank)));
        s.apply_inbox(&dir.0).unwrap();
        s.set_setting("walletId", &bank.into()).unwrap();
        dir.put("4.json", &save("selected", 1, "", "gone"));
        dir.put("5.json", &save("first", 2, "", "gone"));
        dir.put("6.json", &save("named", 1, "", "default"));
        s.apply_inbox(&dir.0).unwrap();
        assert_eq!(["first", "dollars", "named", "selected"].map(|e| wallet(&s, e)), [1, 1, 1, bank]);

        s.delete_wallet(1).unwrap();
        s.delete_wallet(bank).unwrap();
        dir.put("7.json", &save("nowhere", 1, "", "default"));
        assert!(!s.apply_inbox(&dir.0).unwrap());
        assert_eq!((s.snapshot().unwrap().entries.len(), dir.names()), (0, vec!["7.bad".to_string()]));
    }

    #[test]
    fn deleting_moves_a_payment_to_recently_deleted_and_nothing_else() {
        let (dir, (mut s, clock)) = (Folder::new(), store(1_000));
        s.save_entry(&new_entry(1, "Mine", 100)).unwrap();
        s.db.execute("UPDATE entries SET uid = 'mine'", []).unwrap();
        dir.put("1.json", &save("e", 100, "Food", "default"));
        dir.put("2.json", &delete("e"));
        dir.put("3.json", &delete("mine"));
        dir.put("4.json", &delete("never seen"));
        dir.put("5.json", &save("mine", 5, "Taken over", "default"));
        assert!(s.apply_inbox(&dir.0).unwrap());
        let (food, mine) = (find(&s.db, "e").unwrap().unwrap(), find(&s.db, "mine").unwrap().unwrap());
        assert_eq!((food.deleted_at, food.changed_at, mine.deleted_at, mine.amount), (Some(1_000), 1_001, None, 100));
        assert_eq!(dir.names(), ["5.bad"]);
        clock.store(5_000, Ordering::SeqCst);
        dir.put("6.json", &delete("e"));
        assert!(!s.apply_inbox(&dir.0).unwrap());
    }

    #[test]
    fn a_new_name_for_a_note_reaches_deleted_payments_and_only_moves_what_changed() {
        let (dir, (mut s, clock)) = (Folder::new(), store(1_000));
        dir.put("1.json", &save("a", 100, "Food", "default"));
        dir.put("2.json", &save("b", 100, "Bus", "default").replace("Bagan trip", ""));
        dir.put("3.json", &delete("a"));
        s.apply_inbox(&dir.0).unwrap();
        clock.store(5_000, Ordering::SeqCst);
        dir.put("4.json", &title(""));
        assert!(s.apply_inbox(&dir.0).unwrap());
        let (a, b) = (find(&s.db, "a").unwrap().unwrap(), find(&s.db, "b").unwrap().unwrap());
        assert_eq!((a.note_title.as_str(), a.note_uid.as_str(), a.changed_at), ("", "n", 5_000));
        assert_eq!((b.note_title.as_str(), b.changed_at), ("", 1_000));
        dir.put("5.json", &title(&"ခ".repeat(300)));
        s.apply_inbox(&dir.0).unwrap();
        assert_eq!(find(&s.db, "a").unwrap().unwrap().note_title.chars().count(), 200);
    }
}
