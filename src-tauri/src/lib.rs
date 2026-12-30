mod account;
mod commands;
mod drive;
mod inbox;
mod security;
mod update;
mod window;

use std::path::PathBuf;
use std::sync::Mutex;

use kashy_core::Store;
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};
use tauri_plugin_window_state::StateFlags;

/// The store, or why it couldn't be opened, so the window can say so instead of the app dying silently.
pub struct Data(pub Mutex<Result<Store, String>>);

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    // Lets tests run the installed app on data of their own.
    match std::env::var_os("KASHY_DATA_DIR") {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => app.path().app_data_dir().map_err(|e| e.to_string()),
    }
}

fn open_store(app: &AppHandle) -> Result<Store, String> {
    let dir = data_dir(app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut store = Store::open(&dir.join("kashy.db"), Box::new(security::WindowsAccount)).map_err(|e| e.to_string())?;
    store.purge_expired().map_err(|e| e.to_string())?;
    if let Err(e) = store.apply_inbox(&dir.join(inbox::FOLDER)) {
        eprintln!("Couldn't apply the inbox: {e}");
    }
    Ok(store)
}

pub fn run() {
    let windowless = inbox::asked(std::env::args_os().map(|arg| arg.to_string_lossy().into_owned()));
    tauri::Builder::default()
        // From the start, because another launch can come in before the setup below.
        .manage(inbox::Windowless::new(windowless))
        // Has to be the first plugin, so a second launch hands over before anything else starts.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| if inbox::asked(args) { inbox::check(app) } else { inbox::open_window(app) }))
        .plugin(tauri_plugin_window_state::Builder::default().with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            if !windowless {
                window::open(app.handle())?;
            }
            let store = open_store(app.handle());
            app.manage(Data(Mutex::new(store)));
            app.manage(account::Online::new());
            app.manage(commands::PendingImport::default());
            app.manage(drive::Backups::default());
            app.manage(update::Updates::default());
            if windowless {
                inbox::run_windowless(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(true) = event {
                inbox::check(window.app_handle());
            }
            // Focus too, since a screen of another size can have the same scale.
            if let WindowEvent::Focused(true) | WindowEvent::ScaleFactorChanged { .. } = event {
                if let Some(window) = window.app_handle().get_webview_window(window.label()) {
                    if let Err(e) = window::zoom(&window) {
                        eprintln!("Couldn't set the zoom: {e}");
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::save_entry,
            commands::delete_entries,
            commands::restore_entries,
            commands::delete_forever,
            commands::empty_deleted,
            commands::create_wallet,
            commands::update_wallet,
            commands::delete_wallet,
            commands::set_setting,
            commands::export_data,
            commands::choose_import,
            commands::import_data,
            account::account,
            account::sign_in,
            account::request_sync,
            account::cancel_sign_in,
            account::refresh_account,
            account::sign_out,
            account::delete_account,
            account::stop_sync,
            account::sync,
            drive::drive_access,
            drive::drive_task,
            drive::drive_auto,
            update::check_update,
            update::install_update,
        ])
        .build(tauri::generate_context!())
        .expect("Kashy couldn't start")
        .run(|app, event| {
            if let RunEvent::ExitRequested { code: Some(inbox::DONE), api, .. } = event {
                // The window was asked for while the run without one was on its way out.
                if !inbox::is_windowless(app) {
                    api.prevent_exit();
                }
            }
        });
}
