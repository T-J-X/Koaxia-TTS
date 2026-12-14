//! The tray icon and the tray menu window (`ui/tray.html`): the app's own small glass window, not a native
//! popup menu, so hover always shows in dark and light Windows. The icon is the ring of the state
//! (`kafka_ring_<colour>.png`); a click opens the app, a right-click opens the menu at the pointer. The menu
//! window takes the focus when shown and hides when it loses it (or on Esc). The same window asks before
//! quitting while WoW runs (its `confirm` mode), in the middle of the screen. The window is made the first
//! time it is needed, so an app that sits in the tray has no WebView2 at all.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use kafka_app_core::health::StateColour;
use kafka_app_core::tray::{self as tray_core, Area, MenuItem, TrayItem};
use serde::Serialize;
use tauri::image::Image;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl,
    WebviewWindowBuilder,
};

use crate::host::{self, HostState, lock};

/// The tray menu window's label.
pub const MENU: &str = "tray";
/// The tray icon's id.
const ICON_ID: &str = "main";
/// What the menu page hears when it is to show: the [`TrayView`] to draw. It draws it, then calls
/// `tray_layout` with its size, and the host places and shows the window. (Made just now, the page asks
/// for the view itself with `tray_state`.)
pub const OPEN_EVENT: &str = "tray://open";

const RINGS: [(StateColour, &[u8]); 4] = [
    (
        StateColour::Green,
        include_bytes!("../../../install/assets/kafka_ring_green.png"),
    ),
    (
        StateColour::Amber,
        include_bytes!("../../../install/assets/kafka_ring_amber.png"),
    ),
    (
        StateColour::Red,
        include_bytes!("../../../install/assets/kafka_ring_red.png"),
    ),
    (
        StateColour::Grey,
        include_bytes!("../../../install/assets/kafka_ring_grey.png"),
    ),
];

/// The tray's state: the icon pictures, the icon's window (for the balloon), and the menu window's mode.
#[derive(Default)]
pub struct TrayState {
    rings: Mutex<Vec<(StateColour, Image<'static>)>>,
    /// The same rings at full size, for the window's taskbar and Alt+Tab icon.
    full_rings: Mutex<Vec<(StateColour, Image<'static>)>>,
    /// Whether the icon is up (read from any thread: the icon itself is only touched on the main thread).
    shown: AtomicBool,
    #[cfg_attr(not(windows), allow(dead_code))]
    icon_hwnd: Mutex<Option<isize>>,
    menu: Mutex<MenuState>,
}

#[derive(Default, Clone, Copy)]
struct MenuState {
    mode: Mode,
    /// Where the next layout puts the window.
    anchor: Option<Anchor>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Menu,
    /// The quit question.
    Confirm,
}

/// Where the window goes: at the pointer (physical pixels) or, without one, in the middle of the work area.
#[derive(Clone, Copy)]
struct Anchor {
    pointer: Option<(i32, i32)>,
    work: Area,
    scale: f64,
}

/// The ring for a state, 32 px.
fn ring(colour: StateColour) -> Option<Image<'static>> {
    let (_, bytes) = RINGS.iter().find(|(c, _)| *c == colour)?;
    let image = Image::from_bytes(bytes).ok()?;
    let px = tray_core::ICON_PX;
    let rgba = tray_core::downscale_rgba(image.rgba(), image.width(), image.height(), px);
    Some(Image::new_owned(rgba, px, px))
}

/// The window's taskbar and Alt+Tab icon: the ring of the state at full size (`Set-RingStateTheme`). Grey
/// (before the first answer) keeps the icon the window has, as the WPF app did.
///
/// The poll and the making of the window both call this; one at a time, each reading the state as it is now,
/// so a slower call can never put back an older colour.
pub fn set_window_icon<R: Runtime>(app: &AppHandle<R>) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE_AT_A_TIME);
    let colour = app.state::<HostState>().life.status().colour;
    if colour == StateColour::Grey {
        return;
    }
    let Some(w) = app.get_webview_window(host::MAIN) else {
        return;
    };
    let Some(image) = full_ring(app, colour) else {
        return;
    };
    if w.set_icon(image).is_ok() {
        host::log(&format!("window icon: {}", tray_core::ring_name(colour)));
    }
}

/// The ring for a state at full size (256 px), decoded once.
fn full_ring<R: Runtime>(app: &AppHandle<R>, colour: StateColour) -> Option<Image<'static>> {
    let state = app.state::<TrayState>();
    let mut rings = lock(&state.full_rings);
    if let Some((_, image)) = rings.iter().find(|(c, _)| *c == colour) {
        return Some(image.clone());
    }
    let (_, bytes) = RINGS.iter().find(|(c, _)| *c == colour)?;
    let image = Image::from_bytes(bytes).ok()?.to_owned();
    rings.push((colour, image.clone()));
    Some(image)
}

fn cached_ring<R: Runtime>(app: &AppHandle<R>, colour: StateColour) -> Option<Image<'static>> {
    let state = app.state::<TrayState>();
    let mut rings = lock(&state.rings);
    if let Some((_, image)) = rings.iter().find(|(c, _)| *c == colour) {
        return Some(image.clone());
    }
    let image = ring(colour)?;
    rings.push((colour, image.clone()));
    Some(image)
}

/// The tray icon, grey until the first answer. Click: open the app; right-click: the menu.
pub fn create<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    app.manage(TrayState::default());
    let mut builder = TrayIconBuilder::with_id(ICON_ID)
        .tooltip(kafka_app_core::PRODUCT_NAME)
        .show_menu_on_left_click(false);
    if let Some(icon) =
        cached_ring(app, StateColour::Grey).or_else(|| app.default_window_icon().cloned())
    {
        builder = builder.icon(icon);
    }
    let tray = builder
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                match button {
                    MouseButton::Left => host::show_main(app),
                    MouseButton::Right => show_menu(app),
                    _ => {}
                }
            }
        })
        .build(app)?;
    #[cfg(windows)]
    {
        // A click on the balloon opens the app too. Setup runs on the main thread, so this runs now.
        let handle = app.clone();
        let hwnd = tray.with_inner_tray_icon(move |inner| {
            let hwnd = inner.window_handle() as isize;
            let app = handle.clone();
            if !kafka_app_core::win::notify::on_balloon_click(
                hwnd,
                Box::new(move || host::show_main(&app)),
            ) {
                host::log("the tray balloon cannot open the app (no subclass)");
            }
            hwnd
        })?;
        *lock(&app.state::<TrayState>().icon_hwnd) = Some(hwnd);
    }
    #[cfg(not(windows))]
    let _ = tray;
    app.state::<TrayState>().shown.store(true, Ordering::SeqCst);
    Ok(())
}

pub fn exists<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<TrayState>()
        .is_some_and(|s| s.shown.load(Ordering::SeqCst))
}

/// Runs `f` with the tray icon on the main thread: the tray library's icon is not thread-safe (it is
/// reference counted without atomics), so it is never touched from the poll or quit threads.
fn on_icon<R: Runtime>(
    app: &AppHandle<R>,
    f: impl FnOnce(&AppHandle<R>, tauri::tray::TrayIcon<R>) + Send + 'static,
) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = handle.tray_by_id(ICON_ID) {
            f(&handle, tray);
        }
    });
}

/// The ring of the state (`Update-TrayState`).
pub fn set_colour<R: Runtime>(app: &AppHandle<R>, colour: StateColour) {
    if let Some(image) = cached_ring(app, colour) {
        on_icon(app, move |_, tray| {
            let _ = tray.set_icon(Some(image));
        });
    }
}

/// The tip (at most 63 characters: `health::tray_tip` cuts it).
pub fn set_tip<R: Runtime>(app: &AppHandle<R>, tip: &str) {
    let tip = tip.to_string();
    on_icon(app, move |_, tray| {
        let _ = tray.set_tooltip(Some(tip));
    });
}

/// The tray icon taken away (Quit, the installer).
pub fn remove<R: Runtime>(app: &AppHandle<R>) {
    hide_menu(app);
    if let Some(state) = app.try_state::<TrayState>() {
        state.shown.store(false, Ordering::SeqCst);
    }
    on_icon(app, |app, tray| {
        let _ = tray.set_visible(false);
        drop(tray);
        app.remove_tray_by_id(ICON_ID);
    });
}

/// A balloon from the tray icon. False when it could not be shown.
pub fn balloon<R: Runtime>(app: &AppHandle<R>, title: &str, text: &str) -> bool {
    #[cfg(windows)]
    {
        let hwnd = *lock(&app.state::<TrayState>().icon_hwnd);
        let shown =
            hwnd.is_some_and(|hwnd| kafka_app_core::win::notify::show_balloon(hwnd, title, text));
        if !shown {
            host::log("the tray balloon could not be shown");
        }
        shown
    }
    #[cfg(not(windows))]
    {
        let _ = (app, title, text);
        false
    }
}

// ---- The menu window ----------------------------------------------------------------------------------------

/// The menu window: frameless, transparent round its glass card, on top, not in the taskbar, hidden until
/// the page has drawn itself and asked for its size (`tray_layout`). No browser keys (Ctrl+R, Ctrl+P, Ctrl+F),
/// as the main window.
fn make_menu_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    host::with_test_args(WebviewWindowBuilder::new(
        app,
        MENU,
        WebviewUrl::App("tray.html".into()),
    ))
    .title(kafka_app_core::PRODUCT_NAME)
    .inner_size(268.0, 420.0)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .decorations(false)
    .transparent(true)
    .background_color(tauri::window::Color(0, 0, 0, 0))
    .shadow(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .focused(true)
    .browser_accelerator_keys(false)
    .build()
    .map(drop)
}

/// What the menu page draws.
#[derive(Clone, Serialize)]
pub struct TrayView {
    mode: Mode,
    /// `TRUE KAFKA TTS  ·  ALPHA 0.12.2`
    header: String,
    colour: StateColour,
    state_line: String,
    items: Vec<MenuItem>,
}

pub fn view<R: Runtime>(app: &AppHandle<R>) -> TrayView {
    let state = app.state::<HostState>();
    let status = state.life.status();
    TrayView {
        mode: lock(&app.state::<TrayState>().menu).mode,
        header: tray_core::menu_header(state.kit_version()),
        colour: status.colour,
        items: tray_core::menu_items(status.online),
        state_line: status.state_line,
    }
}

/// The work area and scale of the monitor at a point (physical pixels).
fn work_at<R: Runtime>(app: &AppHandle<R>, x: f64, y: f64) -> Option<(Area, f64)> {
    let monitor = app
        .monitor_from_point(x, y)
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten())?;
    let r = monitor.work_area();
    let area = Area {
        left: r.position.x,
        top: r.position.y,
        right: r.position.x + r.size.width as i32,
        bottom: r.position.y + r.size.height as i32,
    };
    Some((area, monitor.scale_factor()))
}

/// The menu at the pointer (`Show-TrayMenu`).
pub fn show_menu<R: Runtime>(app: &AppHandle<R>) {
    let Ok(pointer) = app.cursor_position() else {
        return;
    };
    let Some((work, scale)) = work_at(app, pointer.x, pointer.y) else {
        return;
    };
    open(
        app,
        Mode::Menu,
        Anchor {
            pointer: Some((pointer.x as i32, pointer.y as i32)),
            work,
            scale,
        },
    );
}

/// The quit question, in the middle of the window's monitor (or the pointer's when the window is hidden).
pub fn ask_quit<R: Runtime>(app: &AppHandle<R>) {
    let main = app
        .get_webview_window(host::MAIN)
        .filter(|w| w.is_visible().unwrap_or(false));
    let at = main
        .and_then(|w| w.outer_position().ok())
        .map(|p| (f64::from(p.x) + 200.0, f64::from(p.y) + 200.0))
        .or_else(|| app.cursor_position().ok().map(|p| (p.x, p.y)))
        .unwrap_or((0.0, 0.0));
    let Some((work, scale)) = work_at(app, at.0, at.1) else {
        return;
    };
    open(
        app,
        Mode::Confirm,
        Anchor {
            pointer: None,
            work,
            scale,
        },
    );
}

fn open<R: Runtime>(app: &AppHandle<R>, mode: Mode, anchor: Anchor) {
    {
        let state = app.state::<TrayState>();
        let mut menu = lock(&state.menu);
        menu.mode = mode;
        menu.anchor = Some(anchor);
    }
    if app.get_webview_window(MENU).is_some() {
        let _ = app.emit_to(MENU, OPEN_EVENT, view(app));
        return;
    }
    // The first time: made off the main thread (this may run in the tray icon's event handler, and making a
    // window there would wait on itself). The page draws itself from tray_state once it has loaded.
    let app = app.clone();
    std::thread::spawn(move || {
        if let Err(e) = make_menu_window(&app) {
            host::log(&format!("no tray menu window: {e}"));
        }
    });
}

/// The page has drawn itself at `width` x `height` (CSS pixels): place the window, size it, show it, and
/// give it the focus (so a click anywhere else closes it, as a menu does).
pub fn layout<R: Runtime>(app: &AppHandle<R>, width: f64, height: f64) {
    let Some(w) = app.get_webview_window(MENU) else {
        return;
    };
    let Some(Anchor {
        pointer,
        work,
        scale,
    }) = lock(&app.state::<TrayState>().menu).anchor.take()
    else {
        return;
    };
    let (width, height) = (width.clamp(120.0, 640.0), height.clamp(80.0, 720.0));
    let size = (
        (width * scale).round() as i32,
        (height * scale).round() as i32,
    );
    let (x, y) = match pointer {
        Some(at) => tray_core::menu_position(at, size, work, (10.0 * scale).round() as i32),
        None => tray_core::centred(size, work),
    };
    // Placed first, then sized in the target monitor's pixels: a window moved onto a monitor of another
    // scale would otherwise be sized for the one it came from.
    let _ = w.set_position(PhysicalPosition::new(x, y));
    let _ = w.set_size(PhysicalSize::new(
        size.0.max(1) as u32,
        size.1.max(1) as u32,
    ));
    let _ = w.show();
    let _ = w.set_always_on_top(true);
    let _ = w.set_focus();
}

/// Hides the menu (a click elsewhere, Esc, an item chosen, Keep running).
pub fn hide_menu<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window(MENU) {
        let _ = w.hide();
    }
    if let Some(state) = app.try_state::<TrayState>() {
        lock(&state.menu).anchor = None;
    }
}

/// The menu lost the focus: it hides, as a menu does. The quit question stays until it is answered.
pub fn on_menu_blur<R: Runtime>(app: &AppHandle<R>) {
    if lock(&app.state::<TrayState>().menu).mode == Mode::Menu {
        hide_menu(app);
    }
}

/// A menu item chosen (`New-TrayMenu`'s handlers). Errors go to `app.log`, never up.
pub fn action<R: Runtime>(app: &AppHandle<R>, item: TrayItem) {
    hide_menu(app);
    let install_dir = app.state::<HostState>().install_dir.clone();
    match item {
        TrayItem::Open => host::show_main(app),
        TrayItem::TestVoice => host::run_kit_cmd(&install_dir, "Test Kafka Voice.cmd"),
        TrayItem::Server => {
            let app = app.clone();
            std::thread::spawn(move || {
                host::restart_server(&app);
            });
        }
        TrayItem::FreeVram => {
            let app = app.clone();
            std::thread::spawn(move || host::free_vram(&app));
        }
        TrayItem::CheckUpdates => host::check_updates(app),
        TrayItem::Doctor => host::run_kit_cmd(&install_dir, "Kafka Doctor.cmd"),
        TrayItem::Logs => host::open_logs_folder(),
        TrayItem::Quit => {
            host::request_quit(app, false, false);
        }
    }
}
