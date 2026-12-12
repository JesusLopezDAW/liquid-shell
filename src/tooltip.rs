//! Ventanita de cristal con texto que aparece encima del elemento bajo el ratón.

use windows::UI::Color;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, w};

use crate::gfx::{self, Text, color};
use crate::glasswin::{Comp, GlassWindow};

const CLASS: PCWSTR = w!("LiquidShellTip");
const FONT: f32 = 13.0;
const PAD_X: f32 = 13.0;
const PAD_Y: f32 = 9.0;
const RADIUS: f32 = 12.0;

pub struct Tooltip {
    pub hwnd: HWND,
    glass: GlassWindow,
    visible: bool,
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_NCHITTEST => LRESULT(-1), // HTTRANSPARENT: el ratón la atraviesa
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

impl Tooltip {
    pub fn new(owner: HWND, comp: &Comp) -> windows::core::Result<Self> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc_),
                hInstance: hinst.into(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP,
                CLASS,
                w!(""),
                WS_POPUP,
                0,
                0,
                10,
                10,
                Some(owner),
                None,
                Some(hinst.into()),
                None,
            )?;
            let glass = GlassWindow::new(comp, hwnd, Color { A: 185, R: 22, G: 22, B: 26 })?;
            Ok(Self { hwnd, glass, visible: false })
        }
    }

    /// Muestra `text` centrado horizontalmente en `cx` y con su borde inferior en `bottom` (pantalla).
    pub fn show(&mut self, _comp: &Comp, txt: &mut Text, text: &str, cx: i32, bottom: i32, scale: f32) {
        let Some(fmt) = txt.format(FONT * scale, 500, DWRITE_TEXT_ALIGNMENT_LEADING) else { return };
        let (tw, th) = txt.measure(&fmt, text, 420.0 * scale);
        let w = (tw + PAD_X * 2.0 * scale).ceil() as i32;
        let h = (th + PAD_Y * 2.0 * scale).ceil() as i32;
        let x = cx - w / 2;
        let y = bottom - h;
        let _ = self.glass.resize(w, h, RADIUS * scale);
        if let Ok(dc) = self.glass.begin() {
            if let Ok(rt) = dc.cast::<ID2D1RenderTarget>() {
                unsafe {
                    rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
                    gfx::liquid_glass(&rt, w as f32, h as f32, RADIUS * scale, scale);
                    if let Ok(brush) = rt.CreateSolidColorBrush(&color(0.97, 0.97, 0.98, 1.0), None) {
                        let r = D2D_RECT_F {
                            left: PAD_X * scale,
                            top: PAD_Y * scale,
                            right: w as f32 - PAD_X * scale,
                            bottom: h as f32 - PAD_Y * scale,
                        };
                        txt.draw(&rt, &fmt, text, r, &brush);
                    }
                }
            }
            let _ = self.glass.end();
        }
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.visible = true;
    }

    /// Variante con barras de uso: (nombre, %, texto a la derecha). Color según lo usado.
    pub fn show_bars(&mut self, txt: &mut Text, rows: &[(String, u32, String)], cx: i32, bottom: i32, scale: f32) {
        use windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT;
        use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_TRAILING;
        let s = scale;
        let width = 250.0;
        let row_h = 38.0;
        let w = (width * s).ceil() as i32;
        let h = ((PAD_Y * 2.0 + 2.0 + rows.len() as f32 * row_h - 8.0) * s).ceil() as i32;
        let _ = self.glass.resize(w, h, RADIUS * s);
        if let Ok(dc) = self.glass.begin() {
            if let Ok(rt) = dc.cast::<ID2D1RenderTarget>() {
                unsafe {
                    rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
                    gfx::liquid_glass(&rt, w as f32, h as f32, RADIUS * s, s);
                    if let Ok(brush) = rt.CreateSolidColorBrush(&color(0.97, 0.97, 0.98, 1.0), None) {
                        let (l, r) = (PAD_X * s, w as f32 - PAD_X * s);
                        let mut y = (PAD_Y + 1.0) * s;
                        for (name, pct, right) in rows {
                            let c = gfx::level_color(*pct as f32);
                            let line = D2D_RECT_F { left: l, top: y, right: r, bottom: y + 18.0 * s };
                            if let Some(f) = txt.format(12.5 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING) {
                                brush.SetColor(&color(0.97, 0.97, 0.98, 1.0));
                                txt.draw(&rt, &f, &format!("{name}  {pct} %"), line, &brush);
                            }
                            if let Some(f) = txt.format(11.0 * s, 500, DWRITE_TEXT_ALIGNMENT_TRAILING) {
                                brush.SetColor(&color(0.97, 0.97, 0.98, 0.60));
                                txt.draw(&rt, &f, right, line, &brush);
                            }
                            let track = D2D_RECT_F { left: l, top: y + 22.0 * s, right: r, bottom: y + 28.0 * s };
                            brush.SetColor(&color(1.0, 1.0, 1.0, 0.14));
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: 3.0 * s, radiusY: 3.0 * s }, &brush);
                            let fill = (r - l) * (*pct).min(100) as f32 / 100.0;
                            brush.SetColor(&c);
                            rt.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT { rect: D2D_RECT_F { right: l + fill.max(6.0 * s), ..track }, radiusX: 3.0 * s, radiusY: 3.0 * s },
                                &brush,
                            );
                            y += row_h * s;
                        }
                    }
                }
            }
            let _ = self.glass.end();
        }
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), cx - w / 2, bottom - h, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.visible = true;
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }
}
