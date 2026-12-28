//! Actor-based mouse manager implementing docs/contrato-ui.md.
//! A single worker thread owns the active `Box<dyn Mouse>` so `snapshot()` never blocks on HID I/O.

use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, SYSTEMTIME};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};

use crate::hardware::models::{
    clean_name, is_safe_id, Caps, Profile, Status, Store, MAX_PROFILES, STAGE_COUNT,
};
use crate::hardware::mouse::{Error, Group, Mouse, Notice, Presence};
use crate::hardware::novo::{self, Novo};
use crate::hardware::sim::Sim;
use crate::hardware::win32_hid;

const MAX_LOGS: usize = 120;
const MAX_IMPORT_BYTES: usize = 1024 * 1024;
const SCAN_INTERVAL: Duration = Duration::from_millis(1500);
const POLL_WAIT: Duration = Duration::from_millis(80);
const PRESENCE_INTERVAL: Duration = Duration::from_millis(3000);
const RUN_KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE_NAME: &str = "AJ179Control";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatePayload {
    pub status: Status,
    pub caps: Caps,
    pub store: Store,
    pub active_profile: Profile,
    pub start_with_windows: bool,
    pub logs: Vec<String>,
}

type ChangeCallback = Arc<dyn Fn() + Send + Sync>;
type ToastCallback = Arc<dyn Fn(&'static str, String) + Send + Sync>;

struct SharedState {
    store: Store,
    status: Status,
    caps: Caps,
    logs: Vec<String>,
    raw_identity: Vec<u8>,
    first_run_import_pending: bool,
}

enum Cmd {
    ApplyProfile(Profile),
    SwitchProfile(String),
    CreateProfile(String),
    RenameProfile(String, String),
    DeleteProfile(String),
    ImportProfile(String),
    ForceSync,
    ReadFromMouse,
    FactoryReset,
    SetDemo(bool),
    #[cfg(test)]
    SetDemoSim(Sim),
    #[cfg(test)]
    SetDemoMouse(Box<dyn Mouse>),
    Stop,
}

pub struct MouseManager {
    store_path: PathBuf,
    shared: Arc<Mutex<SharedState>>,
    tx: Mutex<Option<Sender<Cmd>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    running: Arc<AtomicBool>,
    on_change: Arc<Mutex<Option<ChangeCallback>>>,
    on_toast: Arc<Mutex<Option<ToastCallback>>>,
}

impl MouseManager {
    pub fn new() -> Arc<Self> {
        let base_dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("AJ179Control");
        let _ = fs::create_dir_all(&base_dir);
        Self::with_path(base_dir.join("profiles.json"))
    }

    pub fn with_path(store_path: PathBuf) -> Arc<Self> {
        let default_caps = novo::caps(0x95, 0x08);
        let mut first_run_import_pending = false;
        let mut store = if store_path.exists() {
            match fs::read_to_string(&store_path)
                .ok()
                .and_then(|s| serde_json::from_str::<Store>(&s).ok())
            {
                Some(loaded) => loaded,
                None => {
                    first_run_import_pending = true;
                    Store::default()
                }
            }
        } else {
            first_run_import_pending = true;
            Store::default()
        };
        store.repair();
        for p in &mut store.profiles {
            p.sanitize(&default_caps);
        }

        let status = Status {
            buttons_known: store.buttons_written,
            ..Status::default()
        };

        Arc::new(Self {
            store_path,
            shared: Arc::new(Mutex::new(SharedState {
                store,
                status,
                caps: default_caps,
                logs: Vec::new(),
                raw_identity: Vec::new(),
                first_run_import_pending,
            })),
            tx: Mutex::new(None),
            worker: Mutex::new(None),
            running: Arc::new(AtomicBool::new(false)),
            on_change: Arc::new(Mutex::new(None)),
            on_toast: Arc::new(Mutex::new(None)),
        })
    }

    pub fn set_on_change<F: Fn() + Send + Sync + 'static>(&self, cb: F) {
        *self.on_change.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(cb));
    }

    pub fn set_on_toast<F: Fn(&'static str, String) + Send + Sync + 'static>(&self, cb: F) {
        *self.on_toast.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(cb));
    }

    pub fn snapshot(&self) -> StatePayload {
        let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        StatePayload {
            status: g.status.clone(),
            caps: g.caps.clone(),
            store: g.store.clone(),
            active_profile: g.store.active().clone(),
            start_with_windows: Self::get_start_with_windows(),
            logs: g.logs.clone(),
        }
    }

    pub fn raw_identity(&self) -> Vec<u8> {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .raw_identity
            .clone()
    }

    pub fn close_to_tray(&self) -> bool {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .store
            .close_to_tray
    }

    pub fn start(self: &Arc<Self>) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        *self.tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);

        let ctx = WorkerCtx {
            store_path: self.store_path.clone(),
            shared: Arc::clone(&self.shared),
            running: Arc::clone(&self.running),
            on_change: Arc::clone(&self.on_change),
            on_toast: Arc::clone(&self.on_toast),
        };
        let handle = std::thread::Builder::new()
            .name("aj179-hid-worker".into())
            .spawn(move || ctx.run(rx))
            .ok();
        *self.worker.lock().unwrap_or_else(|e| e.into_inner()) = handle;
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(tx) = self.tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = tx.send(Cmd::Stop);
        }
        if let Some(handle) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }

    fn send(&self, cmd: Cmd) {
        if let Some(tx) = self.tx.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.send(cmd);
        }
    }

    fn notify_change(&self) {
        if let Some(cb) = self
            .on_change
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            cb();
        }
    }

    fn save_store(&self) {
        save_store_to_disk(&self.store_path, &self.shared);
    }

    fn log(&self, msg: impl AsRef<str>) {
        push_log(&self.shared, msg.as_ref());
    }

    pub fn apply_profile(&self, profile: Profile) {
        self.send(Cmd::ApplyProfile(profile));
    }

    pub fn switch_profile(&self, id: String) {
        self.send(Cmd::SwitchProfile(id));
    }

    pub fn create_profile(&self, name: String) {
        self.send(Cmd::CreateProfile(name));
    }

    pub fn rename_profile(&self, id: String, name: String) {
        self.send(Cmd::RenameProfile(id, name));
    }

    pub fn delete_profile(&self, id: String) {
        self.send(Cmd::DeleteProfile(id));
    }

    pub fn import_profile(&self, json: String) {
        self.send(Cmd::ImportProfile(json));
    }

    pub fn force_sync(&self) {
        self.send(Cmd::ForceSync);
    }

    pub fn read_from_mouse(&self) {
        self.send(Cmd::ReadFromMouse);
    }

    pub fn factory_reset(&self) {
        self.send(Cmd::FactoryReset);
    }

    pub fn set_demo(&self, enabled: bool) {
        self.send(Cmd::SetDemo(enabled));
    }

    #[cfg(test)]
    pub fn set_demo_sim(&self, sim: Sim) {
        self.send(Cmd::SetDemoSim(sim));
    }

    #[cfg(test)]
    pub fn set_demo_mouse(&self, mouse: Box<dyn Mouse>) {
        self.send(Cmd::SetDemoMouse(mouse));
    }

    pub fn set_settings(
        &self,
        auto_guard: Option<bool>,
        close_to_tray: Option<bool>,
        start_with_windows: Option<bool>,
    ) {
        let mut changed = false;
        if let Some(ag) = auto_guard {
            self.shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .store
                .auto_guard_enabled = ag;
            self.log(if ag {
                "Guardião ativado."
            } else {
                "Guardião desativado."
            });
            changed = true;
        }
        if let Some(ct) = close_to_tray {
            self.shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .store
                .close_to_tray = ct;
            changed = true;
        }
        if let Some(sw) = start_with_windows {
            Self::set_start_with_windows(sw);
            changed = true;
        }
        if changed {
            self.save_store();
            self.notify_change();
        }
    }

    pub fn export_profile(&self, id: String) {
        let profile = {
            let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.store
                .profiles
                .iter()
                .find(|p| p.id == id)
                .cloned()
                .unwrap_or_else(|| g.store.active().clone())
        };
        let on_toast = Arc::clone(&self.on_toast);
        let shared = Arc::clone(&self.shared);
        let on_change = Arc::clone(&self.on_change);
        std::thread::spawn(move || {
            let suggested = format!("{}.json", safe_filename(&profile.name));
            let Some(path) = save_file_dialog(&suggested) else {
                return;
            };
            let result = serde_json::to_string_pretty(&profile)
                .map_err(|e| e.to_string())
                .and_then(|json| fs::write(&path, json).map_err(|e| e.to_string()));
            match result {
                Ok(()) => {
                    let msg = format!("Perfil \"{}\" exportado.", profile.name);
                    push_log(&shared, &msg);
                    if let Some(cb) = on_toast.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                        cb("ok", msg);
                    }
                    if let Some(cb) = on_change.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                        cb();
                    }
                }
                Err(err) => {
                    if let Some(cb) = on_toast.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                        cb("error", format!("Não foi possível salvar o arquivo: {err}"));
                    }
                }
            }
        });
    }

    pub fn get_start_with_windows() -> bool {
        let subkey = wide_null(RUN_KEY_PATH);
        let val_name = wide_null(RUN_VALUE_NAME);
        unsafe {
            let mut hkey: HKEY = ptr::null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey)
                != ERROR_SUCCESS
            {
                return false;
            }
            let exists = RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            ) == ERROR_SUCCESS;
            RegCloseKey(hkey);
            exists
        }
    }

    pub fn set_start_with_windows(enable: bool) {
        let subkey = wide_null(RUN_KEY_PATH);
        let val_name = wide_null(RUN_VALUE_NAME);
        unsafe {
            let mut hkey: HKEY = ptr::null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey)
                != ERROR_SUCCESS
            {
                return;
            }
            if enable {
                if let Ok(exe) = std::env::current_exe() {
                    let cmd = format!("\"{}\" --minimized", exe.display());
                    let data = wide_null(&cmd);
                    RegSetValueExW(
                        hkey,
                        val_name.as_ptr(),
                        0,
                        REG_SZ,
                        data.as_ptr() as *const u8,
                        (data.len() * 2) as u32,
                    );
                }
            } else {
                RegDeleteValueW(hkey, val_name.as_ptr());
            }
            RegCloseKey(hkey);
        }
    }
}

struct WorkerCtx {
    store_path: PathBuf,
    shared: Arc<Mutex<SharedState>>,
    running: Arc<AtomicBool>,
    on_change: Arc<Mutex<Option<ChangeCallback>>>,
    on_toast: Arc<Mutex<Option<ToastCallback>>>,
}

impl WorkerCtx {
    fn log(&self, msg: impl AsRef<str>) {
        push_log(&self.shared, msg.as_ref());
    }

    fn save_store(&self) {
        save_store_to_disk(&self.store_path, &self.shared);
    }

    fn notify(&self) {
        if let Some(cb) = self
            .on_change
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            cb();
        }
    }

    fn toast(&self, kind: &'static str, text: impl Into<String>) {
        if let Some(cb) = self
            .on_toast
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            cb(kind, text.into());
        }
    }

    fn run(self, rx: Receiver<Cmd>) {
        self.log("Motor HID iniciado (família AJAZZ AJ179 / AJ179 V2).");
        let mut mouse: Option<Box<dyn Mouse>> = None;
        let mut demo_mode = false;
        let mut last_scan = Instant::now() - SCAN_INTERVAL;
        let mut last_presence = Instant::now();

        while self.running.load(Ordering::SeqCst) {
            let wait = if mouse.is_some() {
                Duration::ZERO
            } else {
                Duration::from_millis(120)
            };

            let first = match rx.recv_timeout(wait) {
                Ok(cmd) => Some(cmd),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };

            if let Some(cmd) = first {
                if !self.process_with_coalesce(cmd, &rx, &mut mouse, &mut demo_mode) {
                    break;
                }
                last_presence = Instant::now();
            }

            if !self.running.load(Ordering::SeqCst) {
                break;
            }

            if mouse.is_none() && !demo_mode {
                if last_scan.elapsed() >= SCAN_INTERVAL {
                    last_scan = Instant::now();
                    if let Some(opened) = win32_hid::find_and_open_mouse() {
                        let m = opened.mouse;
                        self.on_connected(
                            m.as_ref(),
                            opened.connection_mode,
                            opened.connection_label,
                            false,
                        );
                        mouse = Some(m);
                        if let Some(m) = mouse.as_mut() {
                            self.after_connect(m.as_mut());
                        }
                        last_presence = Instant::now();
                    }
                }
                continue;
            }

            if let Some(m) = mouse.as_mut() {
                match m.poll(POLL_WAIT) {
                    Ok(Some(notice)) => self.handle_notice(m.as_mut(), notice),
                    Ok(None) => {}
                    Err(Error::Gone(code)) => {
                        self.log(format!("Mouse desconectado (erro {code})."));
                        mouse = None;
                        self.on_disconnected();
                        continue;
                    }
                    Err(_) => {}
                }

                if last_presence.elapsed() >= PRESENCE_INTERVAL {
                    last_presence = Instant::now();
                    match m.presence() {
                        Ok(p) => self.handle_presence(m.as_mut(), p),
                        Err(Error::Gone(code)) => {
                            self.log(format!("Mouse desconectado (erro {code})."));
                            mouse = None;
                            self.on_disconnected();
                        }
                        Err(_) => {
                            if !demo_mode {
                                let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                                if g.status.mouse_online {
                                    g.status.mouse_online = false;
                                    g.status.synced = false;
                                    g.status.sync_message = "Sem resposta do mouse".into();
                                    drop(g);
                                    self.log("Sem resposta do mouse.");
                                    self.notify();
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn process_with_coalesce(
        &self,
        first: Cmd,
        rx: &Receiver<Cmd>,
        mouse: &mut Option<Box<dyn Mouse>>,
        demo_mode: &mut bool,
    ) -> bool {
        let mut queue = vec![first];
        while let Ok(next) = rx.try_recv() {
            queue.push(next);
        }
        // Coalesce consecutive ApplyProfile commands so rapid slider drags only write the final value.
        let mut collapsed: Vec<Cmd> = Vec::with_capacity(queue.len());
        for cmd in queue {
            if let (Some(Cmd::ApplyProfile(_)), Cmd::ApplyProfile(_)) = (collapsed.last(), &cmd) {
                collapsed.pop();
            }
            collapsed.push(cmd);
        }
        for cmd in collapsed {
            if !self.handle_cmd(cmd, mouse, demo_mode) {
                return false;
            }
        }
        true
    }

    fn handle_cmd(
        &self,
        cmd: Cmd,
        mouse: &mut Option<Box<dyn Mouse>>,
        demo_mode: &mut bool,
    ) -> bool {
        match cmd {
            Cmd::Stop => return false,
            Cmd::SetDemo(enabled) => {
                if enabled {
                    let sim = Sim::default();
                    self.start_demo(sim, mouse, demo_mode);
                } else {
                    *demo_mode = false;
                    *mouse = None;
                    self.log("Modo demonstração encerrado.");
                    self.on_disconnected();
                }
            }
            #[cfg(test)]
            Cmd::SetDemoSim(sim) => {
                self.start_demo(sim, mouse, demo_mode);
            }
            #[cfg(test)]
            Cmd::SetDemoMouse(m) => {
                self.start_demo_mouse(m, mouse, demo_mode);
            }
            Cmd::ApplyProfile(mut profile) => {
                let caps = self.caps();
                profile.sanitize(&caps);
                if let Some(problem) = profile.problem(&caps) {
                    self.log(&problem);
                    self.toast("error", problem);
                    self.notify();
                    return true;
                }
                {
                    let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(slot) = g.store.profiles.iter_mut().find(|p| p.id == profile.id) {
                        *slot = profile.clone();
                    } else {
                        if g.store.profiles.len() >= MAX_PROFILES {
                            drop(g);
                            self.toast("error", "Limite de perfis atingido.");
                            return true;
                        }
                        g.store.profiles.push(profile.clone());
                    }
                    g.store.active_profile_id = profile.id.clone();
                }
                self.save_store();
                if let Some(m) = mouse.as_mut() {
                    self.write_profile(m.as_mut(), &profile);
                } else {
                    let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    g.status.synced = false;
                    g.status.sync_message = "Salvo localmente (aguardando o mouse)".into();
                    drop(g);
                    self.notify();
                }
            }
            Cmd::SwitchProfile(id) => {
                let target = {
                    let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    let found = g.store.profiles.iter().find(|p| p.id == id).cloned();
                    if let Some(ref p) = found {
                        g.store.active_profile_id = p.id.clone();
                    }
                    found
                };
                let Some(target) = target else {
                    return true;
                };
                self.save_store();
                self.log(format!("Perfil ativo: \"{}\".", target.name));
                if let Some(m) = mouse.as_mut() {
                    self.write_profile(m.as_mut(), &target);
                } else {
                    self.notify();
                }
            }
            Cmd::CreateProfile(name) => {
                let caps = self.caps();
                let mut copy = {
                    let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    if g.store.profiles.len() >= MAX_PROFILES {
                        drop(g);
                        self.toast("error", "Limite de perfis atingido.");
                        return true;
                    }
                    g.store.active().clone()
                };
                copy.id = generate_profile_id(&self.shared);
                copy.name = clean_name(&name, "Novo perfil");
                copy.sanitize(&caps);
                {
                    let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    g.store.profiles.push(copy.clone());
                    g.store.active_profile_id = copy.id.clone();
                }
                self.save_store();
                self.log(format!("Perfil \"{}\" criado.", copy.name));
                if let Some(m) = mouse.as_mut() {
                    self.write_profile(m.as_mut(), &copy);
                } else {
                    self.notify();
                }
            }
            Cmd::RenameProfile(id, name) => {
                let clean = clean_name(&name, "Perfil");
                let changed = {
                    let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(p) = g.store.profile_mut(&id) {
                        p.name = clean.clone();
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    self.save_store();
                    self.log(format!("Perfil renomeado para \"{clean}\"."));
                    self.notify();
                }
            }
            Cmd::DeleteProfile(id) => {
                let active = {
                    let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    if g.store.profiles.len() <= 1 {
                        return true;
                    }
                    g.store.profiles.retain(|p| p.id != id);
                    g.store.repair();
                    g.store.active().clone()
                };
                self.save_store();
                self.log(format!("Perfil removido. Ativo: \"{}\".", active.name));
                if let Some(m) = mouse.as_mut() {
                    self.write_profile(m.as_mut(), &active);
                } else {
                    self.notify();
                }
            }
            Cmd::ImportProfile(json) => {
                if json.len() > MAX_IMPORT_BYTES {
                    self.toast("error", "Arquivo grande demais para ser um perfil.");
                    return true;
                }
                let mut profile: Profile = match serde_json::from_str(&json) {
                    Ok(p) => p,
                    Err(_) => {
                        self.toast("error", "Esse arquivo não é um perfil válido.");
                        return true;
                    }
                };
                let caps = self.caps();
                profile.sanitize(&caps);
                {
                    let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    if g.store.profiles.len() >= MAX_PROFILES {
                        drop(g);
                        self.toast("error", "Limite de perfis atingido.");
                        return true;
                    }
                    if !is_safe_id(&profile.id)
                        || g.store.profiles.iter().any(|p| p.id == profile.id)
                    {
                        drop(g);
                        profile.id = generate_profile_id(&self.shared);
                        g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    }
                    g.store.profiles.push(profile.clone());
                    g.store.active_profile_id = profile.id.clone();
                }
                self.save_store();
                let msg = format!("Perfil \"{}\" importado.", profile.name);
                self.log(&msg);
                self.toast("ok", msg);
                if let Some(m) = mouse.as_mut() {
                    self.write_profile(m.as_mut(), &profile);
                } else {
                    self.notify();
                }
            }
            Cmd::ForceSync => {
                let Some(m) = mouse.as_mut() else {
                    self.toast("error", "Nenhum mouse conectado.");
                    return true;
                };
                let active = self.active_profile();
                self.write_profile(m.as_mut(), &active);
            }
            Cmd::ReadFromMouse => {
                let Some(m) = mouse.as_mut() else {
                    self.toast("error", "Nenhum mouse conectado.");
                    return true;
                };
                self.read_into_active(m.as_mut(), true);
            }
            Cmd::FactoryReset => {
                let Some(m) = mouse.as_mut() else {
                    self.toast("error", "Nenhum mouse conectado.");
                    return true;
                };
                if let Some(reason) = m.write_lock() {
                    self.toast("error", reason);
                    return true;
                }
                if !self.is_online() {
                    self.toast("error", "O mouse está em repouso. Mexa o mouse antes.");
                    return true;
                }
                match m.factory_reset() {
                    Ok(()) => {
                        {
                            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                            g.store.buttons_written = false;
                            g.status.buttons_known = g.status.demo;
                        }
                        self.log("Mouse restaurado para o padrão de fábrica.");
                        let read_any = self.read_into_active(m.as_mut(), false);
                        if !read_any {
                            let caps = m.caps();
                            let mut def = Profile::default();
                            {
                                let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                                let active = g.store.active();
                                def.id = active.id.clone();
                                def.name = active.name.clone();
                                def.sanitize(&caps);
                                if let Some(slot) = g.store.profile_mut(&def.id) {
                                    *slot = def;
                                }
                                g.status.synced = true;
                                g.status.sync_message = "Restaurado de fábrica".into();
                            }
                            self.save_store();
                            self.notify();
                        }
                        self.toast("ok", "Mouse restaurado para o padrão de fábrica.");
                    }
                    Err(err) => {
                        let msg = format!("Falha ao restaurar de fábrica: {err}");
                        self.log(&msg);
                        self.toast("error", msg);
                        self.notify();
                    }
                }
            }
        }
        true
    }

    fn start_demo(&self, sim: Sim, mouse: &mut Option<Box<dyn Mouse>>, demo_mode: &mut bool) {
        match Novo::connect(Box::new(sim)) {
            Ok(m) => self.start_demo_mouse(Box::new(m), mouse, demo_mode),
            Err(err) => {
                self.toast("error", format!("Não foi possível iniciar a demonstração: {err}"));
            }
        }
    }

    fn start_demo_mouse(
        &self,
        m: Box<dyn Mouse>,
        mouse: &mut Option<Box<dyn Mouse>>,
        demo_mode: &mut bool,
    ) {
        *demo_mode = true;
        self.on_connected(m.as_ref(), "wireless", "Mouse simulado", true);
        if m.write_lock().is_none() {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.status.buttons_known = true;
            g.status.synced = true;
            g.status.sync_message = "Mouse simulado ativo".into();
        }
        self.log("Modo demonstração iniciado com mouse simulado.");
        *mouse = Some(m);
        self.notify();
    }

    fn on_connected(&self, mouse: &dyn Mouse, mode: &'static str, label: &'static str, demo: bool) {
        let caps = mouse.caps();
        let lock = mouse.write_lock();
        let raw_id = mouse.raw_identity();
        let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        g.caps = caps.clone();
        g.raw_identity = raw_id.clone();
        g.status = Status {
            connected: true,
            mouse_online: true,
            connection_mode: mode,
            connection_label: label,
            device_name: mouse.model(),
            protocol: mouse.protocol(),
            battery_percent: None,
            is_charging: false,
            firmware_version: mouse.firmware(),
            synced: false,
            sync_message: if lock.is_some() {
                "Somente leitura".into()
            } else {
                "Conectado".into()
            },
            buttons_known: demo || g.store.buttons_written,
            write_lock: lock,
            demo,
        };
        for p in &mut g.store.profiles {
            p.sanitize(&caps);
        }
        drop(g);
        self.log(format!(
            "Conectado: {} ({}, protocolo {}, FW {}).",
            mouse.model(),
            label,
            mouse.protocol(),
            mouse.firmware()
        ));
        if !raw_id.is_empty() {
            let hex = raw_id
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ");
            self.log(format!("Identidade bruta (ReadInfo): {hex}"));
        }
        self.notify();
    }

    fn after_connect(&self, mouse: &mut dyn Mouse) {
        if let Ok(p) = mouse.presence() {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.status.mouse_online = p.online;
            g.status.battery_percent = p.battery;
            g.status.is_charging = p.charging;
            drop(g);
            if !p.online {
                self.shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .status
                    .sync_message = "Mouse em repouso".into();
                self.notify();
                return;
            }
        }

        let first_run = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .first_run_import_pending;
        if first_run {
            let imported = self.read_into_active(mouse, false);
            if imported {
                self.shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .first_run_import_pending = false;
                return;
            }
        }

        let auto_guard = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .store
            .auto_guard_enabled;
        if mouse.write_lock().is_none() && auto_guard {
            self.check_or_sync(mouse, false);
        } else {
            self.notify();
        }
    }

    fn on_disconnected(&self) {
        let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        let buttons_known = g.store.buttons_written;
        g.raw_identity.clear();
        g.status = Status {
            buttons_known,
            ..Status::default()
        };
        drop(g);
        self.notify();
    }

    fn handle_notice(&self, mouse: &mut dyn Mouse, notice: Notice) {
        match notice {
            Notice::Presence(p) => self.handle_presence(mouse, p),
            Notice::Stage { index, count } => {
                let changed = {
                    let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                    let active_id = g.store.active_profile_id.clone();
                    if let Some(p) = g.store.profile_mut(&active_id) {
                        if let Some(c) = count.filter(|c| (1..=STAGE_COUNT).contains(c)) {
                            p.dpi_stage_count = c;
                        }
                        let next = index.min(p.dpi_stage_count.saturating_sub(1));
                        if p.active_dpi_index != next {
                            p.active_dpi_index = next;
                            Some(next)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some(idx) = changed {
                    self.save_store();
                    self.log(format!("DPI alterado no botão físico (Estágio {}).", idx + 1));
                    self.notify();
                }
            }
        }
    }

    fn handle_presence(&self, mouse: &mut dyn Mouse, p: Presence) {
        let (was_online, auto_guard, lock_changed) = {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            let was = g.status.mouse_online;
            let new_lock = mouse.write_lock();
            let lock_diff = g.status.write_lock != new_lock;
            g.status.mouse_online = p.online;
            if p.battery.is_some() {
                g.status.battery_percent = p.battery;
            }
            g.status.is_charging = p.charging;
            g.status.firmware_version = mouse.firmware();
            g.status.write_lock = new_lock;
            if !p.online && was {
                g.status.synced = false;
                g.status.sync_message = "Mouse em repouso".into();
            }
            (was, g.store.auto_guard_enabled, lock_diff)
        };

        if p.online && !was_online {
            self.log("Mouse online novamente.");
            if mouse.write_lock().is_none() && auto_guard {
                self.check_or_sync(mouse, false);
            }
        } else if !p.online && was_online {
            self.log("Mouse entrou em repouso.");
        } else if p.online && auto_guard && mouse.write_lock().is_none() {
            self.check_or_sync(mouse, true);
        }

        if was_online != p.online || lock_changed || p.online {
            self.notify();
        }
    }

    fn check_or_sync(&self, mouse: &mut dyn Mouse, quiet_when_ok: bool) {
        let active = self.active_profile();
        let mut mismatch = false;
        for &group in mouse.groups() {
            let Ok(Some(live)) = mouse.read(group) else {
                continue;
            };
            if !mouse.same(group, &active, &live) {
                if group == Group::Dpi {
                    let mut temp = active.clone();
                    mouse.decode(Group::Dpi, &live, &mut temp);
                    let mut only_stage = active.clone();
                    only_stage.active_dpi_index = temp.active_dpi_index;
                    if mouse.same(Group::Dpi, &only_stage, &live) {
                        {
                            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                            let id = g.store.active_profile_id.clone();
                            if let Some(p) = g.store.profile_mut(&id) {
                                p.active_dpi_index = temp.active_dpi_index;
                            }
                            g.status.synced = true;
                            g.status.sync_message = format!(
                                "DPI alterado no mouse (Estágio {})",
                                temp.active_dpi_index + 1
                            );
                        }
                        self.save_store();
                        self.log(format!(
                            "DPI alterado no botão físico (Estágio {}).",
                            temp.active_dpi_index + 1
                        ));
                        self.notify();
                        continue;
                    }
                }
                mismatch = true;
                break;
            }
        }

        if mismatch {
            self.log("Desvio detectado na memória do mouse. Restaurando perfil ativo...");
            self.write_profile(mouse, &active);
        } else if !quiet_when_ok {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.status.synced = true;
            g.status.sync_message = "Mouse igual ao perfil".into();
            drop(g);
            self.notify();
        }
    }

    fn write_profile(&self, mouse: &mut dyn Mouse, profile: &Profile) {
        if let Some(reason) = mouse.write_lock() {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.status.synced = false;
            g.status.sync_message = "Somente leitura".into();
            g.status.write_lock = Some(reason.clone());
            drop(g);
            self.toast("error", reason);
            self.notify();
            return;
        }
        if !self.is_online() {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.status.synced = false;
            g.status.sync_message = "Salvo localmente (mouse em repouso)".into();
            drop(g);
            self.notify();
            return;
        }

        let mut wrote_buttons = false;
        let mut all_ok = true;
        for &group in mouse.groups() {
            let payloads = mouse.encode(group, profile);
            if payloads.is_empty() {
                continue;
            }
            if let Err(err) = mouse.write(group, &payloads) {
                let msg = format!("Erro ao gravar {}: {err}", group.label());
                self.log(&msg);
                self.toast("error", msg);
                all_ok = false;
                break;
            }
            if group == Group::Buttons {
                wrote_buttons = true;
            }
        }

        if all_ok {
            let mut verify_ok = true;
            for &group in mouse.groups() {
                if let Ok(Some(live)) = mouse.read(group) {
                    if !mouse.same(group, profile, &live) {
                        verify_ok = false;
                    }
                }
            }
            {
                let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                if wrote_buttons {
                    g.store.buttons_written = true;
                    g.status.buttons_known = true;
                }
                g.status.synced = verify_ok;
                g.status.sync_message = if g.status.demo {
                    "Mouse simulado atualizado".into()
                } else if verify_ok {
                    "Mouse igual ao perfil".into()
                } else {
                    "Gravado (alguns ajustes diferiram na leitura)".into()
                };
            }
            if wrote_buttons {
                self.save_store();
            }
            self.log(format!("Perfil \"{}\" gravado.", profile.name));
        } else {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.status.synced = false;
            g.status.sync_message = "Falha ao gravar no mouse".into();
        }
        self.notify();
    }

    fn read_into_active(&self, mouse: &mut dyn Mouse, user_requested: bool) -> bool {
        let caps = mouse.caps();
        let mut updated = self.active_profile();
        let mut read_any = false;
        for &group in mouse.groups() {
            match mouse.read(group) {
                Ok(Some(live)) => {
                    mouse.decode(group, &live, &mut updated);
                    read_any = true;
                }
                Ok(None) => {}
                Err(err) => {
                    if user_requested {
                        let msg = format!("Erro ao ler {}: {err}", group.label());
                        self.log(&msg);
                        self.toast("error", msg);
                        return false;
                    }
                }
            }
        }

        if !read_any {
            if user_requested {
                self.toast("info", "Este firmware não permite ler a configuração de volta.");
            }
            return false;
        }

        updated.sanitize(&caps);
        {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            let id = g.store.active_profile_id.clone();
            if let Some(slot) = g.store.profile_mut(&id) {
                *slot = updated;
            }
            g.status.synced = true;
            g.status.sync_message = "Configuração lida do mouse".into();
        }
        self.save_store();
        self.log("Configuração carregada da memória do mouse.");
        if user_requested {
            self.toast("ok", "Configuração lida do mouse.");
        }
        self.notify();
        true
    }

    fn caps(&self) -> Caps {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .caps
            .clone()
    }

    fn active_profile(&self) -> Profile {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .store
            .active()
            .clone()
    }

    fn is_online(&self) -> bool {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status
            .mouse_online
    }
}

fn generate_profile_id(shared: &Arc<Mutex<SharedState>>) -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let base = format!("p{:08x}", (ts & 0xFFFF_FFFF) as u32);
    let g = shared.lock().unwrap_or_else(|e| e.into_inner());
    if !g.store.profiles.iter().any(|p| p.id == base) {
        return base;
    }
    for n in 1..1000u32 {
        let candidate = format!("{base}-{n}");
        if !g.store.profiles.iter().any(|p| p.id == candidate) {
            return candidate;
        }
    }
    format!("{base}-x")
}

fn save_store_to_disk(path: &PathBuf, shared: &Arc<Mutex<SharedState>>) {
    let json = {
        let g = shared.lock().unwrap_or_else(|e| e.into_inner());
        serde_json::to_string_pretty(&g.store).ok()
    };
    if let Some(content) = json {
        let _ = fs::write(path, content);
    }
}

fn push_log(shared: &Arc<Mutex<SharedState>>, msg: &str) {
    let line = format!("[{}] {}", local_time_hms(), msg);
    let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
    g.logs.push(line);
    if g.logs.len() > MAX_LOGS {
        let overflow = g.logs.len() - MAX_LOGS;
        g.logs.drain(0..overflow);
    }
}

fn local_time_hms() -> String {
    unsafe {
        let mut st: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut st);
        format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond)
    }
}

fn wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn safe_filename(name: &str) -> String {
    let out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "perfil-aj179".into()
    } else {
        trimmed.into()
    }
}

fn save_file_dialog(suggested_name: &str) -> Option<PathBuf> {
    let filter: Vec<u16> = "Perfil JSON\0*.json\0Todos os arquivos\0*.*\0\0"
        .encode_utf16()
        .collect();
    let def_ext = wide_null("json");
    let mut file_buf = vec![0u16; 520];
    let init: Vec<u16> = OsStr::new(suggested_name).encode_wide().collect();
    let copy_len = init.len().min(file_buf.len() - 1);
    file_buf[..copy_len].copy_from_slice(&init[..copy_len]);

    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrDefExt = def_ext.as_ptr();
        ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if GetSaveFileNameW(&mut ofn) == 0 {
            return None;
        }
    }

    let nul = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
    let path = String::from_utf16_lossy(&file_buf[..nul]);
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store_path(name: &str) -> PathBuf {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("aj179-test-{name}-{ts}.json"))
    }

    fn wait_until(cond: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if cond() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for manager state");
    }

    #[test]
    fn demo_profile_crud_and_writes_work_end_to_end() {
        let path = temp_store_path("crud");
        let mgr = MouseManager::with_path(path.clone());
        let sim = Sim::default();
        mgr.start();
        mgr.set_demo_sim(sim.clone());
        wait_until(|| mgr.snapshot().status.demo);

        let mut p = mgr.snapshot().active_profile;
        p.polling_rate_hz = 500;
        p.dpi_stages[1].x = 1600;
        p.dpi_stages[1].y = 1600;
        mgr.apply_profile(p);
        wait_until(|| sim.state().regs.rate == 0x02);
        assert!(sim.state().rejected.is_empty());

        mgr.create_profile("FPS".into());
        wait_until(|| mgr.snapshot().store.profiles.len() == 2);
        let fps_id = mgr.snapshot().store.active_profile_id;
        mgr.rename_profile(fps_id.clone(), "FPS Pro".into());
        wait_until(|| mgr.snapshot().active_profile.name == "FPS Pro");

        let json = serde_json::to_string(&mgr.snapshot().active_profile).unwrap();
        mgr.import_profile(json);
        wait_until(|| mgr.snapshot().store.profiles.len() == 3);
        mgr.import_profile("{bad".into());

        mgr.delete_profile(fps_id);
        wait_until(|| mgr.snapshot().store.profiles.len() == 2);

        mgr.factory_reset();
        wait_until(|| sim.state().regs.rate == 0x01);

        mgr.set_demo(false);
        wait_until(|| !mgr.snapshot().status.demo && !mgr.snapshot().status.connected);

        mgr.stop();
        let _ = fs::remove_file(path);
    }

    #[test]
    fn write_lock_blocks_writes_and_factory_reset() {
        let path = temp_store_path("lock");
        let mgr = MouseManager::with_path(path.clone());
        let sim = Sim::default();
        sim.state().regs.dev_id = *b"M620"; // AJ159, not AJ179
        mgr.start();
        mgr.set_demo_sim(sim.clone());
        wait_until(|| mgr.snapshot().status.write_lock.is_some());

        let mut p = mgr.snapshot().active_profile;
        p.polling_rate_hz = 250;
        mgr.apply_profile(p);
        mgr.factory_reset();
        std::thread::sleep(Duration::from_millis(120));

        assert_eq!(sim.state().regs.rate, 0x01);
        mgr.stop();
        let _ = fs::remove_file(path);
    }

    #[derive(Clone)]
    struct SimAntigoLink(Arc<Mutex<SimAntigoState>>);

    struct SimAntigoState {
        dev_id: [u8; 4],
        sensor: u8,
        sent: Vec<Vec<u8>>,
    }

    impl SimAntigoLink {
        fn new(dev_id: [u8; 4], sensor: u8) -> Self {
            Self(Arc::new(Mutex::new(SimAntigoState {
                dev_id,
                sensor,
                sent: Vec::new(),
            })))
        }
    }

    impl crate::hardware::link::Link for SimAntigoLink {
        fn write(&mut self, _: &[u8]) -> Result<(), crate::hardware::link::LinkError> {
            Err(crate::hardware::link::LinkError(1))
        }

        fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>, crate::hardware::link::LinkError> {
            Ok(None)
        }

        fn set_feature(&mut self, report: &[u8]) -> Result<(), crate::hardware::link::LinkError> {
            self.0.lock().unwrap().sent.push(report.to_vec());
            Ok(())
        }

        fn get_feature(
            &mut self,
            report_id: u8,
            len: usize,
        ) -> Result<Vec<u8>, crate::hardware::link::LinkError> {
            let s = self.0.lock().unwrap();
            let mut resp = vec![0u8; len];
            resp[0] = report_id;
            resp[1] = 0x01;
            resp[2] = crate::hardware::antigo::Command::ReadStatus as u8;
            resp[6] = 0x10;
            resp[8..12].copy_from_slice(&s.dev_id);
            resp[15] = s.sensor;
            resp[18] = 80;
            resp[19] = 0;
            resp[21] = 1;
            Ok(resp)
        }
    }

    #[test]
    fn legacy_firmware_simulated_env_end_to_end() {
        use crate::hardware::antigo::{Antigo, Command};
        use crate::hardware::models::{Action, ActionKind, Loop, LoopMode, Macro, Step};

        // 1. Valid AJ179 legacy firmware (M184 + PAW3395 0x95)
        let path = temp_store_path("antigo-ok");
        let mgr = MouseManager::with_path(path.clone());
        let toasts: Arc<Mutex<Vec<(&'static str, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let toasts_cb = Arc::clone(&toasts);
        mgr.set_on_toast(move |kind, text| {
            toasts_cb.lock().unwrap().push((kind, text));
        });

        let link = SimAntigoLink::new(*b"M184", 0x95);
        let antigo = Antigo::connect(Box::new(link.clone()), None).unwrap();
        mgr.start();
        mgr.set_demo_mouse(Box::new(antigo));
        wait_until(|| {
            let s = mgr.snapshot().status;
            s.demo && s.protocol == "antigo"
        });
        let snap = mgr.snapshot();
        assert_eq!(snap.status.device_name, "AJ179");
        assert!(snap.status.write_lock.is_none());

        let mut p = snap.active_profile;
        p.polling_rate_hz = 500;
        p.dpi_stages[0].x = 1200;
        p.dpi_stages[0].y = 1200;
        p.light.brightness = 50;
        p.macros.push(Macro {
            id: "m1".into(),
            name: "Teste".into(),
            repeat: Loop {
                mode: LoopMode::Count,
                count: 1,
            },
            steps: vec![
                Step::Key {
                    down: true,
                    key: 0x04,
                },
                Step::Delay { ms: 10 },
                Step::Key {
                    down: false,
                    key: 0x04,
                },
            ],
        });
        if let Some(btn) = p.buttons.iter_mut().find(|b| b.index == 4) {
            btn.action = Action {
                kind: ActionKind::Macro,
                macro_id: Some("m1".into()),
                ..Action::default()
            };
        }
        mgr.apply_profile(p);
        wait_until(|| {
            link.0
                .lock()
                .unwrap()
                .sent
                .iter()
                .any(|f| f.len() == 33 && f[0] == 0x0C && f[2] == Command::WriteRate as u8)
        });

        {
            let sent = &link.0.lock().unwrap().sent;
            assert!(sent.iter().all(|f| f.len() == 33 && f[0] == 0x0C));
            assert!(sent.iter().any(|f| f[2] == Command::WriteDpi as u8));
            assert!(sent.iter().any(|f| f[2] == Command::WriteLight as u8));
            assert!(sent.iter().any(|f| f[2] == Command::WriteMacro as u8));
        }

        mgr.read_from_mouse();
        wait_until(|| {
            toasts.lock().unwrap().iter().any(|(k, t)| {
                *k == "info" && t == "Este firmware não permite ler a configuração de volta."
            })
        });

        mgr.factory_reset();
        wait_until(|| {
            link.0
                .lock()
                .unwrap()
                .sent
                .iter()
                .any(|f| f[2] == Command::FactoryReset as u8)
        });

        mgr.stop();
        let _ = fs::remove_file(path);

        // 2. Mismatched device ID must stay read-only and block writes/reset
        let path_lock = temp_store_path("antigo-lock");
        let mgr_lock = MouseManager::with_path(path_lock.clone());
        let link_lock = SimAntigoLink::new(*b"M999", 0x95);
        let antigo_lock = Antigo::connect(Box::new(link_lock.clone()), None).unwrap();
        mgr_lock.start();
        mgr_lock.set_demo_mouse(Box::new(antigo_lock));
        wait_until(|| mgr_lock.snapshot().status.write_lock.is_some());

        link_lock.0.lock().unwrap().sent.clear();
        let mut p_lock = mgr_lock.snapshot().active_profile;
        p_lock.polling_rate_hz = 250;
        mgr_lock.apply_profile(p_lock);
        mgr_lock.factory_reset();
        std::thread::sleep(Duration::from_millis(120));

        assert!(link_lock.0.lock().unwrap().sent.is_empty());
        mgr_lock.stop();
        let _ = fs::remove_file(path_lock);
    }
}
