//! A plain window of the system with its web engine inside.

use crate::bridge::{Bridge, Say, picked};
use crate::link;
use brainlink_proto::ipc;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{ResizeDirection, Window, WindowBuilder};
use wry::http::{Response, StatusCode};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

// Windows allows only known schemes, so wry turns the name into a host there.
const HOME: &str = if cfg!(windows) { "http://brainlink.localhost/" } else { "brainlink://localhost/" };

pub fn run(place: &str) {
    // The name by which a Linux desktop finds brainlink.desktop and its icon.
    #[cfg(target_os = "linux")]
    gtk::glib::set_prgname(Some("brainlink"));
    let events = EventLoopBuilder::<Say>::with_user_event().build();
    #[cfg(target_os = "linux")]
    gtk::gdk::set_program_class("brainlink");

    let (size, position, maximized) = remembered();
    let own = saved()["frame"] == "own";
    let mut builder = WindowBuilder::new()
        .with_title("BrainLink")
        .with_inner_size(size)
        .with_min_inner_size(LogicalSize::new(420.0, 480.0))
        .with_maximized(maximized)
        .with_decorations(!own)
        // For tests, which must not get in the way of whoever works here.
        .with_focused(std::env::var_os("BRAINLINK_NO_FOCUS").is_none())
        // Shown once the page has its colours, so nothing flashes.
        .with_visible(false);
    // Only where that place still exists: a monitor may be gone.
    if let Some(at) = position.filter(|at| events.monitor_from_point(at.x + 80.0, at.y + 20.0).is_some()) {
        builder = builder.with_position(at);
    }
    #[cfg(windows)]
    {
        let icon = tao::platform::windows::IconExtWindows::from_resource(1, None).ok();
        builder = builder.with_window_icon(icon);
    }
    let window = builder.build(&events).expect("a window");

    let proxy = events.create_proxy();
    let bridge = Bridge::new(Arc::new({
        let proxy = std::sync::Mutex::new(proxy);
        move |say| drop(proxy.lock().unwrap_or_else(|e| e.into_inner()).send_event(say))
    }));
    // Cookies and caches of the web engine, and the settings of the page.
    let mut context = WebContext::new(Some(ipc::home().join("window")));
    let view = match page(&window, &mut context, bridge, place, &frame(own, maximized)) {
        Ok(view) => view,
        Err(e) => return explain(&e.to_string()),
    };

    // A page that does not start must not leave an invisible program.
    let latest = Instant::now() + Duration::from_secs(4);
    let mut shown = false;
    let mut was_maximized = maximized;
    events.run(move |event, _, flow| {
        match event {
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) if !shown => {
                shown = true;
                window.set_visible(true);
            }
            Event::UserEvent(say) => match say {
                Say::Answer(id, value) => tell(&view, "answer", &format!("{id},{value}")),
                Say::Event(value) => tell(&view, "event", &value.to_string()),
                Say::Dark(dark) => {
                    title_bar(&window, dark);
                    if !shown {
                        shown = true;
                        window.set_visible(true);
                    }
                }
                Say::Pick(id) => {
                    let value = picked(pick_folder(&window));
                    tell(&view, "answer", &format!("{id},{value}"));
                }
                Say::Window(what) => act(&window, &what),
                // Wayland wants to know this before the window exists, so
                // another one takes its place.
                Say::Frame(wanted) if wanted != own => {
                    remember(&window);
                    let mut saved = saved();
                    saved["frame"] = json!(if wanted { "own" } else { "system" });
                    let _ = std::fs::write(self::place(), saved.to_string());
                    link::restart("#/einstellungen");
                    return *flow = ControlFlow::Exit;
                }
                Say::Frame(_) => {}
                Say::Close => {
                    remember(&window);
                    return *flow = ControlFlow::Exit;
                }
            },
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                remember(&window);
                return *flow = ControlFlow::Exit;
            }
            Event::WindowEvent { event: WindowEvent::Resized(_size), .. } => {
                #[cfg(windows)]
                rest(&view, _size.width == 0);
                if was_maximized != window.is_maximized() {
                    was_maximized = !was_maximized;
                    tell(&view, "frame", &frame(own, was_maximized));
                }
            }
            _ => {}
        }
        *flow = if shown { ControlFlow::Wait } else { ControlFlow::WaitUntil(latest) };
    });
}

/// What the page has to know to draw its title bar.
fn frame(own: bool, maximized: bool) -> String {
    json!({"own": own, "maximized": maximized}).to_string()
}

fn act(window: &Window, what: &str) {
    use ResizeDirection::*;
    let edge = match what {
        "drag" => return drop(window.drag_window()),
        "minimize" => return window.set_minimized(true),
        "maximize" => return window.set_maximized(!window.is_maximized()),
        "n" => North,
        "ne" => NorthEast,
        "e" => East,
        "se" => SouthEast,
        "s" => South,
        "sw" => SouthWest,
        "w" => West,
        "nw" => NorthWest,
        _ => return,
    };
    let _ = window.drag_resize_window(edge);
}

fn page(window: &Window, context: &mut WebContext, bridge: Bridge, place: &str, frame: &str) -> wry::Result<WebView> {
    let builder = WebViewBuilder::new_with_web_context(context)
        .with_custom_protocol("brainlink".into(), |_, req| {
            let found = brainlink_ui::file(req.uri().path());
            let status = if found.is_some() { StatusCode::OK } else { StatusCode::NOT_FOUND };
            let (kind, body) = found.unwrap_or(("text/plain", Cow::Borrowed(b"not found")));
            Response::builder()
                .status(status)
                .header("Content-Type", kind)
                .header("Content-Security-Policy", brainlink_ui::CSP)
                .header("X-Content-Type-Options", "nosniff")
                .body(body)
                .expect("a valid answer")
        })
        .with_ipc_handler(move |req| {
            // Nobody else ever gets into this window. This is the second lock.
            if req.uri().to_string().starts_with(HOME) {
                bridge.ask(req.body());
            }
        })
        // Links open in the browser of the user.
        .with_navigation_handler(|url| {
            let ours = url.starts_with(HOME);
            if !ours {
                link::browse(&url);
            }
            ours
        })
        .with_new_window_req_handler(|url, _| {
            link::browse(&url);
            NewWindowResponse::Deny
        })
        .with_initialization_script(format!("window.brainlinkFrame = {frame};"))
        .with_background_color((15, 17, 20, 255))
        .with_hotkeys_zoom(true)
        .with_general_autofill_enabled(false)
        .with_devtools(cfg!(debug_assertions))
        .with_url(format!("{HOME}{place}"));
    #[cfg(windows)]
    {
        use wry::WebViewBuilderExtWindows;
        builder.with_additional_browser_args(ARGS).with_browser_extensions_enabled(false).build(window)
    }
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        // Leave the graphics acceleration alone here: without it, WebKitGTK
        // runs the page but the window stays empty.
        builder.build_gtk(window.default_vbox().expect("a box in the window"))
    }
}

/// The engine is a whole browser. This page needs little of it. Without the
/// graphics card it takes less memory, and the map still runs smoothly.
#[cfg(windows)]
const ARGS: &str = "--disable-gpu --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,Translate,OptimizationHints,MediaRouter \
    --disable-background-networking --disable-component-update --disable-domain-reliability --disable-sync \
    --no-first-run --renderer-process-limit=1";

fn tell(view: &WebView, what: &str, args: &str) {
    let _ = view.evaluate_script(&format!("window.brainlink?.{what}({args})"));
}

/// Minimized, the page gives back memory and stops to draw.
#[cfg(windows)]
fn rest(view: &WebView, minimized: bool) {
    use wry::{MemoryUsageLevel, WebViewExtWindows};
    let _ = view.set_visible(!minimized);
    let _ = view.set_memory_usage_level(if minimized { MemoryUsageLevel::Low } else { MemoryUsageLevel::Normal });
}

/// The title bar takes the colour of the sidebar.
fn title_bar(window: &Window, dark: bool) {
    window.set_theme(Some(if dark { tao::window::Theme::Dark } else { tao::window::Theme::Light }));
    #[cfg(windows)]
    {
        use tao::platform::windows::WindowExtWindows;
        use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DwmSetWindowAttribute};
        // 0x00BBGGRR, like `--side` in style.css
        let colour: u32 = if dark { 0x000f_0d0b } else { 0x00f0_eeec };
        // SAFETY: the window exists, and the value is a u32 as this attribute wants.
        unsafe {
            DwmSetWindowAttribute(window.hwnd() as _, DWMWA_CAPTION_COLOR as u32, (&raw const colour).cast(), 4);
        }
    }
}

#[cfg(windows)]
fn pick_folder(window: &Window) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title("Ordner des Projekts wählen").set_parent(window).pick_folder()
}

#[cfg(target_os = "linux")]
fn pick_folder(window: &Window) -> Option<PathBuf> {
    use gtk::prelude::*;
    use tao::platform::unix::WindowExtUnix;
    let dialog = gtk::FileChooserNative::new(
        Some("Ordner des Projekts wählen"),
        Some(window.gtk_window()),
        gtk::FileChooserAction::SelectFolder,
        Some("Verbinden"),
        Some("Abbrechen"),
    );
    (dialog.run() == gtk::ResponseType::Accept).then(|| dialog.filename()).flatten()
}

/// Without the web engine there is no page that could say so.
fn explain(problem: &str) {
    #[cfg(windows)]
    {
        let text = format!(
            "Das Fenster braucht „Microsoft Edge WebView2“. Windows 11 bringt es mit, sonst gibt es es kostenlos bei Microsoft.\n\n{problem}"
        );
        rfd::MessageDialog::new().set_title("BrainLink").set_description(text).show();
    }
    #[cfg(not(windows))]
    eprintln!("brainlink-app: {problem}");
}

// --- where the window was ------------------------------------------------------

fn place() -> PathBuf {
    ipc::home().join("window.json")
}

fn saved() -> Value {
    let saved = std::fs::read(place()).ok().and_then(|b| serde_json::from_slice(&b).ok());
    saved.filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn remembered() -> (LogicalSize<f64>, Option<PhysicalPosition<f64>>, bool) {
    let saved = saved();
    let number = |name: &str| saved[name].as_f64();
    let size =
        LogicalSize::new(number("width").unwrap_or(1320.0).max(420.0), number("height").unwrap_or(860.0).max(480.0));
    let position = number("x").zip(number("y")).map(|(x, y)| PhysicalPosition::new(x, y));
    (size, position, saved["maximized"] == true)
}

fn remember(window: &Window) {
    if window.is_minimized() {
        return;
    }
    let mut saved = saved();
    // While it fills the screen, the size from before is the interesting one.
    if !window.is_maximized() {
        let size: PhysicalSize<u32> = window.inner_size();
        let size = size.to_logical::<f64>(window.scale_factor());
        (saved["width"], saved["height"]) = (json!(size.width.round()), json!(size.height.round()));
        if let Ok(at) = window.outer_position() {
            (saved["x"], saved["y"]) = (json!(at.x), json!(at.y));
        }
    }
    saved["maximized"] = json!(window.is_maximized());
    let _ = std::fs::write(place(), saved.to_string());
}
