//! Notenest leaves what it wants saved in the `inbox` folder and starts Kashy with `--inbox`. That never opens a
//! window: a Kashy that is running picks the files up, and otherwise this one does, syncs and quits.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use kashy_core::{Db, SyncOutcome};
use tauri::{AppHandle, Emitter, Manager};

use crate::account::{db, sync_within};
use crate::{data_dir, window, Data};

pub const FOLDER: &str = "inbox";
/// Outweighs `--inbox`. An update starts Kashy again with the arguments it had, even once its window was opened.
pub const WINDOW: &str = "--window";
const SYNC_LIMIT: Duration = Duration::from_secs(30);
const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(5)];
const HARD_LIMIT: Duration = Duration::from_secs(2 * 60);
/// The exit code of a run without a window that is finished, which nothing else asks to exit with.
pub const DONE: i32 = 0;

/// Whether this is a run without a window. One can still be asked for while it lasts.
pub struct Windowless(AtomicBool);

impl Windowless {
    pub fn new(on: bool) -> Windowless {
        Windowless(AtomicBool::new(on))
    }
}

pub fn asked(args: impl IntoIterator<Item = String>) -> bool {
    let args: Vec<String> = args.into_iter().skip(1).collect();
    args.iter().any(|arg| arg == "--inbox") && !args.iter().any(|arg| arg == WINDOW)
}

pub fn is_windowless(app: &AppHandle) -> bool {
    app.state::<Windowless>().0.load(Ordering::SeqCst)
}

/// Answers whether anything changed. An open window is told, so it shows it.
pub fn apply(app: &AppHandle) -> bool {
    // Not there yet while Kashy is starting, which applies the files itself.
    let Some(data) = app.try_state::<Data>() else { return false };
    let Ok(dir) = data_dir(app) else { return false };
    let changed = db(&data).run(|s| s.apply_inbox(&dir.join(FOLDER))).unwrap_or_else(|e| {
        eprintln!("Couldn't apply the inbox: {e}");
        false
    });
    if changed {
        refresh_window(app);
    }
    changed
}

fn refresh_window(app: &AppHandle) {
    let _ = app.emit("inbox-applied", ());
}

/// Applies the inbox without holding up the window.
pub fn check(app: &AppHandle) {
    // A run without a window looks again before it quits, and syncs what it finds.
    if is_windowless(app) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || apply(&app));
}

/// For an ordinary start while Kashy is running: brings the window up, opening it when this is a run without one.
pub fn open_window(app: &AppHandle) {
    if app.state::<Windowless>().0.swap(false, Ordering::SeqCst) {
        let app = app.clone();
        std::thread::spawn(move || {
            if let Err(e) = window::open(&app) {
                eprintln!("Couldn't open the window: {e}");
                app.exit(1);
            }
        });
    } else if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn run_windowless(app: &AppHandle) {
    let (done, waiting) = mpsc::channel::<()>();
    let worker = app.clone();
    std::thread::spawn(move || {
        let _done = done;
        loop {
            sync(&worker);
            // What came in meanwhile hasn't been sent. An open window sends it by itself.
            if !apply(&worker) || !is_windowless(&worker) {
                break;
            }
        }
        if !is_windowless(&worker) {
            refresh_window(&worker);
        }
    });
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = waiting.recv_timeout(HARD_LIMIT);
        if is_windowless(&app) {
            app.exit(DONE);
        }
    });
}

fn sync(app: &AppHandle) {
    let mut outcome = sync_within(app, SYNC_LIMIT);
    for delay in RETRY_DELAYS {
        if outcome != Some(SyncOutcome::Retry) || !is_windowless(app) {
            return;
        }
        std::thread::sleep(delay);
        if !is_windowless(app) {
            return;
        }
        outcome = sync_within(app, SYNC_LIMIT);
    }
}

#[cfg(test)]
mod tests {
    use super::{asked, WINDOW};

    #[test]
    fn only_the_argument_itself_asks_for_no_window() {
        let args = |list: &[&str]| asked(list.iter().map(|a| a.to_string()));
        assert!(args(&["kashy.exe", "--inbox"]));
        assert!(!args(&["kashy.exe"]) && !args(&["--inbox"]) && !args(&["kashy.exe", "--inbox=1"]));
        assert!(!args(&["kashy.exe", "--inbox", WINDOW]));
    }
}
