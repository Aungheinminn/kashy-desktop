use tauri::{AppHandle, PhysicalPosition, PhysicalSize, WebviewWindow, WebviewWindowBuilder};

/// How much of the screen the window may take, both ways at once, before maximizing it no longer looks like anything.
const NEARLY_ALL: f64 = 0.9;
const SMALLER: f64 = 0.8;
/// The height, in scaled units, that shows the mockup's 800 with some room around it.
const ROOMY: f64 = 900.0;
/// Any smaller and the 13px text gets hard to read.
const SMALLEST_ZOOM: f64 = 0.8;

/// The window isn't made at startup, since Kashy also runs without one. On Windows this never returns when called from
/// an event handler, so it needs a thread of its own there.
pub fn open(app: &AppHandle) -> tauri::Result<()> {
    let config = app.config().app.windows.first().ok_or(tauri::Error::WindowNotFound)?;
    show(&WebviewWindowBuilder::from_config(app, config)?.build()?)
}

/// Shows the window, which starts hidden, once restoring it from maximized leads to a place and size worth having.
fn show(window: &WebviewWindow) -> tauri::Result<()> {
    let maximized = window.is_maximized()?;
    if maximized {
        // Its size and place can only be read and changed while it isn't.
        window.unmaximize()?;
    }
    fit(window, maximized)?;
    zoom(window)?;
    window.show()?;
    if maximized {
        window.maximize()?;
    }
    window.set_focus()
}

/// Laptops often run Windows at 125% or 150%, which leaves too little room for everything at its full size.
pub fn zoom(window: &WebviewWindow) -> tauri::Result<()> {
    let Some(monitor) = window.current_monitor()?.or(window.primary_monitor()?) else { return Ok(()) };
    let height = f64::from(monitor.work_area().size.height) / monitor.scale_factor();
    window.set_zoom((height / ROOMY).clamp(SMALLEST_ZOOM, 1.0))
}

fn fit(window: &WebviewWindow, was_maximized: bool) -> tauri::Result<()> {
    let Some(monitor) = window.current_monitor()?.or(window.primary_monitor()?) else { return Ok(()) };
    let work = monitor.work_area();
    let (size, place) = (window.inner_size()?, window.outer_position()?);
    let fitting = fitting(size, work.size);
    // The window-state plugin can save the maximized window's corner as the place to go back to.
    let place_lost = was_maximized && place.x <= work.position.x && place.y <= work.position.y;
    if fitting != size {
        window.set_size(fitting)?;
    }
    if fitting != size || place_lost {
        let outer = window.outer_size()?;
        let middle = |start: i32, room: u32, taken: u32| start + (room as i32 - taken as i32) / 2;
        window.set_position(PhysicalPosition::new(
            middle(work.position.x, work.size.width, outer.width),
            middle(work.position.y, work.size.height, outer.height),
        ))?;
    }
    Ok(())
}

fn fitting(size: PhysicalSize<u32>, room: PhysicalSize<u32>) -> PhysicalSize<u32> {
    let part = |of: u32, share: f64| (f64::from(of) * share) as u32;
    if size.width > part(room.width, NEARLY_ALL) && size.height > part(room.height, NEARLY_ALL) {
        PhysicalSize::new(part(room.width, SMALLER), part(room.height, SMALLER))
    } else {
        PhysicalSize::new(size.width.min(room.width), size.height.min(room.height))
    }
}
