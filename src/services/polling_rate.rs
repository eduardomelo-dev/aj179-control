use std::collections::VecDeque;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RID_HEADER, RIM_TYPEMOUSE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, PostMessageW,
    RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WM_INPUT, WM_QUIT, WNDCLASSW,
};

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HzStats {
    pub active: bool,
    pub current_hz: i32,
    pub peak_hz: i32,
    pub avg_hz: i32,
    pub avg_interval_ms: f64,
    pub total_packets: i64,
    pub history: Vec<i32>,
}

struct StatsInner {
    window_ticks: VecDeque<i64>,
    history: Vec<i32>,
    last_tick: i64,
    total_packets: i64,
    peak_hz: i32,
    sum_hz_samples: i64,
    hz_sample_count: i32,
}

impl StatsInner {
    fn new() -> Self {
        Self {
            window_ticks: VecDeque::with_capacity(2048),
            history: Vec::with_capacity(80),
            last_tick: 0,
            total_packets: 0,
            peak_hz: 0,
            sum_hz_samples: 0,
            hz_sample_count: 0,
        }
    }

    fn reset(&mut self) {
        self.window_ticks.clear();
        self.history.clear();
        self.last_tick = 0;
        self.total_packets = 0;
        self.peak_hz = 0;
        self.sum_hz_samples = 0;
        self.hz_sample_count = 0;
    }
}

static GLOBAL_TESTER: OnceLock<Arc<PollingRateTester>> = OnceLock::new();

pub struct PollingRateTester {
    freq: i64,
    active: AtomicBool,
    hwnd: AtomicIsize,
    inner: Mutex<StatsInner>,
}

impl PollingRateTester {
    pub fn global() -> Arc<Self> {
        GLOBAL_TESTER
            .get_or_init(|| {
                let mut freq: i64 = 1;
                unsafe {
                    QueryPerformanceFrequency(&mut freq);
                }
                Arc::new(Self {
                    freq: freq.max(1),
                    active: AtomicBool::new(false),
                    hwnd: AtomicIsize::new(0),
                    inner: Mutex::new(StatsInner::new()),
                })
            })
            .clone()
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn reset(&self) {
        self.inner.lock().unwrap().reset();
    }

    pub fn start(self: &Arc<Self>) {
        if self.active.swap(true, Ordering::SeqCst) {
            return;
        }
        self.reset();
        let tester = Arc::clone(self);
        std::thread::Builder::new()
            .name("aj179-raw-input".into())
            .spawn(move || tester.message_loop())
            .ok();
    }

    pub fn stop(&self) {
        if !self.active.swap(false, Ordering::SeqCst) {
            return;
        }
        let raw_hwnd = self.hwnd.swap(0, Ordering::SeqCst);
        if raw_hwnd != 0 {
            unsafe {
                PostMessageW(raw_hwnd as HWND, WM_QUIT, 0, 0);
            }
        }
    }

    fn message_loop(&self) {
        unsafe {
            let class_name: Vec<u16> = OsStr::new("AJ179RawInputSink")
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let h_instance = GetModuleHandleW(ptr::null());

            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(raw_input_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: h_instance,
                hIcon: ptr::null_mut(),
                hCursor: ptr::null_mut(),
                hbrBackground: ptr::null_mut(),
                lpszMenuName: ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                ptr::null_mut(),
                h_instance,
                ptr::null(),
            );
            if hwnd.is_null() {
                self.active.store(false, Ordering::SeqCst);
                return;
            }
            self.hwnd.store(hwnd as isize, Ordering::SeqCst);

            let rid = RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x02,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: hwnd,
            };
            RegisterRawInputDevices(&rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);

            let mut msg: MSG = std::mem::zeroed();
            while self.active.load(Ordering::SeqCst) && GetMessageW(&mut msg, hwnd, 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let remove_rid = RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x02,
                dwFlags: RIDEV_REMOVE,
                hwndTarget: ptr::null_mut(),
            };
            RegisterRawInputDevices(&remove_rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
            DestroyWindow(hwnd);
            self.hwnd.store(0, Ordering::SeqCst);
        }
    }

    fn process_raw_input(&self, lparam: LPARAM) {
        if !self.active.load(Ordering::Relaxed) {
            return;
        }
        unsafe {
            let header_size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
            let mut size = header_size;
            let mut header: RAWINPUTHEADER = std::mem::zeroed();
            let res = GetRawInputData(
                lparam as HRAWINPUT,
                RID_HEADER,
                &mut header as *mut _ as *mut _,
                &mut size,
                header_size,
            );
            if res == u32::MAX || header.dwType != RIM_TYPEMOUSE {
                return;
            }
        }

        let now = qpc_now();
        let cutoff = now - (self.freq / 4);
        let mut g = self.inner.lock().unwrap();
        g.total_packets += 1;
        g.last_tick = now;
        g.window_ticks.push_back(now);
        while let Some(&front) = g.window_ticks.front() {
            if front < cutoff {
                g.window_ticks.pop_front();
            } else {
                break;
            }
        }
    }

    pub fn sample_snapshot(&self) -> HzStats {
        let now = qpc_now();
        let cutoff = now - (self.freq / 4);
        let active = self.active.load(Ordering::SeqCst);

        let mut g = self.inner.lock().unwrap();
        while let Some(&front) = g.window_ticks.front() {
            if front < cutoff {
                g.window_ticks.pop_front();
            } else {
                break;
            }
        }

        let mut current_hz = 0;
        let mut avg_interval_ms = 0.0;

        if g.window_ticks.len() >= 2 {
            let first = *g.window_ticks.front().unwrap();
            let span = g.last_tick - first;
            if span > 0 {
                let seconds = span as f64 / self.freq as f64;
                let intervals = (g.window_ticks.len() - 1) as f64;
                current_hz = ((intervals / seconds).round() as i32).min(10000);
                avg_interval_ms = ((seconds * 1000.0) / intervals * 1000.0).round() / 1000.0;
            }
        }

        if current_hz > g.peak_hz {
            g.peak_hz = current_hz;
        }
        if current_hz >= 50 {
            g.sum_hz_samples += current_hz as i64;
            g.hz_sample_count += 1;
        }

        g.history.push(current_hz);
        if g.history.len() > 80 {
            g.history.remove(0);
        }

        let avg_hz = if g.hz_sample_count > 0 {
            (g.sum_hz_samples as f64 / g.hz_sample_count as f64).round() as i32
        } else {
            0
        };

        HzStats {
            active,
            current_hz,
            peak_hz: g.peak_hz,
            avg_hz,
            avg_interval_ms,
            total_packets: g.total_packets,
            history: g.history.clone(),
        }
    }
}

fn qpc_now() -> i64 {
    let mut t: i64 = 0;
    unsafe {
        QueryPerformanceCounter(&mut t);
    }
    t
}

unsafe extern "system" fn raw_input_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_INPUT {
        if let Some(tester) = GLOBAL_TESTER.get() {
            tester.process_raw_input(lparam);
        }
        return 0;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
