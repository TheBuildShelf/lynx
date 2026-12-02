//! Thin Windows helpers: window enumeration, foreground window, beeps.

#[derive(Clone, Debug, PartialEq)]
pub struct WinInfo {
    pub title: String,
    pub exe: String, // e.g. "eldenring.exe"
    pub pid: u32,
}

impl WinInfo {
    pub fn label(&self) -> String {
        let t: String = self.title.chars().take(48).collect();
        format!("{}  —  {}", self.exe, t)
    }
}

#[cfg(windows)]
mod imp {
    use super::WinInfo;
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
    use windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute;
    use windows_sys::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    fn info(hwnd: HWND, strict: bool) -> Option<WinInfo> {
        unsafe {
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 { return None; }
            if strict {
                if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 { return None; }
                let mut cloaked: u32 = 0;
                if DwmGetWindowAttribute(hwnd, 14, &mut cloaked as *mut u32 as *mut c_void, 4) == 0 && cloaked != 0 { return None; }
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 { return None; }
            let mut buf = vec![0u16; len as usize + 1];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 || pid == GetCurrentProcessId() { return None; }
            let h = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
            if h.is_null() { return None; }
            let mut pbuf = vec![0u16; 1024];
            let mut plen = pbuf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, pbuf.as_mut_ptr(), &mut plen);
            CloseHandle(h);
            if ok == 0 { return None; }
            let path = String::from_utf16_lossy(&pbuf[..plen as usize]);
            let exe = path.rsplit('\\').next().unwrap_or("").to_string();
            Some(WinInfo { title, exe, pid })
        }
    }

    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let v = &mut *(lparam as *mut Vec<WinInfo>);
        if let Some(i) = info(hwnd, true) { v.push(i); }
        1
    }

    pub fn list_windows() -> Vec<WinInfo> {
        let mut v: Vec<WinInfo> = Vec::new();
        unsafe { EnumWindows(Some(cb), &mut v as *mut Vec<WinInfo> as LPARAM); }
        v
    }

    pub fn foreground_window() -> Option<WinInfo> {
        unsafe { info(GetForegroundWindow(), false) }
    }

    pub fn monitor_count() -> u32 { unsafe { GetSystemMetrics(SM_CMONITORS).max(1) as u32 } }

    pub fn beep(freq: u32, ms: u32) {
        std::thread::spawn(move || unsafe { windows_sys::Win32::System::Diagnostics::Debug::Beep(freq, ms); });
    }
}

#[cfg(not(windows))]
mod imp {
    use super::WinInfo;
    pub fn list_windows() -> Vec<WinInfo> { vec![] }
    pub fn foreground_window() -> Option<WinInfo> { None }
    pub fn monitor_count() -> u32 { 1 }
    pub fn beep(_f: u32, _ms: u32) {}
}

pub use imp::*;

/// First visible window whose exe matches (case-insensitive) and, if given, whose title contains `title`.
pub fn find_window(exe: &str, title: &str) -> Option<WinInfo> {
    let all = list_windows();
    let by_exe: Vec<_> = all.iter().filter(|w| w.exe.eq_ignore_ascii_case(exe)).collect();
    by_exe.iter().find(|w| !title.is_empty() && w.title == title).or(by_exe.first()).map(|w| (*w).clone())
}
