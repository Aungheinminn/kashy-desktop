mod account;
mod commands;
mod drive;
mod security;
mod update;
mod window;

use std::path::PathBuf;
use std::sync::Mutex;

use kashy_core::Store;
use tauri::{Manager, WindowEvent};
use tauri_plugin_window_state::StateFlags;

/// The store, or why it couldn't be opened, so the window can say so instead of the app dying silently.
pub struct Data(pub Mutex<Result<Store, String>>);

fn open_store(app: &tauri::App) -> Result<Store, String> {
    // Lets tests run the installed app on data of their own.
    let dir = match std::env::var_os("KASHY_DATA_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => app.path().app_data_dir().map_err(|e| e.to_string())?,
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut store = Store::open(&dir.join("kashy.db"), Box::new(security::WindowsAccount)).map_err(|e| e.to_string())?;
    store.purge_expired().map_err(|e| e.to_string())?;
    Ok(store)
}

pub fn run() {
    tauri::Builder::default()
        // Has to be the first plugin, so a second launch hands over before anything else starts.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_window_state::Builder::default().with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED).build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            if let Some(main) = app.get_webview_window("main") {
                window::show(&main)?;
            }
            let store = open_store(app);
            app.manage(Data(Mutex::new(store)));
            app.manage(account::Online::new());
            app.manage(commands::PendingImport::default());
            app.manage(drive::Backups::default());
            app.manage(update::Updates::default());
            Ok(())
        })
        .on_window_event(|window, event| {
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
        .run(tauri::generate_context!())
        .expect("Kashy couldn't start");
}
