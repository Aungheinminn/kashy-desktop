# Kashy for Windows

The desktop version of the [Kashy Android app](https://github.com/Aungheinminn/Kashy). `docs/mockup.html` is the design it follows; open it in a browser.

## Stack

Tauri 2, React and TypeScript for the screens, and Rust with SQLite for storage.

- `src-tauri/core`: wallets, entries, sync, backup files and what Notenest sends, with the same rules as the Android app. No Tauri in it, so its tests run anywhere.
- `src-tauri/net`: Google sign-in through the browser, the calls to [kashy-backend](https://github.com/Aungheinminn/kashy-backend), and Google Drive.
- `src-tauri/winsec`: encryption tied to the Windows account, for the sign-in session, and when a backup would be in the way.
- `src-tauri/src`: the window and the commands the screens call.
- `src/i18n`: English, Burmese and Japanese, taken from the Android app. A test fails when a text is missing.

Data is kept in `%APPDATA%\com.aungheinmin.kashy\kashy.db`.

## Account and sync

Signing in opens Google in the browser, which answers to a port this PC listens on. Wallets sync only once the account is approved on the server (see the backend's README). Sync follows the Android app's `ServerSync.kt`: the latest change wins, and a wallet deleted on one device stays if another added entries to it that hadn't synced. A change to those rules has to be made in both. It runs when the window opens, comes back to the front or loses focus, from **Sync now** or F5, and quietly after closing.

The Windows build reads the repository variables `KASHY_API_BASE_URL` and `KASHY_DESKTOP_CLIENT_ID` and the secret `KASHY_DESKTOP_CLIENT_SECRET`, from a Google client of type **Desktop app** in Kashy's Google Cloud project. The backend has to know the same client ID as `GOOGLE_DESKTOP_CLIENT_ID`. Without them the app works, and Settings says sign-in isn't set up.

## Payments from Notenest

[Notenest](https://github.com/Aungheinminn/notes-desktop) can save what a note's budget is spent on as entries here. They are ordinary entries with the note's name under them (`noteUid` and `noteTitle`, which sync, Drive and JSON backups carry along; CSV files leave them out). Notenest reads `kashy.db` but never writes to it. Instead it:

1. puts a JSON file for each change in `%APPDATA%\com.aungheinmin.kashy\inbox`, named so that name order is the order they were written;
2. starts `kashy.exe --inbox`.

A Kashy that is already running applies the files, shows the result and syncs, without coming to the front. Otherwise that start applies them with no window, syncs once if sync is on, and quits within 2 minutes. Opening Kashy meanwhile opens its window and keeps it running. The files are also applied at every start and when the window comes to the front, so none is lost if step 2 fails. One that can't be used is renamed to `.bad`. The format is in `src-tauri/core/src/inbox.rs`; a change to it has to be made in Notenest too.

## Google Drive backup

Works only while signed in. The first backup asks for Google's permission in the browser. The hidden backup file, the merging and the readable Google Sheet are the Android app's own (`src-tauri/core/src/drive.rs`; see its README), so either app restores the other's backups. A change to any of them has to be made in both.

Signing out forgets the permission on this PC but doesn't revoke it with Google, which would take it from the person's phones too. Automatic backup (daily at first) runs while the app is open, on an unmetered connection and with the battery not low.

## Building

Nothing has to be installed locally.

- **CI** checks types and runs the unit tests on every push to `main` and every pull request.
- **Windows** (run by hand from the Actions tab) builds the installer, installs it, uses the app like a person would, updates it, and uploads the installer and screenshots.

## Updates

The app looks for a newer version each time it opens, and from Settings → About, by reading `latest.json` from the newest GitHub release. It installs only what is signed with the key whose public half is in `tauri.conf.json`.

The private key and its password are the repository secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Locally they live in `release-key/`, which is git-ignored. After cloning, turn on the hook that refuses to commit key files even when staged with `git add -f`:

```sh
git config core.hooksPath .githooks
```

Keep a copy of the key and its password somewhere off this machine too. If it is lost, no future release can update existing installs.

## Releasing

Set the version in `package.json`, `package-lock.json` and `src-tauri/Cargo.toml`, write `.github/release-notes.md`, and push a tag such as `v0.1.0`. The Windows workflow builds and tests the installer and only then publishes the release.
