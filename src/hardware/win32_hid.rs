//! Real Windows HID transport using Win32 SetupAPI + HidD + overlapped I/O.
//! Only ever opens AJAZZ AJ179 / AJ179 V2 vendor/product IDs listed in docs/protocolo-novo.md,
//! docs/protocolo-antigo.md and docs/protocolo-sonix.md (never touches other mice such as VID 0x3554).

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr;
use std::time::Duration;

use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetFeature, HidD_GetHidGuid, HidD_GetPreparsedData,
    HidD_GetProductString, HidD_SetFeature, HidP_GetCaps, HIDP_CAPS, HIDP_STATUS_SUCCESS,
    PHIDP_PREPARSED_DATA,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};

use super::antigo::Antigo;
use super::link::{Link, LinkError};
use super::mouse::Mouse;
use super::novo::Novo;
use super::sonix::Sonix;

const IO_WRITE_TIMEOUT_MS: u32 = 1000;

pub struct OpenedMouse {
    pub mouse: Box<dyn Mouse>,
    pub connection_mode: &'static str,
    pub connection_label: &'static str,
}

#[derive(Debug, Clone)]
struct Candidate {
    path: String,
    vid: u16,
    pid: u16,
    usage_page: u16,
    usage: u16,
    input_len: u16,
    output_len: u16,
    feature_len: u16,
    product_name: String,
}

pub struct Win32HidLink {
    handle: HANDLE,
    output_len: usize,
    input_len: usize,
    write_event: HANDLE,
    read_event: HANDLE,
}

// Win32 HANDLEs are safe to move to the single worker thread that owns this link.
unsafe impl Send for Win32HidLink {}

impl Drop for Win32HidLink {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
                CloseHandle(self.handle);
                self.handle = INVALID_HANDLE_VALUE;
            }
            if !self.write_event.is_null() {
                CloseHandle(self.write_event);
            }
            if !self.read_event.is_null() {
                CloseHandle(self.read_event);
            }
        }
    }
}

impl Win32HidLink {
    fn open(path: &str, input_len: usize, output_len: usize) -> Option<Self> {
        let wide = wide_null(path);
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                ptr::null_mut(),
            )
        };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let (write_event, read_event) = unsafe {
            (
                CreateEventW(ptr::null(), 1, 0, ptr::null()),
                CreateEventW(ptr::null(), 1, 0, ptr::null()),
            )
        };
        if write_event.is_null() || read_event.is_null() {
            unsafe {
                if !write_event.is_null() {
                    CloseHandle(write_event);
                }
                if !read_event.is_null() {
                    CloseHandle(read_event);
                }
                CloseHandle(handle);
            }
            return None;
        }
        Some(Self {
            handle,
            output_len,
            input_len,
            write_event,
            read_event,
        })
    }
}

impl Link for Win32HidLink {
    fn write(&mut self, report: &[u8]) -> Result<(), LinkError> {
        let len = self.output_len.max(report.len());
        let mut buf = vec![0u8; len];
        buf[..report.len()].copy_from_slice(report);

        unsafe {
            ResetEvent(self.write_event);
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = self.write_event;
            let mut written: u32 = 0;

            let ok = WriteFile(
                self.handle,
                buf.as_ptr(),
                buf.len() as u32,
                &mut written,
                &mut ov,
            );
            if ok == 0 {
                let err = GetLastError();
                if err != ERROR_IO_PENDING {
                    return Err(LinkError(err));
                }
                if WaitForSingleObject(self.write_event, IO_WRITE_TIMEOUT_MS) != WAIT_OBJECT_0 {
                    CancelIoEx(self.handle, &ov);
                    let mut dummy: u32 = 0;
                    GetOverlappedResult(self.handle, &ov, &mut dummy, 1);
                    return Err(LinkError(1460)); // ERROR_TIMEOUT
                }
                if GetOverlappedResult(self.handle, &ov, &mut written, 0) == 0 {
                    return Err(LinkError(GetLastError()));
                }
            }
            Ok(())
        }
    }

    fn read(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, LinkError> {
        let timeout_ms = if wait.is_zero() {
            1u32
        } else {
            wait.as_millis().clamp(1, u32::MAX as u128) as u32
        };
        let len = self.input_len.max(33);
        let mut buf = vec![0u8; len];

        unsafe {
            ResetEvent(self.read_event);
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = self.read_event;
            let mut read: u32 = 0;

            let ok = ReadFile(
                self.handle,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut read,
                &mut ov,
            );
            if ok == 0 {
                let err = GetLastError();
                if err != ERROR_IO_PENDING {
                    return Err(LinkError(err));
                }
                if WaitForSingleObject(self.read_event, timeout_ms) != WAIT_OBJECT_0 {
                    CancelIoEx(self.handle, &ov);
                    let mut dummy: u32 = 0;
                    GetOverlappedResult(self.handle, &ov, &mut dummy, 1);
                    return Ok(None);
                }
                if GetOverlappedResult(self.handle, &ov, &mut read, 0) == 0 {
                    return Err(LinkError(GetLastError()));
                }
            }
            if read == 0 {
                Ok(None)
            } else {
                buf.truncate(read as usize);
                Ok(Some(buf))
            }
        }
    }

    fn set_feature(&mut self, report: &[u8]) -> Result<(), LinkError> {
        let ok = unsafe {
            HidD_SetFeature(self.handle, report.as_ptr() as *const _, report.len() as u32)
        };
        if ok == 0 {
            Err(LinkError(unsafe { GetLastError() }))
        } else {
            Ok(())
        }
    }

    fn get_feature(&mut self, report_id: u8, len: usize) -> Result<Vec<u8>, LinkError> {
        let mut buf = vec![0xFFu8; len];
        if !buf.is_empty() {
            buf[0] = report_id;
        }
        let ok = unsafe {
            HidD_GetFeature(self.handle, buf.as_mut_ptr() as *mut _, buf.len() as u32)
        };
        if ok == 0 {
            Err(LinkError(unsafe { GetLastError() }))
        } else {
            Ok(buf)
        }
    }
}

fn wide_null(s: &str) -> Vec<u16> {
    OsString::from(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn parse_vid_pid(path: &str) -> Option<(u16, u16)> {
    let lower = path.to_ascii_lowercase();
    let vid = extract_hex4(&lower, "vid_")?;
    let pid = extract_hex4(&lower, "pid_")?;
    Some((vid, pid))
}

fn extract_hex4(s: &str, prefix: &str) -> Option<u16> {
    let idx = s.find(prefix)?;
    let hex = s.get(idx + prefix.len()..idx + prefix.len() + 4)?;
    u16::from_str_radix(hex, 16).ok()
}

fn is_new_usb(vid: u16, pid: u16) -> bool {
    vid == 0x248A && matches!(pid, 0x5C2E | 0x5D2E | 0x5E2E)
}

fn is_new_wireless(vid: u16, pid: u16) -> bool {
    matches!((vid, pid), (0x248A, 0x5C2F) | (0x249A, 0x5C2F))
}

fn is_old_pid(vid: u16, pid: u16) -> bool {
    vid == 0x248A && matches!(pid, 0x5B2E | 0x5B2F)
}

fn is_sonix_usb(vid: u16, pid: u16) -> bool {
    vid == 0x3151 && pid == 0x5008
}

fn is_sonix_wireless(vid: u16, pid: u16) -> bool {
    vid == 0x3151 && matches!(pid, 0x5007 | 0x4026 | 0x4027)
}

fn query_caps(path: &str) -> Option<(u16, u16, u16, u16, u16, String)> {
    let wide = wide_null(path);
    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        );
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut preparsed: PHIDP_PREPARSED_DATA = 0;
        let ok = HidD_GetPreparsedData(handle, &mut preparsed) != 0;
        let result = if ok && preparsed != 0 {
            let mut caps: HIDP_CAPS = std::mem::zeroed();
            let got = HidP_GetCaps(preparsed, &mut caps) == HIDP_STATUS_SUCCESS;
            HidD_FreePreparsedData(preparsed);
            let mut name_buf = [0u16; 128];
            let product_name = if HidD_GetProductString(
                handle,
                name_buf.as_mut_ptr() as *mut _,
                (name_buf.len() * 2) as u32,
            ) != 0
            {
                let nul = name_buf
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(name_buf.len());
                OsString::from_wide(&name_buf[..nul])
                    .to_string_lossy()
                    .trim()
                    .to_string()
            } else {
                String::new()
            };
            got.then_some((
                caps.UsagePage,
                caps.Usage,
                caps.InputReportByteLength,
                caps.OutputReportByteLength,
                caps.FeatureReportByteLength,
                product_name,
            ))
        } else {
            None
        };
        CloseHandle(handle);
        result
    }
}

fn enumerate_candidates() -> Vec<Candidate> {
    let mut results = Vec::new();
    unsafe {
        let mut hid_guid: GUID = std::mem::zeroed();
        HidD_GetHidGuid(&mut hid_guid);

        let h_dev_info = SetupDiGetClassDevsW(
            &hid_guid,
            ptr::null(),
            ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if h_dev_info == 0 || h_dev_info == -1 {
            return results;
        }

        let mut index: u32 = 0;
        let mut did: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
        did.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;

        while SetupDiEnumDeviceInterfaces(h_dev_info, ptr::null(), &hid_guid, index, &mut did) != 0 {
            index += 1;
            let mut req_size: u32 = 0;
            SetupDiGetDeviceInterfaceDetailW(
                h_dev_info,
                &did,
                ptr::null_mut(),
                0,
                &mut req_size,
                ptr::null_mut(),
            );
            if req_size <= 4 {
                continue;
            }

            let mut buf = vec![0u8; req_size as usize];
            let cb_size: u32 = if std::mem::size_of::<usize>() == 8 { 8 } else { 6 };
            buf[0..4].copy_from_slice(&cb_size.to_ne_bytes());

            if SetupDiGetDeviceInterfaceDetailW(
                h_dev_info,
                &did,
                buf.as_mut_ptr() as *mut _,
                req_size,
                ptr::null_mut(),
                ptr::null_mut(),
            ) == 0
            {
                continue;
            }

            let wide_slice = std::slice::from_raw_parts(
                buf.as_ptr().add(4) as *const u16,
                (req_size as usize - 4) / 2,
            );
            let nul_pos = wide_slice.iter().position(|&c| c == 0).unwrap_or(wide_slice.len());
            let path = OsString::from_wide(&wide_slice[..nul_pos])
                .to_string_lossy()
                .into_owned();

            let Some((vid, pid)) = parse_vid_pid(&path) else {
                continue;
            };
            if !is_new_usb(vid, pid)
                && !is_new_wireless(vid, pid)
                && !is_old_pid(vid, pid)
                && !is_sonix_usb(vid, pid)
                && !is_sonix_wireless(vid, pid)
            {
                continue;
            }
            let Some((usage_page, usage, input_len, output_len, feature_len, product_name)) =
                query_caps(&path)
            else {
                continue;
            };
            results.push(Candidate {
                path,
                vid,
                pid,
                usage_page,
                usage,
                input_len,
                output_len,
                feature_len,
                product_name,
            });
        }

        SetupDiDestroyDeviceInfoList(h_dev_info);
    }
    results
}

pub fn find_and_open_mouse() -> Option<OpenedMouse> {
    let candidates = enumerate_candidates();

    // 1. Try current firmware (docs/protocolo-novo.md), preferring wired USB over 2.4 GHz.
    let mut new_candidates: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| {
            (is_new_usb(c.vid, c.pid) || is_new_wireless(c.vid, c.pid))
                && c.usage_page == 0x0001
                && c.usage == 0x0000
                && c.output_len >= 33
                && c.input_len >= 33
        })
        .collect();
    new_candidates.sort_by_key(|c| u8::from(!is_new_usb(c.vid, c.pid)));

    for c in new_candidates {
        let Some(link) = Win32HidLink::open(&c.path, c.input_len as usize, c.output_len as usize)
        else {
            continue;
        };
        if let Ok(mouse) = Novo::connect(Box::new(link)) {
            let (mode, label) = if is_new_usb(c.vid, c.pid) {
                ("usb", "Cabo USB")
            } else {
                ("wireless", "2.4 GHz")
            };
            return Some(OpenedMouse {
                mouse: Box::new(mouse),
                connection_mode: mode,
                connection_label: label,
            });
        }
    }

    // 2. Try legacy firmware (docs/protocolo-antigo.md), preferring PID 0x5B2E over 0x5B2F.
    let mut old_configs: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| is_old_pid(c.vid, c.pid) && c.feature_len == 33 && c.input_len != 33)
        .collect();
    old_configs.sort_by_key(|c| u8::from(c.pid != 0x5B2E));

    for cfg in old_configs {
        let Some(cfg_link) = Win32HidLink::open(&cfg.path, cfg.input_len as usize, cfg.output_len as usize)
        else {
            continue;
        };
        let notice_link = candidates
            .iter()
            .find(|c| c.vid == cfg.vid && c.pid == cfg.pid && c.input_len == 33)
            .and_then(|n| Win32HidLink::open(&n.path, n.input_len as usize, n.output_len as usize))
            .map(|l| Box::new(l) as Box<dyn Link>);
        if let Ok(mouse) = Antigo::connect(Box::new(cfg_link), notice_link) {
            return Some(OpenedMouse {
                mouse: Box::new(mouse),
                connection_mode: "wireless",
                connection_label: "Conectado (v1)",
            });
        }
    }

    // 3. Try SONiX 0x3151 protocol (docs/protocolo-sonix.md), preferring wired USB and usage 0x0002 / MI_02.
    let mut sonix_candidates: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| {
            (is_sonix_usb(c.vid, c.pid) || is_sonix_wireless(c.vid, c.pid))
                && c.usage_page == 0xFFFF
                && c.output_len >= 65
        })
        .collect();
    sonix_candidates.sort_by_key(|c| {
        (
            u8::from(!is_sonix_usb(c.vid, c.pid)),
            u8::from(c.usage != 0x0002),
            u8::from(!c.path.to_ascii_lowercase().contains("mi_02")),
        )
    });

    for c in sonix_candidates {
        let Some(link) = Win32HidLink::open(&c.path, c.input_len as usize, c.output_len as usize)
        else {
            continue;
        };
        if let Ok(mouse) = Sonix::connect(Box::new(link), c.pid, c.product_name.clone()) {
            let (mode, label) = match c.pid {
                0x5008 => ("usb", "Cabo USB"),
                0x5007 => ("wireless", "2.4 GHz 8K"),
                _ => ("wireless", "2.4 GHz"),
            };
            return Some(OpenedMouse {
                mouse: Box::new(mouse),
                connection_mode: mode,
                connection_label: label,
            });
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vid_and_pid_case_insensitively() {
        let p = r"\\?\hid#vid_248a&pid_5c2f&mi_02#7&12345&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(parse_vid_pid(p), Some((0x248A, 0x5C2F)));
        assert!(is_new_wireless(0x248A, 0x5C2F));
        assert!(!is_new_usb(0x248A, 0x5C2F));

        let p2 = r"\\?\HID#VID_248A&PID_5B2E&MI_01#8&abc";
        assert_eq!(parse_vid_pid(p2), Some((0x248A, 0x5B2E)));
        assert!(is_old_pid(0x248A, 0x5B2E));

        let m917 = r"\\?\hid#vid_3554&pid_f5d5&mi_01&col05#9&xyz";
        let (v, pid) = parse_vid_pid(m917).unwrap();
        assert!(
            !is_new_usb(v, pid)
                && !is_new_wireless(v, pid)
                && !is_old_pid(v, pid)
                && !is_sonix_usb(v, pid)
                && !is_sonix_wireless(v, pid)
        );

        assert!(is_sonix_usb(0x3151, 0x5008));
        assert!(is_sonix_wireless(0x3151, 0x5007));
        assert!(is_sonix_wireless(0x3151, 0x4026));
        assert!(is_sonix_wireless(0x3151, 0x4027));
        for blocked in [0x4001, 0x4002] {
            assert!(
                !is_new_usb(0x3151, blocked)
                    && !is_new_wireless(0x3151, blocked)
                    && !is_old_pid(0x3151, blocked)
                    && !is_sonix_usb(0x3151, blocked)
                    && !is_sonix_wireless(0x3151, blocked)
            );
        }

        assert_eq!(parse_vid_pid(r"\\?\hid#unknown"), None);
    }
}
