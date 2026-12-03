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
    IUIAutomationTogglePattern, IUIAutomationValuePattern, TreeScope_Children, UIA_ButtonControlTypeId,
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
use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F10, VK_F11,
    VK_F12, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_HOME, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GetForegroundWindow, GetSystemMetrics, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW, SetForegroundWindow, ShowWindow,
    ASFW_ANY, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SW_RESTORE, WM_CLOSE,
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
    match cmd.spawn() {
        Ok(child) => Ok(child.id()),
        Err(_) => {
            // Fallback via PowerShell Start-Process para nomes de apps no PATH/Shell (ex.: notepad, calc, mspaint).
            let mut ps = std::process::Command::new("powershell");
            ps.args(["-NoProfile", "-Command"]);
            if args.is_empty() {
                ps.arg(format!("(Start-Process -FilePath '{}' -PassThru).Id", target.replace('\'', "''")));
            } else {
                let joined = args
                    .iter()
                    .map(|a| format!("'{}'", a.replace('\'', "''")))
                    .collect::<Vec<_>>()
                    .join(",");
                ps.arg(format!(
                    "(Start-Process -FilePath '{}' -ArgumentList @({joined}) -PassThru).Id",
                    target.replace('\'', "''")
                ));
            }
            let out = ps.output().map_err(|e| format!("falha ao abrir {target}: {e}"))?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
            let pid = String::from_utf8_lossy(&out.stdout).trim().parse::<u32>().unwrap_or(0);
            Ok(pid)
        }
    }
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
    let (nodes, truncated) = read_uia_tree(win.id as usize as HWND, 800, 32).unwrap_or_default();
    let (tree_text, disabled_element_indexes) = format_tree_text(&win, &nodes, query, max_elements);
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
        if let Some(el_ix) = element_index {
            let _ = uia_invoke_element(win.id as usize as HWND, el_ix);
        }
        focus_window(win.id as usize as HWND);
    }
    let mut batch = Vec::new();
    for unit in text.encode_utf16() {
        batch.push(key_unicode(unit, false));
        batch.push(key_unicode(unit, true));
    }
    send_inputs(&batch);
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

pub fn wait_for(
    app: &str,
    window_id: Option<u64>,
    window_index: Option<usize>,
    text: Option<&str>,
    enabled: Option<&str>,
    window_title: Option<&str>,
    timeout_ms: u64,
) -> Result<Snapshot, String> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(100, 120_000));
    loop {
        if let Some(wt) = window_title {
            let needle = wt.to_lowercase();
            if let Some(w) = list_windows(Some(app)).into_iter().find(|w| w.title.to_lowercase().contains(&needle)) {
                return get_app_state(app, Some(w.id), None, None, None, false);
            }
        } else if let Ok(snap) = get_app_state(app, window_id, window_index, None, None, false) {
            if let Some(t) = text
                && snap.tree_text.to_lowercase().contains(&t.to_lowercase())
            {
                return Ok(snap);
            }
            if let Some(en) = enabled {
                let needle = en.to_lowercase();
                let has_match = snap.tree_text.lines().any(|l| l.to_lowercase().contains(&needle));
                let any_disabled = snap
                    .tree_text
                    .lines()
                    .any(|l| l.to_lowercase().contains(&needle) && l.contains("[disabled]"));
                if has_match && !any_disabled {
                    return Ok(snap);
                }
            }
        }
        if Instant::now() >= deadline {
            return Err("wait_timeout".into());
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

fn focus_window(hwnd: HWND) {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
    std::thread::sleep(Duration::from_millis(35));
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
    w.app.to_lowercase() == sl || w.title.to_lowercase().contains(&sl) || w.app.to_lowercase().contains(&sl)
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
    unsafe {
        let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("UIA init: {e}"))?;
        let root = auto
            .ElementFromHandle(WinHWND(hwnd))
            .map_err(|e| format!("UIA ElementFromHandle: {e}"))?;
        let cond = auto.CreateTrueCondition().map_err(|e| format!("UIA cond: {e}"))?;

        let mut elems = Vec::new();
        let mut nodes = Vec::new();
        let mut truncated = false;
        let mut stack: Vec<(IUIAutomationElement, usize)> = vec![(root, 0)];

        while let Some((el, depth)) = stack.pop() {
            if nodes.len() >= max_nodes {
                truncated = true;
                break;
            }
            let idx = nodes.len();
            let role = el.CurrentControlType().map(role_name).unwrap_or("element").to_string();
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
            let value = el
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()
                .and_then(|vp| vp.CurrentValue().ok().map(|b| b.to_string()))
                .filter(|v| !v.is_empty());

            elems.push(el.clone());
            nodes.push(ElementNode { index: idx, depth, role, name, value, enabled, rect });

            if depth < max_depth
                && let Ok(children) = el.FindAll(TreeScope_Children, &cond)
                && let Ok(len) = children.Length()
            {
                for i in (0..len).rev() {
                    if let Ok(ch) = children.GetElement(i) {
                        stack.push((ch, depth + 1));
                    }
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
    let (_, nodes, _) = uia_elements(hwnd, 800, 32)?;
    let node = nodes.get(el_ix).ok_or_else(|| format!("element-index {el_ix} invalido"))?;
    Ok(node.rect.clone())
}

fn uia_invoke_element(hwnd: HWND, el_ix: usize) -> Result<bool, String> {
    let _com = ComGuard::new();
    let (elems, _, _) = uia_elements(hwnd, 800, 32)?;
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
    let (elems, _, _) = uia_elements(hwnd, 800, 32)?;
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
