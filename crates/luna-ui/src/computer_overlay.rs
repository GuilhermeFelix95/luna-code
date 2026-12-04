//! Overlay transparente e click-through na borda da tela do PC enquanto a Luna
//! executa ações de Computer Use, reutilizando o feixe animado de `tab_beam`.

#![allow(unsafe_code)]

#[cfg(windows)]
mod imp {
    use crate::tab_beam::perimeter_point;
    use std::ffi::c_void;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetSystemMetrics, PeekMessageW, RegisterClassW,
        SetWindowDisplayAffinity, SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, HWND_TOPMOST,
        MSG, PM_REMOVE, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNA,
        ULW_ALPHA, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        WS_POPUP,
    };

    const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;
    const BAND: i32 = 14;
    pub const OVERLAY_TITLE: &str = "Luna Computer Overlay";

    enum Cmd {
        SetActive { active: bool, color_rgb: u32 },
        Stop,
    }

    pub struct OverlayController {
        tx: Sender<Cmd>,
    }

    impl OverlayController {
        pub fn new() -> Self {
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("luna-computer-overlay".into())
                .spawn(move || run_overlay_thread(rx))
                .ok();
            Self { tx }
        }

        pub fn set_active(&self, active: bool, color_rgb: u32) {
            let _ = self.tx.send(Cmd::SetActive { active, color_rgb });
        }
    }

    impl Drop for OverlayController {
        fn drop(&mut self) {
            let _ = self.tx.send(Cmd::Stop);
        }
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct DibSurface {
        hdc: HDC,
        hbm: HBITMAP,
        old: *mut c_void,
        bits: *mut u32,
        w: i32,
        h: i32,
    }

    impl DibSurface {
        unsafe fn new(w: i32, h: i32) -> Option<Self> {
            unsafe {
                let hdc = CreateCompatibleDC(std::ptr::null_mut());
                if hdc.is_null() {
                    return None;
                }
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w,
                        biHeight: -h,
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
                let mut bits_ptr: *mut c_void = std::ptr::null_mut();
                let hbm = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, std::ptr::null_mut(), 0);
                if hbm.is_null() || bits_ptr.is_null() {
                    DeleteDC(hdc);
                    return None;
                }
                let old = SelectObject(hdc, hbm);
                Some(Self { hdc, hbm, old, bits: bits_ptr as *mut u32, w, h })
            }
        }

        fn pixels_mut(&mut self) -> &mut [u32] {
            unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
        }
    }

    impl Drop for DibSurface {
        fn drop(&mut self) {
            unsafe {
                SelectObject(self.hdc, self.old);
                DeleteObject(self.hbm);
                DeleteDC(self.hdc);
            }
        }
    }

    fn clear_border_band(buf: &mut [u32], w: i32, h: i32) {
        let wu = w as usize;
        let band = (BAND as usize).min(h as usize / 2).min(wu / 2);
        // Faixas superior e inferior.
        buf[..band * wu].fill(0);
        let bottom_start = (h as usize - band) * wu;
        buf[bottom_start..].fill(0);
        // Faixas laterais esquerda e direita.
        for y in band..(h as usize - band) {
            let row = y * wu;
            buf[row..row + band].fill(0);
            buf[row + wu - band..row + wu].fill(0);
        }
    }

    struct Canvas<'a> {
        buf: &'a mut [u32],
        w: i32,
        h: i32,
    }

    impl Canvas<'_> {
        #[inline]
        fn blend_px(&mut self, x: i32, y: i32, rgb: [u8; 3], alpha: f32) {
            if x < 0 || y < 0 || x >= self.w || y >= self.h || alpha <= 0.002 {
                return;
            }
            let idx = (y * self.w + x) as usize;
            let a = alpha.clamp(0.0, 1.0);
            let sa = (a * 255.0) as u32;
            let sr = ((rgb[0] as f32) * a) as u32;
            let sg = ((rgb[1] as f32) * a) as u32;
            let sb = ((rgb[2] as f32) * a) as u32;

            let dst = self.buf[idx];
            if dst == 0 {
                self.buf[idx] = (sa << 24) | (sr << 16) | (sg << 8) | sb;
                return;
            }
            let inv = 255 - sa;
            let da = (dst >> 24) & 0xFF;
            let dr = (dst >> 16) & 0xFF;
            let dg = (dst >> 8) & 0xFF;
            let db = dst & 0xFF;

            let oa = (sa + (da * inv) / 255).min(255);
            let or = (sr + (dr * inv) / 255).min(255);
            let og = (sg + (dg * inv) / 255).min(255);
            let ob = (sb + (db * inv) / 255).min(255);
            self.buf[idx] = (oa << 24) | (or << 16) | (og << 8) | ob;
        }

        fn draw_segment(&mut self, p0: (f32, f32), p1: (f32, f32), radius_px: f32, rgb: [u8; 3], alpha: f32) {
            let (x0, y0) = p0;
            let (x1, y1) = p1;
            let min_x = (x0.min(x1) - radius_px - 1.0).floor().max(0.0) as i32;
            let max_x = (x0.max(x1) + radius_px + 1.0).ceil().min((self.w - 1) as f32) as i32;
            let min_y = (y0.min(y1) - radius_px - 1.0).floor().max(0.0) as i32;
            let max_y = (y0.max(y1) + radius_px + 1.0).ceil().min((self.h - 1) as f32) as i32;

            let dx = x1 - x0;
            let dy = y1 - y0;
            let len_sq = dx * dx + dy * dy;

            for py in min_y..=max_y {
                for px in min_x..=max_x {
                    let fx = px as f32 + 0.5;
                    let fy = py as f32 + 0.5;
                    let t = if len_sq > 0.0001 {
                        (((fx - x0) * dx + (fy - y0) * dy) / len_sq).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let cx = x0 + dx * t;
                    let cy = y0 + dy * t;
                    let dist = ((fx - cx) * (fx - cx) + (fy - cy) * (fy - cy)).sqrt();
                    if dist <= radius_px {
                        let falloff = 1.0 - (dist / radius_px);
                        self.blend_px(px, py, rgb, alpha * falloff * falloff);
                    }
                }
            }
        }
    }

    fn render_frame(surface: &mut DibSurface, epoch: Instant, color_rgb: u32) {
        let w = surface.w;
        let h = surface.h;
        let buf = surface.pixels_mut();
        clear_border_band(buf, w, h);

        let base_rgb = [
            ((color_rgb >> 16) & 0xFF) as u8,
            ((color_rgb >> 8) & 0xFF) as u8,
            (color_rgb & 0xFF) as u8,
        ];

        let wf = (w - 4) as f32;
        let hf = (h - 4) as f32;
        let ox = 2.0f32;
        let oy = 2.0f32;
        let mut canvas = Canvas { buf, w, h };

        // Brilho base discreto nos 4 lados para indicar controle ativo.
        canvas.draw_segment((ox, oy), (ox + wf, oy), 2.5, base_rgb, 0.24);
        canvas.draw_segment((ox + wf, oy), (ox + wf, oy + hf), 2.5, base_rgb, 0.24);
        canvas.draw_segment((ox + wf, oy + hf), (ox, oy + hf), 2.5, base_rgb, 0.24);
        canvas.draw_segment((ox, oy + hf), (ox, oy), 2.5, base_rgb, 0.24);

        // Feixe animado idêntico ao `tab_beam::CARD_BEAM` (1.6 s por volta, cauda 0.28).
        let head = (epoch.elapsed().as_secs_f32() / 1.6).rem_euclid(1.0);
        let segments: usize = 36;
        let tail_span: f32 = 0.28;
        for i in 0..segments {
            let f0 = i as f32 / segments as f32;
            let f1 = (i + 1) as f32 / segments as f32;
            let t0 = head - tail_span * (1.0 - f0);
            let t1 = head - tail_span * (1.0 - f1);
            let (x0, y0) = perimeter_point(wf, hf, 8.0, t0);
            let (x1, y1) = perimeter_point(wf, hf, 8.0, t1);

            let alpha = (f1 * f1) * 0.95;
            let white_mix = if f1 > 0.82 { (f1 - 0.82) / 0.18 * 0.70 } else { 0.0 };
            let rgb = [
                ((base_rgb[0] as f32) + (255.0 - base_rgb[0] as f32) * white_mix) as u8,
                ((base_rgb[1] as f32) + (255.0 - base_rgb[1] as f32) * white_mix) as u8,
                ((base_rgb[2] as f32) + (255.0 - base_rgb[2] as f32) * white_mix) as u8,
            ];

            canvas.draw_segment((ox + x0, oy + y0), (ox + x1, oy + y1), 5.5, rgb, alpha);
        }
    }

    fn run_overlay_thread(rx: Receiver<Cmd>) {
        unsafe {
            let class_w = wide("LunaComputerBorderOverlay");
            let title_w = wide(OVERLAY_TITLE);
            let hinst = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst,
                lpszClassName: class_w.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);

            let w = GetSystemMetrics(SM_CXSCREEN).max(640);
            let h = GetSystemMetrics(SM_CYSCREEN).max(480);
            let ex_style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(
                ex_style,
                class_w.as_ptr(),
                title_w.as_ptr(),
                WS_POPUP,
                0,
                0,
                w,
                h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return;
            }
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);

            let Some(mut surface) = DibSurface::new(w, h) else {
                return;
            };

            let mut active = false;
            let mut color_rgb: u32 = 0x10A37F;
            let epoch = Instant::now();

            loop {
                if !active {
                    match rx.recv() {
                        Ok(Cmd::SetActive { active: a, color_rgb: c }) => {
                            active = a;
                            color_rgb = c;
                            if active {
                                SetWindowPos(
                                    hwnd,
                                    HWND_TOPMOST,
                                    0,
                                    0,
                                    0,
                                    0,
                                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                                );
                                ShowWindow(hwnd, SW_SHOWNA);
                            }
                        }
                        Ok(Cmd::Stop) | Err(_) => break,
                    }
                    continue;
                }

                while let Ok(cmd) = rx.try_recv() {
                    match cmd {
                        Cmd::SetActive { active: a, color_rgb: c } => {
                            active = a;
                            color_rgb = c;
                            if !active {
                                ShowWindow(hwnd, SW_HIDE);
                            }
                        }
                        Cmd::Stop => return,
                    }
                }
                if !active {
                    continue;
                }

                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                render_frame(&mut surface, epoch, color_rgb);
                let pt_dst = POINT { x: 0, y: 0 };
                let pt_src = POINT { x: 0, y: 0 };
                let sz = SIZE { cx: surface.w, cy: surface.h };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(
                    hwnd,
                    std::ptr::null_mut(),
                    &pt_dst,
                    &sz,
                    surface.hdc,
                    &pt_src,
                    0,
                    &blend,
                    ULW_ALPHA,
                );
                std::thread::sleep(Duration::from_millis(16));
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct OverlayController;
    impl OverlayController {
        pub fn new() -> Self {
            Self
        }
        pub fn set_active(&self, _active: bool, _color_rgb: u32) {}
    }
}

pub use imp::OverlayController;
