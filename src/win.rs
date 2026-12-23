//! Thin Win32 helpers: process info, icons, autostart, and placing/focusing the overlay window.

use crate::config::Position;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::ExtractIconExW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

pub struct IconRgba {
    pub size: usize,
    pub rgba: Vec<u8>,
}

pub fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// The friendly name in the exe's version info ("Google Chrome" for chrome.exe).
pub fn file_description(path: &str) -> Option<String> {
    unsafe {
        let path = HSTRING::from(path);
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast()).ok()?;

        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(data.as_ptr().cast(), w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool()
            || len < 4
        {
            return None;
        }
        let lang = *(ptr as *const u16);
        let codepage = *(ptr as *const u16).add(1);
        let query = HSTRING::from(format!("\\StringFileInfo\\{lang:04x}{codepage:04x}\\FileDescription"));
        if !VerQueryValueW(data.as_ptr().cast(), &query, &mut ptr, &mut len).as_bool() || len == 0 {
            return None;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize));
        let s = s.trim_end_matches('\0').trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

/// The exe's large icon as straight RGBA.
pub fn file_icon(path: &str) -> Option<IconRgba> {
    unsafe {
        let mut icon = HICON::default();
        if ExtractIconExW(&HSTRING::from(path), 0, Some(&mut icon), None, 1) == 0 || icon.is_invalid() {
            return None;
        }
        let result = icon_to_rgba(icon);
        let _ = DestroyIcon(icon);
        result
    }
}

unsafe fn icon_to_rgba(icon: HICON) -> Option<IconRgba> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let free = |info: &ICONINFO| {
            let _ = DeleteObject(info.hbmColor.into());
            let _ = DeleteObject(info.hbmMask.into());
        };
        if info.hbmColor.is_invalid() {
            free(&info);
            return None;
        }
        let mut bmp = BITMAP::default();
        GetObjectW(info.hbmColor.into(), size_of::<BITMAP>() as i32, Some((&raw mut bmp).cast()));
        let size = bmp.bmWidth.max(0) as usize;
        if size == 0 || bmp.bmHeight as usize != size {
            free(&info);
            return None;
        }
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32), // top-down rows
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; size * size * 4];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, info.hbmColor, 0, size as u32, Some(px.as_mut_ptr().cast()), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        free(&info);
        if lines == 0 {
            return None;
        }
        // Old-style icons carry no alpha channel; treat them as opaque.
        let has_alpha = px.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
        for p in px.as_chunks_mut::<4>().0 {
            p.swap(0, 2); // BGRA -> RGBA
            if !has_alpha {
                p[3] = 255;
            }
        }
        Some(IconRgba { size, rgba: px })
    }
}

// ---- Launch at startup (HKCU Run key) ----

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("BVM");

/// BVM used to start as "SAM": if that startup entry exists, replace it with BVM's own.
pub fn migrate_autostart() {
    let old = w!("SAM");
    let had_old = unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, old, RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS };
    if had_old {
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, old);
        }
        if let Err(e) = set_autostart(true) {
            crate::log(&format!("moving startup entry from SAM: {e}"));
        }
    }
}

fn dword(subkey: PCWSTR, value: PCWSTR) -> Option<u32> {
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, subkey, value, RRF_RT_REG_DWORD, None, Some((&raw mut data).cast()), Some(&mut size)) };
    (r == ERROR_SUCCESS).then_some(data)
}

/// Windows' app mode (true for light) and the accent color the user picked, if it can be read.
pub fn system_theme() -> (bool, Option<[u8; 3]>) {
    let light = dword(w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme")).is_some_and(|v| v != 0);
    // Stored as 0xAABBGGRR.
    let accent = dword(w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent"), w!("AccentColorMenu"))
        .map(|c| [c as u8, (c >> 8) as u8, (c >> 16) as u8]);
    (light, accent)
}

pub fn autostart_enabled() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, None, None) == ERROR_SUCCESS }
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let err = unsafe {
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd: Vec<u16> =
                format!("\"{}\" --hidden", exe.display()).encode_utf16().chain(Some(0)).collect();
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, REG_SZ.0, Some(cmd.as_ptr().cast()), (cmd.len() * 2) as u32)
        } else {
            let e = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
            if e == ERROR_FILE_NOT_FOUND { ERROR_SUCCESS } else { e }
        }
    };
    if err == ERROR_SUCCESS { Ok(()) } else { Err(windows::core::Error::from(err.to_hresult()).message()) }
}

// ---- Single instance ----

/// Returns false if another BVM is already running. The mutex lives until the process exits.
pub fn claim_single_instance() -> bool {
    unsafe {
        let r = CreateMutexW(None, false, w!("Local\\BVM.SingleInstance"));
        r.is_ok() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

// ---- Overlay window ----

pub fn round_corners(hwnd: HWND, round: bool) {
    let pref = if round { DWMWCP_ROUND } else { DWMWCP_DONOTROUND };
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const pref).cast(), size_of_val(&pref) as u32);
    }
}

/// Sizes and positions the window, topmost if `on_top`: at `last` when remembered and still on a screen,
/// otherwise on the monitor under the mouse. Sizes are in egui points.
pub fn place(hwnd: HWND, width_pt: f32, height_pt: f32, pos: Position, last: Option<[i32; 2]>, show: bool, on_top: bool) {
    unsafe {
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let saved = last.filter(|_| pos == Position::Remembered).map(|[x, y]| POINT { x, y });
        // A monitor unplugged since leaves the saved spot off-screen; then it opens bottom right.
        let saved = saved.filter(|p| !MonitorFromPoint(*p, MONITOR_DEFAULTTONULL).is_invalid());
        let mon = MonitorFromPoint(saved.unwrap_or(cursor), MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dpi, mut _y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut _y);
        let scale = dpi as f32 / 96.0;
        let (w, h) = ((width_pt * scale).round() as i32, (height_pt * scale).round() as i32);
        let wa = mi.rcWork;
        let margin = (12.0 * scale) as i32;
        let (x, y) = match (pos, saved) {
            (_, Some(p)) => (p.x, p.y),
            (Position::Center, None) => (wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2),
            (Position::BottomRight | Position::Remembered, None) => (wa.right - w - margin, wa.bottom - h - margin),
        };
        let flags = if show { SWP_SHOWWINDOW } else { SWP_NOACTIVATE };
        let _ = SetWindowPos(hwnd, Some(if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST }), x, y, w, h, flags);
    }
}

/// Resizes the window where it is (after the user dragged it). Sizes are in egui points.
/// With `on_screen` it moves up when it would grow past the taskbar.
pub fn resize(hwnd: HWND, width_pt: f32, height_pt: f32, on_screen: bool) {
    unsafe {
        let scale = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as f32 / 96.0;
        let (w, h) = ((width_pt * scale).round() as i32, (height_pt * scale).round() as i32);
        let mut flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        let (mut x, mut y) = (0, 0);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if on_screen
            && let Some([left, top]) = top_left(hwnd)
            && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool()
            && top + h > mi.rcWork.bottom
        {
            (x, y) = (left, (mi.rcWork.bottom - h).max(mi.rcWork.top));
            flags &= !SWP_NOMOVE;
        }
        let _ = SetWindowPos(hwnd, None, x, y, w, h, flags);
    }
}

/// The mouse's height on the screen, in pixels.
pub fn cursor_y() -> i32 {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p.y
}

/// The window's top-left corner in screen pixels.
pub fn top_left(hwnd: HWND) -> Option<[i32; 2]> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok().map(|_| [r.left, r.top])
}

pub fn hide(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

pub fn is_visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() }
}

/// Whether this process runs as administrator.
pub fn is_elevated() -> bool {
    use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut info = TOKEN_ELEVATION::default();
        let mut len = 0;
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        let ok = GetTokenInformation(token, TokenElevation, Some((&raw mut info).cast()), size, &mut len).is_ok();
        let _ = CloseHandle(token);
        ok && info.TokenIsElevated != 0
    }
}

/// Starts `exe` as administrator, which shows the Windows prompt. False if that was refused.
pub fn run_as_admin(exe: &std::path::Path, args: &str) -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    let (exe, args) = (HSTRING::from(exe.as_os_str()), HSTRING::from(args));
    // ShellExecute reports success as a value above 32.
    unsafe { ShellExecuteW(None, w!("runas"), &exe, &args, None, SW_SHOWNORMAL).0 as isize > 32 }
}

/// Takes keyboard focus away from whatever is in front (a game, usually).
pub fn focus(hwnd: HWND) {
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return;
        }
        // Windows refuses focus changes it didn't see coming; borrowing the foreground
        // thread's input state is the documented-by-folklore way around that.
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        let attached = fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
    }
}

pub fn center_cursor_on(hwnd: HWND) {
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_ok() {
            let _ = SetCursorPos((r.left + r.right) / 2, r.top + (r.bottom - r.top) / 3);
        }
    }
}

// ---- Running programs (for profile rules) ----

/// Every running process: pid -> (parent pid, lowercase exe name).
fn processes() -> std::collections::HashMap<u32, (u32, String)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = std::collections::HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let exe = String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase();
            out.insert(e.th32ProcessID, (e.th32ParentProcessID, exe));
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// Lowercase exe name to one pid running it.
pub fn running() -> std::collections::HashMap<String, u32> {
    processes().into_iter().map(|(pid, (_, exe))| (exe, pid)).collect()
}

/// Lowercase exe names of every running process.
pub fn running_exes() -> std::collections::HashSet<String> {
    processes().into_values().map(|(_, exe)| exe).collect()
}

/// For a msedgewebview2.exe process, the pid of the app that hosts it (first ancestor that isn't WebView2).
pub fn webview_host(pid: u32) -> Option<u32> {
    let procs = processes();
    let mut cur = pid;
    for _ in 0..16 {
        let (parent, _) = procs.get(&cur)?;
        let (_, parent_exe) = procs.get(parent)?;
        if parent_exe != "msedgewebview2.exe" {
            return Some(*parent);
        }
        cur = *parent;
    }
    None
}

/// Lowercase exe names of programs that have a visible window, sorted: the apps a user would recognise.
pub fn windowed_apps() -> Vec<String> {
    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        unsafe {
            let pids = &mut *(lparam.0 as *mut Vec<u32>);
            if IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                pids.push(pid);
            }
        }
        true.into()
    }
    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&raw mut pids as isize));
    }
    let mut names: Vec<String> = pids
        .into_iter()
        .filter(|&p| p != std::process::id())
        .filter_map(process_path)
        .filter_map(|p| p.rsplit('\\').next().map(str::to_lowercase))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Lowercase exe name of the app in front, unless it is BVM itself.
pub fn foreground_exe() -> Option<String> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let path = process_path(pid)?;
        Some(path.rsplit(['\\', '/']).next()?.to_lowercase())
    }
}

/// Small-icon size in pixels (16 at 100% scaling), what the tray shows.
pub fn small_icon_size() -> i32 {
    unsafe { GetSystemMetrics(SM_CXSMICON) }
}

/// Windows' own speaker-with-waves icon (the one its volume tray icon used), at `size` pixels.
pub fn classic_volume_icon(size: i32) -> Option<HICON> {
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let path: Vec<u16> = format!(r"{windir}\System32\SndVolSSO.dll").encode_utf16().collect();
    let mut file = [0u16; 260];
    let n = path.len().min(259);
    file[..n].copy_from_slice(&path[..n]);
    let mut icon = [HICON::default()];
    // Index 5 is the speaker with three waves.
    let n = unsafe { PrivateExtractIconsW(&file, 5, size, size, Some(&mut icon), None, 0) };
    (n == 1 && !icon[0].is_invalid()).then_some(icon[0])
}

pub fn classic_volume_rgba(size: i32) -> Option<IconRgba> {
    let icon = classic_volume_icon(size)?;
    unsafe {
        let r = icon_to_rgba(icon);
        let _ = DestroyIcon(icon);
        r
    }
}

/// True while the window has the keyboard.
pub fn is_foreground(hwnd: HWND) -> bool {
    unsafe { GetForegroundWindow() == hwnd }
}

/// Moves the window in or out of the always-on-top layer without touching its place or focus.
pub fn set_on_top(hwnd: HWND, on: bool) {
    let layer = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe {
        let _ = SetWindowPos(hwnd, Some(layer), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Explorer's file dialog for choosing a program. Returns its full path.
/// Blocks until the dialog closes, so call it on a thread of its own.
pub fn pick_exe(owner: isize) -> Option<String> {
    let filter: Vec<u16> = "Programs\0*.exe\0\0".encode_utf16().collect();
    let mut file = [0u16; 1024];
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: HWND(owner as *mut _),
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        if !GetOpenFileNameW(&mut ofn).as_bool() {
            return None;
        }
    }
    let len = file.iter().position(|&c| c == 0)?;
    Some(String::from_utf16_lossy(&file[..len]))
}
