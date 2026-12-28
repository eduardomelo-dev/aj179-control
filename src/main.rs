#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod hardware;
mod services;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONINFORMATION, MB_OK, SW_SHOWNORMAL,
};

use hardware::models::Profile;
use services::mouse_manager::MouseManager;
use services::polling_rate::PollingRateTester;
use services::tray_icon::create_battery_icon;

const TRAY_ID: &str = "aj179-tray";
const GITHUB_URL: &str = "https://github.com/eduardomelo-dev";

struct AppState {
    mouse: Arc<MouseManager>,
    hz_tester: Arc<PollingRateTester>,
    hz_emitting: Arc<AtomicBool>,
}

#[derive(Clone, Serialize)]
struct ToastPayload {
    kind: &'static str,
    text: String,
}

fn wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn apply_windows_frameless_chrome(window: &tauri::WebviewWindow) {
    if let Ok(raw_hwnd) = window.hwnd() {
        let hwnd = raw_hwnd.0 as HWND;
        unsafe {
            // DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2
            let round: u32 = 2;
            let _ = DwmSetWindowAttribute(
                hwnd,
                33,
                &round as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );
            // DWMWA_BORDER_COLOR = 34 -> subtle dark border #242422 (COLORREF 0x00BBGGRR)
            let border_color: u32 = 0x0022_2424;
            let _ = DwmSetWindowAttribute(
                hwnd,
                34,
                &border_color as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
}

fn restore_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn build_tray_menu(app: &AppHandle, mouse: &MouseManager) -> tauri::Result<Menu<tauri::Wry>> {
    let snap = mouse.snapshot();

    let open_item = MenuItem::with_id(app, "open", "Abrir AJ179 Control", true, None::<&str>)?;
    let sync_item = MenuItem::with_id(app, "sync", "Sincronizar agora", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;

    let profiles_sub = Submenu::new(app, "Perfis", true)?;
    for p in &snap.store.profiles {
        let is_active = p.id == snap.store.active_profile_id;
        let item = CheckMenuItem::with_id(
            app,
            format!("profile:{}", p.id),
            &p.name,
            true,
            is_active,
            None::<&str>,
        )?;
        profiles_sub.append(&item)?;
    }

    let guard_item = CheckMenuItem::with_id(
        app,
        "toggle_guard",
        "Guardião (Auto-Sync)",
        true,
        snap.store.auto_guard_enabled,
        None::<&str>,
    )?;
    let startup_item = CheckMenuItem::with_id(
        app,
        "toggle_startup",
        "Iniciar com o Windows",
        true,
        snap.start_with_windows,
        None::<&str>,
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;

    Menu::with_items(
        app,
        &[
            &open_item,
            &sync_item,
            &sep1,
            &profiles_sub,
            &guard_item,
            &startup_item,
            &sep2,
            &quit_item,
        ],
    )
}

fn push_state_to_ui_and_tray(app: &AppHandle, mouse: &MouseManager) {
    let snap = mouse.snapshot();

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let bat = snap.status.battery_percent.map(i32::from).unwrap_or(-1);
        let icon = create_battery_icon(bat, snap.status.mouse_online, snap.status.is_charging);
        let _ = tray.set_icon(Some(icon));

        let cur_dpi = snap
            .active_profile
            .dpi_stages
            .get(snap.active_profile.active_dpi_index)
            .map(|s| s.x)
            .unwrap_or(800);

        let tip = if snap.status.mouse_online {
            let bat_txt = snap
                .status
                .battery_percent
                .map(|b| format!("{b}%{}", if snap.status.is_charging { " ⚡" } else { "" }))
                .unwrap_or_else(|| "—".into());
            format!(
                "AJ179 • {} • {} DPI • {}Hz",
                bat_txt, cur_dpi, snap.active_profile.polling_rate_hz
            )
        } else if snap.status.connected {
            format!("AJ179 • {} (repouso)", snap.status.connection_label)
        } else {
            "AJ179 • Desconectado".into()
        };
        let _ = tray.set_tooltip(Some(tip));

        if let Ok(menu) = build_tray_menu(app, mouse) {
            let _ = tray.set_menu(Some(menu));
        }
    }

    let _ = app.emit("state-update", &snap);
}

#[tauri::command]
fn ui_action(app: AppHandle, state: State<'_, AppState>, payload: Value) {
    let action = payload.get("action").and_then(Value::as_str).unwrap_or("");

    match action {
        "getState" => push_state_to_ui_and_tray(&app, &state.mouse),
        "applyProfile" => {
            if let Some(prof_val) = payload.get("profile") {
                if let Ok(profile) = serde_json::from_value::<Profile>(prof_val.clone()) {
                    state.mouse.apply_profile(profile);
                }
            }
        }
        "switchProfile" => {
            if let Some(id) = payload.get("id").and_then(Value::as_str) {
                state.mouse.switch_profile(id.to_string());
            }
        }
        "createProfile" => {
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Novo perfil");
            state.mouse.create_profile(name.to_string());
        }
        "renameProfile" => {
            if let (Some(id), Some(name)) = (
                payload.get("id").and_then(Value::as_str),
                payload.get("name").and_then(Value::as_str),
            ) {
                state.mouse.rename_profile(id.to_string(), name.to_string());
            }
        }
        "deleteProfile" => {
            if let Some(id) = payload.get("id").and_then(Value::as_str) {
                state.mouse.delete_profile(id.to_string());
            }
        }
        "exportProfile" => {
            let id = payload
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| state.mouse.snapshot().store.active_profile_id);
            state.mouse.export_profile(id);
        }
        "importProfile" => {
            if let Some(json) = payload.get("json").and_then(Value::as_str) {
                state.mouse.import_profile(json.to_string());
            }
        }
        "forceSync" => state.mouse.force_sync(),
        "readFromMouse" => state.mouse.read_from_mouse(),
        "factoryReset" => state.mouse.factory_reset(),
        "startHzTest" => {
            state.hz_tester.start();
            let stats = state.hz_tester.sample_snapshot();
            let _ = app.emit("hz-update", &stats);

            if !state.hz_emitting.swap(true, Ordering::SeqCst) {
                let app_clone = app.clone();
                let tester = Arc::clone(&state.hz_tester);
                let flag = Arc::clone(&state.hz_emitting);
                std::thread::spawn(move || {
                    while flag.load(Ordering::SeqCst) && tester.is_active() {
                        std::thread::sleep(Duration::from_millis(80));
                        if !flag.load(Ordering::SeqCst) {
                            break;
                        }
                        let snap = tester.sample_snapshot();
                        let _ = app_clone.emit("hz-update", &snap);
                    }
                    flag.store(false, Ordering::SeqCst);
                });
            }
        }
        "stopHzTest" => {
            state.hz_emitting.store(false, Ordering::SeqCst);
            state.hz_tester.stop();
            let stats = state.hz_tester.sample_snapshot();
            let _ = app.emit("hz-update", &stats);
        }
        "resetHzTest" => {
            state.hz_tester.reset();
            let stats = state.hz_tester.sample_snapshot();
            let _ = app.emit("hz-update", &stats);
        }
        "setSettings" => {
            let ag = payload.get("autoGuard").and_then(Value::as_bool);
            let ct = payload.get("closeToTray").and_then(Value::as_bool);
            let sw = payload.get("startWithWindows").and_then(Value::as_bool);
            state.mouse.set_settings(ag, ct, sw);
        }
        "setDemo" => {
            if let Some(enabled) = payload.get("enabled").and_then(Value::as_bool) {
                state.mouse.set_demo(enabled);
            }
        }
        _ => {}
    }
}

#[tauri::command]
fn win_minimize(window: tauri::WebviewWindow) {
    let _ = window.minimize();
}

#[tauri::command]
fn win_close(app: AppHandle, window: tauri::WebviewWindow, state: State<'_, AppState>) {
    if state.mouse.close_to_tray() {
        let _ = window.hide();
    } else {
        state.hz_emitting.store(false, Ordering::SeqCst);
        state.hz_tester.stop();
        state.mouse.stop();
        app.exit(0);
    }
}

#[tauri::command]
fn win_start_drag(window: tauri::WebviewWindow) {
    let _ = window.start_dragging();
}

#[tauri::command]
fn open_github() {
    let op = wide_null("open");
    let url = wide_null(GITHUB_URL);
    unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            op.as_ptr(),
            url.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn run_diag() {
    let mgr = MouseManager::new();
    mgr.start();
    std::thread::sleep(Duration::from_millis(2000));
    let snap = mgr.snapshot();
    let raw = mgr.raw_identity();
    for line in &snap.logs {
        println!("{line}");
    }
    let raw_hex = if raw.is_empty() {
        "--".into()
    } else {
        raw.iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    println!(
        "Connected={} Online={} Mode={} Model={} Protocol={} Bat={:?} Charging={} FW={} Lock={:?}",
        snap.status.connected,
        snap.status.mouse_online,
        snap.status.connection_mode,
        snap.status.device_name,
        snap.status.protocol,
        snap.status.battery_percent,
        snap.status.is_charging,
        snap.status.firmware_version,
        snap.status.write_lock,
    );
    println!("RawIdentity={raw_hex}");
    mgr.stop();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|a| a.eq_ignore_ascii_case("--diag")) {
        run_diag();
        return;
    }

    let mutex_name = wide_null("Local\\AJ179Control_SingleInstance");
    let _mutex_handle = unsafe {
        let h = CreateMutexW(ptr::null(), 1, mutex_name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let msg = wide_null(
                "O AJ179 Control já está rodando na bandeja do sistema (perto do relógio).",
            );
            let title = wide_null("AJ179 Control");
            MessageBoxW(
                ptr::null_mut(),
                msg.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONINFORMATION,
            );
            return;
        }
        h
    };

    let start_minimized = args.iter().any(|a| a.eq_ignore_ascii_case("--minimized"));
    let start_demo = args.iter().any(|a| a.eq_ignore_ascii_case("--demo"));
    let mouse = MouseManager::new();
    let hz_tester = PollingRateTester::global();
    let hz_emitting = Arc::new(AtomicBool::new(false));

    tauri::Builder::default()
        .manage(AppState {
            mouse: Arc::clone(&mouse),
            hz_tester: Arc::clone(&hz_tester),
            hz_emitting: Arc::clone(&hz_emitting),
        })
        .invoke_handler(tauri::generate_handler![
            ui_action,
            win_minimize,
            win_close,
            win_start_drag,
            open_github
        ])
        .setup(move |app| {
            let app_handle = app.handle().clone();

            if let Some(win) = app.get_webview_window("main") {
                apply_windows_frameless_chrome(&win);
                if !start_minimized {
                    let _ = win.show();
                }

                let win_clone = win.clone();
                let mgr_close = Arc::clone(&mouse);
                let hz_stop = Arc::clone(&hz_tester);
                let hz_flag = Arc::clone(&hz_emitting);
                win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        if mgr_close.close_to_tray() {
                            api.prevent_close();
                            let _ = win_clone.hide();
                        } else {
                            hz_flag.store(false, Ordering::SeqCst);
                            hz_stop.stop();
                            mgr_close.stop();
                        }
                    }
                });
            }

            let init_menu = build_tray_menu(&app_handle, &mouse)?;
            let init_icon = create_battery_icon(-1, false, false);
            let mgr_menu = Arc::clone(&mouse);
            let hz_menu_stop = Arc::clone(&hz_tester);
            let hz_menu_flag = Arc::clone(&hz_emitting);

            TrayIconBuilder::with_id(TRAY_ID)
                .icon(init_icon)
                .tooltip("AJ179 Control • Desconectado")
                .menu(&init_menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        restore_window(tray.app_handle());
                    }
                })
                .on_menu_event(move |app, event| {
                    let id = event.id().as_ref();
                    if id == "open" {
                        restore_window(app);
                    } else if id == "sync" {
                        mgr_menu.force_sync();
                    } else if let Some(pid) = id.strip_prefix("profile:") {
                        mgr_menu.switch_profile(pid.to_string());
                    } else if id == "toggle_guard" {
                        let next = !mgr_menu.snapshot().store.auto_guard_enabled;
                        mgr_menu.set_settings(Some(next), None, None);
                    } else if id == "toggle_startup" {
                        let next = !MouseManager::get_start_with_windows();
                        mgr_menu.set_settings(None, None, Some(next));
                    } else if id == "quit" {
                        hz_menu_flag.store(false, Ordering::SeqCst);
                        hz_menu_stop.stop();
                        mgr_menu.stop();
                        app.exit(0);
                    }
                })
                .build(app)?;

            let app_cb = app_handle.clone();
            let mgr_cb = Arc::clone(&mouse);
            mouse.set_on_change(move || {
                push_state_to_ui_and_tray(&app_cb, &mgr_cb);
            });

            let app_toast = app_handle.clone();
            mouse.set_on_toast(move |kind, text| {
                let _ = app_toast.emit("toast", ToastPayload { kind, text });
            });

            mouse.start();
            if start_demo {
                mouse.set_demo(true);
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Erro ao iniciar AJ179 Control");
}
