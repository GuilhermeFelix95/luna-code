//! Backend nativo Windows para `luna computer` (Win32 + UI Automation + SendInput + PrintWindow/BitBlt).

#![allow(unsafe_code)]

use super::png::write_bgra_png;
use super::types::{
    format_tree_text, AppInfo, ElementNode, ElementRect, MouseBtn, ScreenshotInfo, ScrollDir, Snapshot, WindowInfo,
};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::core::BSTR;
use windows::Win32::Foundation::HWND as WinHWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern, IUIAutomationSelectionItemPattern,
    IUIAutomationTogglePattern, IUIAutomationValuePattern, UIA_ButtonControlTypeId,
    UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId, UIA_CustomControlTypeId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_GroupControlTypeId, UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId,
    UIA_InvokePatternId, UIA_ListControlTypeId, UIA_ListItemControlTypeId, UIA_MenuBarControlTypeId,
    UIA_MenuControlTypeId, UIA_MenuItemControlTypeId, UIA_PaneControlTypeId, UIA_RadioButtonControlTypeId,
    UIA_ScrollBarControlTypeId, UIA_SelectionItemPatternId, UIA_SliderControlTypeId, UIA_TabControlTypeId,
    UIA_TabItemControlTypeId, UIA_TextControlTypeId, UIA_TogglePatternId, UIA_ToolBarControlTypeId,
    UIA_TreeControlTypeId, UIA_TreeItemControlTypeId, UIA_ValuePatternId, UIA_WindowControlTypeId,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;

const PW_RENDERFULLCONTENT: u32 = 2;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, GetProcessId, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F10, VK_F11,
    VK_F12, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_HOME, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GetForegroundWindow, GetSystemMetrics, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW,
    SetForegroundWindow, ShowWindow, ASFW_ANY, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL, WM_CLOSE,
};

struct RawWin {
    hwnd: HWND,
    pid: u32,
    app: String,
    title: String,
    rect: RECT,
    minimized: bool,
    foreground: bool,
}

pub fn list_windows(app_filter: Option<&str>) -> Vec<WindowInfo> {
    let fg = unsafe { GetForegroundWindow() };
    let mut raw: Vec<RawWin> = Vec::new();
    let ptr = &mut raw as *mut Vec<RawWin> as LPARAM;

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return 1;
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if got <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&buf[..got as usize]);
            if title == "Luna Computer Overlay" {
                return 1;
            }
            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetWindowRect(hwnd, &mut rect) == 0 {
                return 1;
            }
            let minimized = IsIconic(hwnd) != 0;
            if !minimized && (rect.right - rect.left <= 1 || rect.bottom - rect.top <= 1) {
                return 1;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let app = process_name(pid).unwrap_or_else(|| format!("pid:{pid}"));
            let vec = &mut *(lparam as *mut Vec<RawWin>);
            vec.push(RawWin { hwnd, pid, app, title, rect, minimized, foreground: false });
            1
        }
    }

    unsafe {
        EnumWindows(Some(enum_cb), ptr);
    }
    for w in &mut raw {
        w.foreground = w.hwnd == fg;
    }

    let mut out = Vec::new();
    for (idx, w) in raw.into_iter().enumerate() {
        let info = WindowInfo {
            id: w.hwnd as usize as u64,
            index: idx,
            pid: w.pid,
            app: w.app,
            title: w.title,
            x: w.rect.left,
            y: w.rect.top,
            width: w.rect.right - w.rect.left,
            height: w.rect.bottom - w.rect.top,
            is_minimized: w.minimized,
            is_foreground: w.foreground,
        };
        if let Some(f) = app_filter
            && !matches_app(&info, f)
        {
            continue;
        }
        out.push(info);
    }
    for (i, w) in out.iter_mut().enumerate() {
        w.index = i;
    }
    out
}

pub fn list_apps() -> Vec<AppInfo> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for w in list_windows(None) {
        if seen.insert(w.pid) {
            out.push(AppInfo {
                name: w.app,
                pid: w.pid,
                title: w.title,
                window_id: w.id,
                is_minimized: w.is_minimized,
            });
        }
    }
    out
}

pub fn resolve_window(app: &str, window_id: Option<u64>, window_index: Option<usize>) -> Result<WindowInfo, String> {
    let wins = list_windows(Some(app));
    if wins.is_empty() {
        return Err(format!("app/janela nao encontrada: {app}"));
    }
    if let Some(id) = window_id {
        return wins
            .into_iter()
            .find(|w| w.id == id)
            .ok_or_else(|| format!("window-id {id} nao encontrado para {app}"));
    }
    if let Some(ix) = window_index {
        return wins
            .into_iter()
            .nth(ix)
            .ok_or_else(|| format!("window-index {ix} fora do intervalo para {app}"));
    }
    Ok(wins.into_iter().next().unwrap())
}

pub fn launch_app(target: &str, args: &[String]) -> Result<u32, String> {
    let mut cmd = std::process::Command::new(target);
    cmd.args(args);
    if let Ok(child) = cmd.spawn() {
        return Ok(child.id());
    }
    // Fallback rápido via ShellExecuteExW (<10 ms) para nomes do Shell/PATH/UWP (calc, mspaint, notepad, URIs).
    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let file: Vec<u16> = format!("{target}\0").encode_utf16().collect();
    let params_str = if args.is_empty() { None } else { Some(format!("{}\0", args.join(" "))) };
    let params_wide: Option<Vec<u16>> = params_str.as_ref().map(|s| s.encode_utf16().collect());
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file.as_ptr();
        sei.lpParameters = params_wide.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        sei.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut sei) != 0 {
            let pid = if !sei.hProcess.is_null() {
                let p = GetProcessId(sei.hProcess);
                windows_sys::Win32::Foundation::CloseHandle(sei.hProcess);
                p
            } else {
                0
            };
            return Ok(pid);
        }
    }
    Err(format!("falha ao abrir {target}"))
}

pub fn close_app(app: &str, force: bool) -> Result<(), String> {
    let wins = list_windows(Some(app));
    if wins.is_empty() {
        return Err(format!("nenhum app encontrado: {app}"));
    }
    if force {
        let pid = wins[0].pid;
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if h.is_null() {
                return Err(format!("sem permissao para encerrar pid {pid}"));
            }
            let ok = TerminateProcess(h, 1);
            windows_sys::Win32::Foundation::CloseHandle(h);
            if ok == 0 {
                return Err(format!("falha ao encerrar pid {pid}"));
            }
        }
        return Ok(());
    }
    for w in wins {
        unsafe {
            PostMessageW(w.id as usize as HWND, WM_CLOSE, 0, 0);
        }
    }
    Ok(())
}

pub fn get_app_state(
    app: &str,
    window_id: Option<u64>,
    window_index: Option<usize>,
    query: Option<&str>,
    max_elements: Option<usize>,
    capture_shot: bool,
) -> Result<Snapshot, String> {
    let win = resolve_window(app, window_id, window_index)?;
    let hwnd_usize = win.id as usize;
    let ((nodes, truncated), screenshot) = if capture_shot {
        let win_clone = win.clone();
        std::thread::scope(|s| {
            let shot_handle = s.spawn(move || capture_window_png(&win_clone, None));
            let tree = read_uia_tree(hwnd_usize as HWND, 250, 14).unwrap_or_default();
            let shot = shot_handle.join().unwrap_or_else(|_| Err("falha ao capturar screenshot".into()));
            (tree, Some(shot))
        })
    } else {
        (read_uia_tree(hwnd_usize as HWND, 250, 14).unwrap_or_default(), None)
    };
    let screenshot = match screenshot {
        Some(Ok(s)) => Some(s),
        Some(Err(e)) => return Err(e),
        None => None,
    };
    let (tree_text, disabled_element_indexes) = format_tree_text(&win, &nodes, query, max_elements);
    Ok(Snapshot {
        element_count: nodes.len(),
        window: win,
        tree_text,
        truncated,
        disabled_element_indexes,
        screenshot,
    })
}

pub fn capture_window_png(win: &WindowInfo, custom_out: Option<&Path>) -> Result<ScreenshotInfo, String> {
    let hwnd = win.id as usize as HWND;
    let w = win.width.max(1);
    let h = win.height.max(1);
    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    let ok = unsafe {
        let hdc_win = GetDC(hwnd);
        let hdc_mem = CreateCompatibleDC(hdc_win);
        let hbm = CreateCompatibleBitmap(hdc_win, w, h);
        let old = SelectObject(hdc_mem, hbm);
        let mut captured = PrintWindow(hwnd, hdc_mem, PW_RENDERFULLCONTENT) != 0;
        if !captured {
            let hdc_screen = GetDC(std::ptr::null_mut());
            captured = BitBlt(hdc_mem, 0, 0, w, h, hdc_screen, win.x, win.y, SRCCOPY) != 0;
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
        }
        if captured {
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [Default::default()],
            };
            GetDIBits(hdc_mem, hbm, 0, h as u32, bgra.as_mut_ptr() as *mut c_void, &mut bmi, DIB_RGB_COLORS);
        }
        SelectObject(hdc_mem, old);
        DeleteObject(hbm);
        DeleteDC(hdc_mem);
        ReleaseDC(hwnd, hdc_win);
        captured
    };
    if !ok {
        return Err("falha ao capturar screenshot da janela".into());
    }
    let path = custom_out.map(PathBuf::from).unwrap_or_else(default_screenshot_path);
    write_bgra_png(&path, w as u32, h as u32, &bgra)?;
    Ok(ScreenshotInfo { format: "png", width: w as u32, height: h as u32, path: path.display().to_string() })
}

pub fn capture_desktop_png(custom_out: Option<&Path>) -> Result<ScreenshotInfo, String> {
    let (vx, vy, vw, vh) = unsafe {
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if w > 0 && h > 0 {
            (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), w, h)
        } else {
            (0, 0, GetSystemMetrics(SM_CXSCREEN).max(1), GetSystemMetrics(SM_CYSCREEN).max(1))
        }
    };
    let mut bgra = vec![0u8; (vw as usize) * (vh as usize) * 4];
    unsafe {
        let hdc_screen = GetDC(std::ptr::null_mut());
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let hbm = CreateCompatibleBitmap(hdc_screen, vw, vh);
        let old = SelectObject(hdc_mem, hbm);
        BitBlt(hdc_mem, 0, 0, vw, vh, hdc_screen, vx, vy, SRCCOPY);
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: vw,
                biHeight: -vh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default()],
        };
        GetDIBits(hdc_mem, hbm, 0, vh as u32, bgra.as_mut_ptr() as *mut c_void, &mut bmi, DIB_RGB_COLORS);
        SelectObject(hdc_mem, old);
        DeleteObject(hbm);
        DeleteDC(hdc_mem);
        ReleaseDC(std::ptr::null_mut(), hdc_screen);
    }
    let path = custom_out.map(PathBuf::from).unwrap_or_else(default_screenshot_path);
    write_bgra_png(&path, vw as u32, vh as u32, &bgra)?;
    Ok(ScreenshotInfo { format: "png", width: vw as u32, height: vh as u32, path: path.display().to_string() })
}

#[allow(clippy::too_many_arguments)]
pub fn click(
    app: Option<&str>,
    window_id: Option<u64>,
    window_index: Option<usize>,
    element_index: Option<usize>,
    x: Option<i32>,
    y: Option<i32>,
    btn: MouseBtn,
    double: bool,
    modifiers: &[String],
    background: bool,
) -> Result<(), String> {
    if let (Some(app_sel), Some(el_ix)) = (app, element_index) {
        let win = resolve_window(app_sel, window_id, window_index)?;
        if btn == MouseBtn::Left && !double && modifiers.is_empty() && uia_invoke_element(win.id as usize as HWND, el_ix)? {
            return Ok(());
        }
        if background {
            return Err("elemento nao suporta acao em segundo plano sem foco".into());
        }
        let rect = uia_element_rect(win.id as usize as HWND, el_ix)?
            .ok_or_else(|| format!("elemento {el_ix} nao possui coordenadas na tela"))?;
        focus_window(win.id as usize as HWND);
        return send_mouse_click(rect.x + rect.width / 2, rect.y + rect.height / 2, btn, double, modifiers);
    }

    let (px, py) = match (x, y) {
        (Some(cx), Some(cy)) => {
            if let Some(app_sel) = app {
                let win = resolve_window(app_sel, window_id, window_index)?;
                if !background {
                    focus_window(win.id as usize as HWND);
                }
                (win.x + cx, win.y + cy)
            } else {
                (cx, cy)
            }
        }
        _ => return Err("informe --element-index ou --x e --y".into()),
    };
    send_mouse_click(px, py, btn, double, modifiers)
}

pub fn move_mouse(app: Option<&str>, window_id: Option<u64>, window_index: Option<usize>, x: i32, y: i32) -> Result<(), String> {
    let (px, py) = if let Some(app_sel) = app {
        let win = resolve_window(app_sel, window_id, window_index)?;
        (win.x + x, win.y + y)
    } else {
        (x, y)
    };
    let (ax, ay) = to_abs_coords(px, py);
    send_inputs(&[mouse_input(ax, ay, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)]);
    Ok(())
}

pub fn drag(
    app: Option<&str>,
    window_id: Option<u64>,
    window_index: Option<usize>,
    from_x: i32,
    from_y: i32,
    to_x: i32,
    to_y: i32,
) -> Result<(), String> {
    let (ox, oy) = if let Some(app_sel) = app {
        let win = resolve_window(app_sel, window_id, window_index)?;
        focus_window(win.id as usize as HWND);
        (win.x, win.y)
    } else {
        (0, 0)
    };
    let (ax1, ay1) = to_abs_coords(ox + from_x, oy + from_y);
    let (ax2, ay2) = to_abs_coords(ox + to_x, oy + to_y);
    send_inputs(&[
        mouse_input(ax1, ay1, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK),
        mouse_input(ax1, ay1, 0, MOUSEEVENTF_LEFTDOWN | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK),
    ]);
    std::thread::sleep(Duration::from_millis(35));
    send_inputs(&[
        mouse_input(ax2, ay2, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK),
        mouse_input(ax2, ay2, 0, MOUSEEVENTF_LEFTUP | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK),
    ]);
    Ok(())
}

pub fn scroll(
    app: Option<&str>,
    window_id: Option<u64>,
    window_index: Option<usize>,
    x: Option<i32>,
    y: Option<i32>,
    dir: ScrollDir,
    amount: i32,
) -> Result<(), String> {
    if let (Some(cx), Some(cy)) = (x, y) {
        move_mouse(app, window_id, window_index, cx, cy)?;
    } else if let Some(app_sel) = app {
        let win = resolve_window(app_sel, window_id, window_index)?;
        focus_window(win.id as usize as HWND);
        move_mouse(None, None, None, win.x + win.width / 2, win.y + win.height / 2)?;
    }
    let delta = amount.max(1) * 120;
    let (flag, data) = match dir {
        ScrollDir::Up => (MOUSEEVENTF_WHEEL, delta),
        ScrollDir::Down => (MOUSEEVENTF_WHEEL, -delta),
        ScrollDir::Right => (MOUSEEVENTF_HWHEEL, delta),
        ScrollDir::Left => (MOUSEEVENTF_HWHEEL, -delta),
    };
    send_inputs(&[mouse_input(0, 0, data as u32, flag)]);
    Ok(())
}

pub fn type_text(
    app: Option<&str>,
    window_id: Option<u64>,
    window_index: Option<usize>,
    element_index: Option<usize>,
    text: &str,
) -> Result<(), String> {
    if let Some(app_sel) = app {
        let win = resolve_window(app_sel, window_id, window_index)?;
        let hwnd = win.id as usize as HWND;
        focus_window(hwnd);
        if let Some(el_ix) = element_index {
            let focused = uia_focus_or_invoke(hwnd, el_ix).unwrap_or(false);
            if !focused
                && let Ok(Some(rect)) = uia_element_rect(hwnd, el_ix)
            {
                let _ = send_mouse_click(rect.x + rect.width / 2, rect.y + rect.height / 2, MouseBtn::Left, false, &[]);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    // Para textos multi-caractere, colar via clipboard (preservando o clipboard anterior) evita
    // perda/repeticao de caracteres Unicode no Notepad WinUI 3 e e ~50x mais rapido.
    if text.chars().count() > 1 {
        let crlf = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let prev_clip = get_clipboard_utf16();
        if set_clipboard_utf16(&crlf).is_ok() {
            let _ = hotkey(None, None, None, "Ctrl+V");
            std::thread::sleep(Duration::from_millis(35));
            if let Some(prev) = prev_clip {
                let _ = set_clipboard_utf16(&prev);
            }
            return Ok(());
        }
    }
    let normalized = text.replace("\r\n", "\n");
    for ch in normalized.chars() {
        match ch {
            '\n' => {
                send_inputs(&[key_vk(VK_RETURN, false)]);
                std::thread::sleep(Duration::from_millis(2));
                send_inputs(&[key_vk(VK_RETURN, true)]);
            }
            '\t' => {
                send_inputs(&[key_vk(VK_TAB, false)]);
                std::thread::sleep(Duration::from_millis(2));
                send_inputs(&[key_vk(VK_TAB, true)]);
            }
            _ => {
                let mut buf = [0u16; 2];
                for &mut unit in ch.encode_utf16(&mut buf) {
                    send_inputs(&[key_unicode(unit, false)]);
                    std::thread::sleep(Duration::from_millis(2));
                    send_inputs(&[key_unicode(unit, true)]);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

pub fn set_value(
    app: &str,
    window_id: Option<u64>,
    window_index: Option<usize>,
    element_index: usize,
    value: &str,
) -> Result<(), String> {
    let win = resolve_window(app, window_id, window_index)?;
    let hwnd = win.id as usize as HWND;
    if uia_set_value(hwnd, element_index, value)? {
        return Ok(());
    }
    // Fallback híbrido: foca elemento, seleciona tudo e cola.
    click(Some(app), window_id, window_index, Some(element_index), None, None, MouseBtn::Left, false, &[], false)?;
    hotkey(Some(app), window_id, window_index, "Ctrl+A")?;
    paste_text(Some(app), window_id, window_index, value)
}

pub fn press_key(app: Option<&str>, window_id: Option<u64>, window_index: Option<usize>, key: &str) -> Result<(), String> {
    if let Some(app_sel) = app {
        let win = resolve_window(app_sel, window_id, window_index)?;
        focus_window(win.id as usize as HWND);
    }
    let vk = parse_vk(key)?;
    send_inputs(&[key_vk(vk, false), key_vk(vk, true)]);
    Ok(())
}

pub fn hotkey(app: Option<&str>, window_id: Option<u64>, window_index: Option<usize>, combo: &str) -> Result<(), String> {
    if let Some(app_sel) = app {
        let win = resolve_window(app_sel, window_id, window_index)?;
        focus_window(win.id as usize as HWND);
    }
    let mut vks = Vec::new();
    for part in combo.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        vks.push(parse_vk(part)?);
    }
    if vks.is_empty() {
        return Err("atalho vazio".into());
    }
    let mut seq = Vec::with_capacity(vks.len() * 2);
    for &vk in &vks {
        seq.push(key_vk(vk, false));
    }
    for &vk in vks.iter().rev() {
        seq.push(key_vk(vk, true));
    }
    send_inputs(&seq);
    Ok(())
}

pub fn paste_text(app: Option<&str>, window_id: Option<u64>, window_index: Option<usize>, text: &str) -> Result<(), String> {
    set_clipboard_utf16(text)?;
    hotkey(app, window_id, window_index, "Ctrl+V")
}

fn node_matches_text(n: &ElementNode, needle_lower: &str) -> bool {
    n.name.to_lowercase().contains(needle_lower)
        || n.value.as_deref().is_some_and(|v| v.to_lowercase().contains(needle_lower))
}

pub fn matches_wait_criteria(
    nodes: &[ElementNode],
    text: Option<&str>,
    enabled: Option<&str>,
    min_elements: Option<usize>,
) -> bool {
    if let Some(min_el) = min_elements
        && nodes.len() < min_el
    {
        return false;
    }
    if let Some(t) = text {
        let needle = t.to_lowercase();
        if !nodes.iter().any(|n| node_matches_text(n, &needle)) {
            return false;
        }
    }
    if let Some(en) = enabled {
        let needle = en.to_lowercase();
        let has_match = nodes.iter().any(|n| node_matches_text(n, &needle));
        let any_disabled = nodes.iter().any(|n| node_matches_text(n, &needle) && !n.enabled);
        if !has_match || any_disabled {
            return false;
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
pub fn wait_for(
    app: Option<&str>,
    window_id: Option<u64>,
    window_index: Option<usize>,
    text: Option<&str>,
    enabled: Option<&str>,
    window_title: Option<&str>,
    min_elements: Option<usize>,
    timeout_ms: u64,
) -> Result<Snapshot, String> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(100, 120_000));
    let mut poll_ms = 25u64;
    loop {
        let candidate = if let Some(wt) = window_title {
            let needle = wt.to_lowercase();
            list_windows(app).into_iter().find(|w| w.title.to_lowercase().contains(&needle))
        } else if let Some(a) = app {
            resolve_window(a, window_id, window_index).ok()
        } else {
            None
        };

        if let Some(win) = candidate {
            let (nodes, truncated) = read_uia_tree(win.id as usize as HWND, 250, 14).unwrap_or_default();
            if (text.is_none() && enabled.is_none() && min_elements.is_none())
                || matches_wait_criteria(&nodes, text, enabled, min_elements)
            {
                return build_snapshot(win, &nodes, truncated, None, None, false);
            }
        }

        if Instant::now() >= deadline {
            return Err("wait_timeout".into());
        }
        std::thread::sleep(Duration::from_millis(poll_ms));
        poll_ms = (poll_ms * 2).min(100);
    }
}

fn build_snapshot(
    win: WindowInfo,
    nodes: &[ElementNode],
    truncated: bool,
    query: Option<&str>,
    max_elements: Option<usize>,
    capture_shot: bool,
) -> Result<Snapshot, String> {
    let (tree_text, disabled_element_indexes) = format_tree_text(&win, nodes, query, max_elements);
    let screenshot = if capture_shot {
        Some(capture_window_png(&win, None)?)
    } else {
        None
    };
    Ok(Snapshot {
        element_count: nodes.len(),
        window: win,
        tree_text,
        truncated,
        disabled_element_indexes,
        screenshot,
    })
}

fn focus_window(hwnd: HWND) {
    unsafe {
        if GetForegroundWindow() == hwnd && IsIconic(hwnd) == 0 {
            return;
        }
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.is_null() { GetWindowThreadProcessId(fg, std::ptr::null_mut()) } else { 0 };
        let target_tid = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        let attach_fg = fg_tid != 0 && fg_tid != cur_tid;
        let attach_target = target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid;
        if attach_fg {
            AttachThreadInput(cur_tid, fg_tid, 1);
        }
        if attach_target {
            AttachThreadInput(cur_tid, target_tid, 1);
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        } else {
            ShowWindow(hwnd, SW_SHOW);
        }
        BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd);
        if attach_target {
            AttachThreadInput(cur_tid, target_tid, 0);
        }
        if attach_fg {
            AttachThreadInput(cur_tid, fg_tid, 0);
        }
    }
    std::thread::sleep(Duration::from_millis(20));
}

fn send_mouse_click(px: i32, py: i32, btn: MouseBtn, double: bool, modifiers: &[String]) -> Result<(), String> {
    let mut mod_vks = Vec::new();
    for m in modifiers {
        mod_vks.push(parse_vk(m)?);
    }
    let (down_flag, up_flag) = match btn {
        MouseBtn::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseBtn::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseBtn::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    let (ax, ay) = to_abs_coords(px, py);
    let mut seq = Vec::new();
    for &vk in &mod_vks {
        seq.push(key_vk(vk, false));
    }
    seq.push(mouse_input(ax, ay, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK));
    let clicks = if double { 2 } else { 1 };
    for _ in 0..clicks {
        seq.push(mouse_input(ax, ay, 0, down_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK));
        seq.push(mouse_input(ax, ay, 0, up_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK));
    }
    for &vk in mod_vks.iter().rev() {
        seq.push(key_vk(vk, true));
    }
    send_inputs(&seq);
    Ok(())
}

fn to_abs_coords(px: i32, py: i32) -> (i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        let ax = (((px - vx) as i64 * 65_535) / (vw - 1).max(1) as i64).clamp(0, 65_535) as i32;
        let ay = (((py - vy) as i64 * 65_535) / (vh - 1).max(1) as i64).clamp(0, 65_535) as i32;
        (ax, ay)
    }
}

fn send_inputs(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    unsafe {
        SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

fn mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx, dy, mouseData: mouse_data, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn key_vk(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn key_unicode(ch: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: ch,
                dwFlags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn get_clipboard_utf16() -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let text = if !handle.is_null() {
            let ptr = GlobalLock(handle) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 {
                    len += 1;
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                GlobalUnlock(handle);
                Some(s)
            } else {
                None
            }
        } else {
            None
        };
        CloseClipboard();
        text
    }
}

fn set_clipboard_utf16(text: &str) -> Result<(), String> {
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("nao consegui abrir a area de transferencia".into());
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if hmem.is_null() {
            CloseClipboard();
            return Err("falha ao alocar memoria para clipboard".into());
        }
        let ptr = GlobalLock(hmem) as *mut u16;
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            GlobalUnlock(hmem);
            SetClipboardData(CF_UNICODETEXT, hmem);
        }
        CloseClipboard();
    }
    Ok(())
}

fn parse_vk(raw: &str) -> Result<u16, String> {
    let k = raw.trim().to_ascii_lowercase();
    let vk = match k.as_str() {
        "return" | "enter" => VK_RETURN,
        "escape" | "esc" => VK_ESCAPE,
        "tab" => VK_TAB,
        "space" => VK_SPACE,
        "backspace" => VK_BACK,
        "delete" | "del" => VK_DELETE,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" | "prior" => VK_PRIOR,
        "pagedown" | "next" => VK_NEXT,
        "ctrl" | "control" | "cmdorctrl" => VK_CONTROL,
        "alt" | "menu" => VK_MENU,
        "shift" => VK_SHIFT,
        "win" | "super" | "meta" | "cmd" => VK_LWIN,
        "f1" => VK_F1,
        "f2" => VK_F2,
        "f3" => VK_F3,
        "f4" => VK_F4,
        "f5" => VK_F5,
        "f6" => VK_F6,
        "f7" => VK_F7,
        "f8" => VK_F8,
        "f9" => VK_F9,
        "f10" => VK_F10,
        "f11" => VK_F11,
        "f12" => VK_F12,
        s if s.len() == 1 => {
            let ch = s.chars().next().unwrap().to_ascii_uppercase();
            if ch.is_ascii_alphanumeric() {
                ch as u16
            } else {
                return Err(format!("tecla nao suportada: {raw}"));
            }
        }
        _ => return Err(format!("tecla nao suportada: {raw}")),
    };
    Ok(vk)
}

fn process_name(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        windows_sys::Win32::Foundation::CloseHandle(h);
        if ok == 0 || len == 0 {
            return None;
        }
        let p = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&p)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
    }
}

fn matches_app(w: &WindowInfo, sel: &str) -> bool {
    let s = sel.trim();
    if let Some(pid_str) = s.strip_prefix("pid:")
        && let Ok(p) = pid_str.parse::<u32>()
    {
        return w.pid == p;
    }
    let sl = s.to_lowercase();
    let app_l = w.app.to_lowercase();
    let title_l = w.title.to_lowercase();
    if app_l == sl || title_l.contains(&sl) || app_l.contains(&sl) {
        return true;
    }
    match sl.as_str() {
        "calculator" | "calculadora" | "calc" => {
            title_l.contains("calculadora") || title_l.contains("calculator") || app_l.contains("calculator")
        }
        "notepad" | "bloco de notas" => {
            title_l.contains("bloco de notas") || title_l.contains("notepad") || app_l.contains("notepad")
        }
        "paint" | "mspaint" => title_l.contains("paint") || app_l.contains("mspaint"),
        _ => false,
    }
}

fn default_screenshot_path() -> PathBuf {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("luna").join("screenshots").join(format!("shot-{ts}.png"))
}

// ---------- UI Automation (COM) ----------

struct ComGuard;
impl ComGuard {
    fn new() -> Self {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        Self
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn uia_elements(hwnd: HWND, max_nodes: usize, max_depth: usize) -> Result<(Vec<IUIAutomationElement>, Vec<ElementNode>, bool), String> {
    let deadline = Instant::now() + Duration::from_millis(2500);
    unsafe {
        let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("UIA init: {e}"))?;
        let root = auto
            .ElementFromHandle(WinHWND(hwnd))
            .map_err(|e| format!("UIA ElementFromHandle: {e}"))?;
        let walker = auto.ControlViewWalker().map_err(|e| format!("UIA walker: {e}"))?;

        let mut elems = Vec::new();
        let mut nodes = Vec::new();
        let mut truncated = false;
        let mut stack: Vec<(IUIAutomationElement, usize)> = vec![(root, 0)];

        while let Some((el, depth)) = stack.pop() {
            if nodes.len() >= max_nodes || Instant::now() >= deadline {
                truncated = true;
                break;
            }
            let idx = nodes.len();
            let ctrl_type = el.CurrentControlType().ok();
            let role = ctrl_type.map(role_name).unwrap_or("element").to_string();
            let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
            let enabled = el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true);
            let rect = el.CurrentBoundingRectangle().ok().and_then(|r| {
                let w = r.right - r.left;
                let h = r.bottom - r.top;
                (w > 0 && h > 0).then_some(ElementRect {
                    x: r.left,
                    y: r.top,
                    width: w,
                    height: h,
                })
            });
            let may_have_value = ctrl_type.is_some_and(|id| {
                id == UIA_EditControlTypeId
                    || id == UIA_DocumentControlTypeId
                    || id == UIA_ComboBoxControlTypeId
                    || id == UIA_SliderControlTypeId
                    || id == UIA_TextControlTypeId
                    || id == UIA_CustomControlTypeId
            });
            let value = if may_have_value {
                el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    .ok()
                    .and_then(|vp| vp.CurrentValue().ok().map(|b| b.to_string()))
                    .filter(|v| !v.is_empty())
            } else {
                None
            };

            elems.push(el.clone());
            nodes.push(ElementNode { index: idx, depth, role, name, value, enabled, rect });

            if depth < max_depth
                && let Ok(mut child) = walker.GetFirstChildElement(&el)
            {
                let mut children = Vec::new();
                while children.len() < 80 {
                    children.push(child.clone());
                    let Ok(next) = walker.GetNextSiblingElement(&child) else { break };
                    child = next;
                }
                for ch in children.into_iter().rev() {
                    stack.push((ch, depth + 1));
                }
            }
        }
        Ok((elems, nodes, truncated))
    }
}

fn read_uia_tree(hwnd: HWND, max_nodes: usize, max_depth: usize) -> Result<(Vec<ElementNode>, bool), String> {
    let _com = ComGuard::new();
    let (_, nodes, truncated) = uia_elements(hwnd, max_nodes, max_depth)?;
    Ok((nodes, truncated))
}

fn uia_element_rect(hwnd: HWND, el_ix: usize) -> Result<Option<ElementRect>, String> {
    let _com = ComGuard::new();
    let (_, nodes, _) = uia_elements(hwnd, 250, 14)?;
    let node = nodes.get(el_ix).ok_or_else(|| format!("element-index {el_ix} invalido"))?;
    Ok(node.rect.clone())
}

fn uia_focus_or_invoke(hwnd: HWND, el_ix: usize) -> Result<bool, String> {
    let _com = ComGuard::new();
    let (elems, _, _) = uia_elements(hwnd, 250, 14)?;
    let el = elems.get(el_ix).ok_or_else(|| format!("element-index {el_ix} invalido"))?;
    unsafe {
        if el.SetFocus().is_ok() {
            return Ok(true);
        }
        if let Ok(inv) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            && inv.Invoke().is_ok()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn uia_invoke_element(hwnd: HWND, el_ix: usize) -> Result<bool, String> {
    let _com = ComGuard::new();
    let (elems, _, _) = uia_elements(hwnd, 250, 14)?;
    let el = elems.get(el_ix).ok_or_else(|| format!("element-index {el_ix} invalido"))?;
    unsafe {
        if let Ok(inv) = el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
            && inv.Invoke().is_ok()
        {
            return Ok(true);
        }
        if let Ok(sel) = el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            && sel.Select().is_ok()
        {
            return Ok(true);
        }
        if let Ok(tog) = el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            && tog.Toggle().is_ok()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn uia_set_value(hwnd: HWND, el_ix: usize, value: &str) -> Result<bool, String> {
    let _com = ComGuard::new();
    let (elems, _, _) = uia_elements(hwnd, 250, 14)?;
    let el = elems.get(el_ix).ok_or_else(|| format!("element-index {el_ix} invalido"))?;
    unsafe {
        if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            && vp.SetValue(&BSTR::from(value)).is_ok()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn role_name(id: windows::Win32::UI::Accessibility::UIA_CONTROLTYPE_ID) -> &'static str {
    if id == UIA_ButtonControlTypeId { "button" }
    else if id == UIA_EditControlTypeId { "edit" }
    else if id == UIA_DocumentControlTypeId { "document" }
    else if id == UIA_TextControlTypeId { "text" }
    else if id == UIA_WindowControlTypeId { "window" }
    else if id == UIA_PaneControlTypeId { "pane" }
    else if id == UIA_MenuBarControlTypeId { "menubar" }
    else if id == UIA_MenuControlTypeId { "menu" }
    else if id == UIA_MenuItemControlTypeId { "menuitem" }
    else if id == UIA_ListControlTypeId { "list" }
    else if id == UIA_ListItemControlTypeId { "listitem" }
    else if id == UIA_TabControlTypeId { "tab" }
    else if id == UIA_TabItemControlTypeId { "tabitem" }
    else if id == UIA_CheckBoxControlTypeId { "checkbox" }
    else if id == UIA_RadioButtonControlTypeId { "radio" }
    else if id == UIA_ComboBoxControlTypeId { "combobox" }
    else if id == UIA_HyperlinkControlTypeId { "link" }
    else if id == UIA_ImageControlTypeId { "image" }
    else if id == UIA_GroupControlTypeId { "group" }
    else if id == UIA_ToolBarControlTypeId { "toolbar" }
    else if id == UIA_ScrollBarControlTypeId { "scrollbar" }
    else if id == UIA_SliderControlTypeId { "slider" }
    else if id == UIA_TreeControlTypeId { "tree" }
    else if id == UIA_TreeItemControlTypeId { "treeitem" }
    else if id == UIA_CustomControlTypeId { "custom" }
    else { "element" }
}

// Mantem `HashMap` disponivel caso queira futuras consultas em cache.
#[allow(dead_code)]
fn _keep_hashmap(_: HashMap<String, String>) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(index: usize, role: &str, name: &str, value: Option<&str>, enabled: bool) -> ElementNode {
        ElementNode {
            index,
            depth: 0,
            role: role.into(),
            name: name.into(),
            value: value.map(Into::into),
            enabled,
            rect: Some(ElementRect { x: 0, y: 0, width: 100, height: 40 }),
        }
    }

    #[test]
    fn wait_criteria_ignora_indice_zero_e_coordenadas() {
        let splash = vec![node(0, "window", "Calculadora", None, true)];
        assert!(!matches_wait_criteria(&splash, Some("0"), None, None));

        let loaded = vec![
            node(0, "window", "Calculadora", None, true),
            node(1, "text", "Exibição é 0", None, true),
        ];
        assert!(matches_wait_criteria(&loaded, Some("0"), None, None));
        assert!(!matches_wait_criteria(&loaded, Some("0"), None, Some(5)));
    }
}
