//! Kashy's wallets and entries on this PC, with the same rules as the Android app, so sync and backups can treat both
//! the same way.

mod account;
mod backup;
mod drive;
mod inbox;
mod store;
mod sync;

pub use account::{
    delete_account, parse_auth_session, parse_error_code, parse_sync_access, refresh_account, request_sync, run_sync, sign_in, Account, AuthMode, AuthSession, HttpError, Profile, Server,
    SyncAccess, SyncOutcome, SyncRequestResult,
};
pub use backup::{decode, encode_csv, encode_json, Backup};
pub use drive::{auto_backup, back_up, restore, AutoResult, Drive, DriveOutcome, RestoreMode};
pub use store::{AmountChange, Currency, Entry, EntryType, Error, NewEntry, Protect, Result, Snapshot, Store, Wallet};
pub use sync::{Db, SyncError, SyncInfo};

/// Signing in without a server, for tests.
#[cfg(test)]
mod net_stub {
    use crate::{AuthMode, AuthSession, HttpError, Server, SyncAccess};

    pub struct NoServer;

    impl Server for NoServer {
        fn authenticate(&self, _: &str, _: AuthMode) -> Result<AuthSession, HttpError> {
            unreachable!()
        }
        fn me(&self, _: &str) -> Result<SyncAccess, HttpError> {
            unreachable!()
        }
        fn delete_me(&self, _: &str) -> Result<(), HttpError> {
            unreachable!()
        }
        fn sync(&self, _: &str, _: &str) -> Result<String, HttpError> {
            unreachable!()
        }
    }
}
