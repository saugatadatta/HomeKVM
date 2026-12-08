// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("HomeKVM is a Windows app.");

mod activity;
mod autostart;
mod clipboard;
mod config;
mod devices;
mod files;
mod icon;
mod icon_art;
mod identity;
mod input;
mod menu_icons;
mod net;
mod notice;
mod peers;
mod profile;
mod proto;
mod state;
mod tls;
mod tray;
mod vfiles;
mod ui;
mod update;
mod update_message;
mod win;

use std::sync::Arc;

/// Two columns side by side; the height fits the content (ui.rs).
pub const WINDOW_WIDTH: f32 = 860.0;

/// No DLL is ever loaded from the folder the exe sits in (often Downloads, where
/// anything can be dropped) or the current folder:
/// - the exe's own imports come only from System32 (the linker flag in build.rs);
/// - the current folder is taken out of the search;
/// - the one DLL loaded by name later, OpenGL for the window, is loaded now from
///   System32 by its full path, so the later load by name gets this one.
///
/// (A process-wide "System32 only" rule would also apply to graphics drivers, which load
/// helper DLLs from their own folders, and could break the window on some PCs.)
fn harden_dll_loading() {
    use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, SetDllDirectoryW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    let empty = [0u16];
    let opengl: Vec<u16> = "opengl32.dll".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        SetDllDirectoryW(empty.as_ptr());
        LoadLibraryExW(opengl.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}

/// Release builds have no console: problems before the window exists are shown in a
/// message box.
fn tell_user(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide("HomeKVM"));
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

fn main() {
    harden_dll_loading();
    // One copy per user session. Starting it again opens the running copy's window.
    // Right after an update, the previous version is still closing: wait for it.
    let after_update = std::env::args().any(|a| a == update::AFTER_UPDATE);
    let mut first = win::acquire_single_instance();
    for _ in 0..(if after_update { 100 } else { 0 }) {
        if first {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        first = win::acquire_single_instance();
    }
    if !first {
        win::signal_running_instance();
        return;
    }

    let cfg = config::load();
    let first_run = config::first_run();
    if let Err(e) = autostart::apply(cfg.start_at_login) {
        autostart::remember_error(format!("Start when I sign in: {e}"));
    }

    let shared = Arc::new(state::Shared::default());
    shared.set_layout(&cfg.layout);
    let tray = tray::spawn(shared.clone());
    win::listen_for_show_requests();

    // Network changes redraw the window and the tray icon.
    let on_change: Arc<dyn Fn() + Send + Sync> = {
        let tray = tray.clone();
        Arc::new(move || {
            win::request_repaint();
            tray.refresh();
        })
    };
    let net = net::start(shared.clone(), cfg.device_name.clone(), on_change.clone());
    update::start(shared.clone(), on_change);
    // Sharing follows the settings from the start, even before the window opens.
    let attached = devices::scan();
    ui::apply_settings(&cfg, &attached);
    net.send(net::Cmd::SetSharing(ui::shares_input(&cfg, &attached)));

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(profile::title())
            // Fixed width, no resizing, no maximize. The height fits the content (ui.rs).
            .with_inner_size([WINDOW_WIDTH, 640.0])
            .with_resizable(false)
            .with_maximize_button(false)
            // Start in the tray; the window opens from the tray icon. The very first
            // start opens it right away (see below).
            .with_visible(false)
            .with_icon(icon::window_icon()),
        ..Default::default()
    };

    let result = eframe::run_native(
        "HomeKVM",
        options,
        Box::new(move |cc| {
            win::register_main_window(cc);
            if first_run {
                // Just installed: open the window, so the new user sees HomeKVM. Saving the
                // settings now makes the next starts go to the tray as usual.
                win::show_main_window();
                let _ = config::save(&cfg);
            }
            Ok(Box::new(ui::App::new(&cc.egui_ctx, cfg, shared, tray, net)))
        }),
    );
    if let Err(e) = result {
        tell_user(&format!("HomeKVM's window couldn't start: {e}"));
    }
}
