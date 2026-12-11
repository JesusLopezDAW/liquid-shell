//! Ventanita de cristal con texto que aparece encima del elemento bajo el ratón.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, ID2D1Factory,
    ID2D1HwndRenderTarget,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::gfx::{self, Text, color};

const CLASS: PCWSTR = w!("VidrioTip");
const FONT: f32 = 13.0;
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 8.0;

pub struct Tooltip {
    pub hwnd: HWND,
    rt: Option<ID2D1HwndRenderTarget>,
    text: String,
    visible: bool,
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_NCHITTEST => LRESULT(-1), // HTTRANSPARENT: el ratón la atraviesa
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                // Lo pinta el dock al mostrarla (ver `Tooltip::render`).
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
    pub fn new(owner: HWND) -> windows::core::Result<Self> {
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
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT,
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
            crate::glass::apply(hwnd, 0xB0_1E_1A_16);
            Ok(Self { hwnd, rt: None, text: String::new(), visible: false })
        }
    }

    /// Muestra `text` centrado horizontalmente en `cx` y con su borde inferior en `bottom` (pantalla).
    pub fn show(&mut self, d2d: &ID2D1Factory, txt: &mut Text, text: &str, cx: i32, bottom: i32, scale: f32) {
        let Some(fmt) = txt.format(FONT * scale, 500, DWRITE_TEXT_ALIGNMENT_LEADING) else { return };
        let (tw, th) = txt.measure(&fmt, text, 420.0 * scale);
        let w = (tw + PAD_X * 2.0 * scale).ceil() as i32;
        let h = (th + PAD_Y * 2.0 * scale).ceil() as i32;
        let x = cx - w / 2;
        let y = bottom - h;
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.visible = true;
        self.text = text.to_string();
        if let Some(rt) = &self.rt {
            let _ = unsafe { rt.Resize(&D2D_SIZE_U { width: w as u32, height: h as u32 }) };
        }
        self.render(d2d, txt, scale);
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    fn render(&mut self, d2d: &ID2D1Factory, txt: &mut Text, scale: f32) {
        unsafe {
            if self.rt.is_none() {
                let mut rc = RECT::default();
                let _ = GetClientRect(self.hwnd, &mut rc);
                let props = D2D1_RENDER_TARGET_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                };
                let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd: self.hwnd,
                    pixelSize: D2D_SIZE_U { width: rc.right.max(1) as u32, height: rc.bottom.max(1) as u32 },
                    presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                };
                self.rt = d2d.CreateHwndRenderTarget(&props, &hp).ok();
            }
            let Some(rt) = self.rt.clone() else { return };
            let Some(fmt) = txt.format(FONT * scale, 500, DWRITE_TEXT_ALIGNMENT_LEADING) else { return };
            let size = rt.GetSize();
            rt.BeginDraw();
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            if let Ok(brush) = rt.CreateSolidColorBrush(&color(0.96, 0.96, 0.97, 1.0), None) {
                let r = D2D_RECT_F {
                    left: PAD_X * scale,
                    top: PAD_Y * scale,
                    right: size.width - PAD_X * scale,
                    bottom: size.height - PAD_Y * scale,
                };
                txt.draw(&rt.cast().unwrap(), &fmt, &self.text, r, &brush);
            }
            if rt.EndDraw(None, None).is_err() {
                self.rt = None;
            }
        }
        let _ = gfx::color(0.0, 0.0, 0.0, 0.0);
    }
}

use windows::core::Interface;
