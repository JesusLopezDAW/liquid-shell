//! Menú contextual de cristal (clic derecho en el dock).
//!
//! Ventana propia con filas: cabecera, opciones y separadores. Se cierra al hacer clic fuera,
//! con Esc o al elegir una opción, y avisa al dock con `WM_MENU_CMD` (wParam = id de la opción).

use std::cell::RefCell;

use windows::UI::Color;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1RenderTarget};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_LEADING;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::Graphics::Imaging::IWICBitmapSource;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, w};

use crate::gfx::{self, Text, color, ink};
use crate::glasswin::{Comp, GlassWindow};

pub const WM_MENU_CMD: u32 = 0x8000 + 2; // WM_APP + 2

const CLASS: PCWSTR = w!("LiquidShellMenu");
const W: f32 = 248.0;
const PAD: f32 = 6.0;
const ROW: f32 = 30.0;
const HEAD: f32 = 34.0;
const SEP: f32 = 9.0;
const RADIUS: f32 = 14.0;

#[derive(Clone, Debug)]
pub enum Entry {
    Header(String),
    /// `glyph`: símbolo de Windows a la izquierda (chincheta, cerrar...).
    Item { id: usize, label: String, check: bool, danger: bool, glyph: Option<char> },
    /// La propia app, con su icono de verdad: clic abre una ventana nueva.
    App { id: usize, label: String, icon: Option<IWICBitmapSource> },
    Separator,
    /// Título pequeño de una sección (Fijados, Recientes…).
    Section(String),
    /// Elemento de la lista de accesos: clic lo abre; la chincheta de la derecha lo fija o lo quita
    /// (envía `id + JUMP_PIN`).
    Jump { id: usize, label: String, pinned: bool, glyph: char },
}

/// Se suma al id de un elemento de la lista de accesos cuando se pulsa su chincheta.
pub const JUMP_PIN: usize = 1000;
/// Ancho de la zona de la chincheta (lógicos).
const PIN_W: f32 = 30.0;

struct State {
    hwnd: HWND,
    owner: HWND,
    glass: GlassWindow,
    text: Text,
    entries: Vec<Entry>,
    hover: Option<usize>,
    scale: f32,
    tracking: bool,
    /// El ratón está sobre la chincheta del elemento resaltado.
    pin_hover: bool,
}

thread_local! {
    static MENU: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn entry_h(e: &Entry) -> f32 {
    match e {
        Entry::Header(_) => HEAD,
        Entry::Item { .. } | Entry::App { .. } | Entry::Jump { .. } => ROW,
        Entry::Section(_) => 24.0,
        Entry::Separator => SEP,
    }
}

fn height(entries: &[Entry]) -> f32 {
    PAD * 2.0 + entries.iter().map(entry_h).sum::<f32>()
}

/// Índice de la opción bajo una Y (píxeles de ventana).
fn hit(st: &State, y: i32) -> Option<usize> {
    let mut top = PAD;
    let fy = y as f32 / st.scale;
    for (i, e) in st.entries.iter().enumerate() {
        let h = entry_h(e);
        if fy >= top && fy < top + h {
            return matches!(e, Entry::Item { .. } | Entry::App { .. } | Entry::Jump { .. }).then_some(i);
        }
        top += h;
    }
    None
}

/// ¿La X (píxeles de ventana) cae en la chincheta?
fn on_pin(st: &State, x: i32) -> bool {
    let (w, _) = st.glass.size();
    (x as f32) >= w as f32 - (PAD + PIN_W) * st.scale
}

fn draw(st: &mut State) {
    let (pw, ph) = st.glass.size();
    let Ok(dc) = st.glass.begin() else { return };
    let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
    let s = st.scale;
    let fg = ink(1.0);
    let red: D2D1_COLOR_F = gfx::hex(0xFF8A80, 1.0);
    unsafe {
        rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
        gfx::liquid_glass(&rt, pw as f32, ph as f32, RADIUS * s, s);
        let Ok(brush) = rt.CreateSolidColorBrush(&fg, None) else { return };
        let mut top = PAD;
        for (i, e) in st.entries.iter().enumerate() {
            let h = entry_h(e);
            let row = D2D_RECT_F { left: PAD * s, top: top * s, right: pw as f32 - PAD * s, bottom: (top + h) * s };
            match e {
                Entry::Header(t) => {
                    brush.SetColor(&fg);
                    if let Some(f) = st.text.format(13.5 * s, 700, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        st.text.draw(&rt, &f, t, D2D_RECT_F { left: row.left + 10.0 * s, ..row }, &brush);
                    }
                }
                Entry::Separator => {
                    brush.SetColor(&ink(0.12));
                    let y = ((top + h / 2.0) * s).round() + 0.5;
                    rt.DrawLine(
                        windows_numerics::Vector2 { X: row.left + 8.0 * s, Y: y },
                        windows_numerics::Vector2 { X: row.right - 8.0 * s, Y: y },
                        &brush,
                        1.0,
                        None,
                    );
                }
                Entry::Section(t) => {
                    brush.SetColor(&ink(0.50));
                    if let Some(f) = st.text.format(11.0 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        st.text.draw(&rt, &f, t, D2D_RECT_F { left: row.left + 10.0 * s, top: row.top + 4.0 * s, ..row }, &brush);
                    }
                }
                Entry::Jump { label, pinned, glyph, .. } => {
                    let hover = st.hover == Some(i);
                    if hover {
                        brush.SetColor(&ink(0.13));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row, radiusX: 8.0 * s, radiusY: 8.0 * s }, &brush);
                    }
                    brush.SetColor(&ink(0.75));
                    if let Some(f) = st.text.icons(13.0 * s) {
                        st.text.draw(&rt, &f, &glyph.to_string(), D2D_RECT_F { left: row.left + 4.0 * s, right: row.left + 26.0 * s, ..row }, &brush);
                    }
                    brush.SetColor(&fg);
                    if let Some(f) = st.text.line(13.0 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        st.text.draw(&rt, &f, label, D2D_RECT_F { left: row.left + 30.0 * s, right: row.right - PIN_W * s, ..row }, &brush);
                    }
                    // Chincheta: siempre en los fijados; en los demás, solo al pasar por encima.
                    if *pinned || hover {
                        let pr = D2D_RECT_F { left: row.right - PIN_W * s, ..row };
                        if hover && st.pin_hover {
                            brush.SetColor(&ink(0.14));
                            let c = windows_numerics::Vector2 { X: (pr.left + pr.right) / 2.0, Y: (pr.top + pr.bottom) / 2.0 };
                            rt.FillEllipse(&windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE { point: c, radiusX: 12.0 * s, radiusY: 12.0 * s }, &brush);
                        }
                        brush.SetColor(&ink(if hover { 0.9 } else { 0.45 }));
                        let g = if *pinned && hover && st.pin_hover { '\u{E77A}' } else { '\u{E718}' };
                        if let Some(f) = st.text.icons(12.0 * s) {
                            st.text.draw(&rt, &f, &g.to_string(), pr, &brush);
                        }
                    }
                }
                Entry::App { label, icon, .. } => {
                    if st.hover == Some(i) {
                        brush.SetColor(&ink(0.13));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row, radiusX: 8.0 * s, radiusY: 8.0 * s }, &brush);
                    }
                    if let Some(b) = icon.as_ref().and_then(|w| rt.CreateBitmapFromWicBitmap(w, None).ok()) {
                        let lado = (16.0 * s).round();
                        let (x, y) = ((row.left + 7.0 * s).round(), ((row.top + row.bottom - lado) / 2.0).round());
                        let r = D2D_RECT_F { left: x, top: y, right: x + lado, bottom: y + lado };
                        // Cúbica de calidad: el icono viene grande y se reduce sin dientes de sierra.
                        dc.DrawBitmap(&b, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                    }
                    brush.SetColor(&fg);
                    if let Some(f) = st.text.line(13.0 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        st.text.draw(&rt, &f, label, D2D_RECT_F { left: row.left + 30.0 * s, right: row.right - 8.0 * s, ..row }, &brush);
                    }
                }
                Entry::Item { label, check, danger, glyph, .. } => {
                    if st.hover == Some(i) {
                        brush.SetColor(&ink(0.13));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row, radiusX: 8.0 * s, radiusY: 8.0 * s }, &brush);
                    }
                    brush.SetColor(if *danger { &red } else { &fg });
                    if let (Some(g), Some(f)) = (glyph, st.text.icons(13.0 * s)) {
                        st.text.draw(&rt, &f, &g.to_string(), D2D_RECT_F { left: row.left + 4.0 * s, right: row.left + 26.0 * s, ..row }, &brush);
                    }
                    // Con símbolo, el texto se alinea con el de las listas de la app.
                    let x = if glyph.is_some() { 30.0 } else { 26.0 };
                    if let Some(f) = st.text.line(13.0 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        st.text.draw(&rt, &f, label, D2D_RECT_F { left: row.left + x * s, right: row.right - 8.0 * s, ..row }, &brush);
                    }
                    if *check {
                        brush.SetColor(&fg);
                        rt.FillEllipse(
                            &windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                                point: windows_numerics::Vector2 { X: row.left + 14.0 * s, Y: (row.top + row.bottom) / 2.0 },
                                radiusX: 3.0 * s,
                                radiusY: 3.0 * s,
                            },
                            &brush,
                        );
                    }
                }
            }
            top += h;
        }
    }
}

fn close(st: &State) {
    unsafe {
        let _ = ShowWindow(st.hwnd, SW_HIDE);
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
    let x = (lp.0 & 0xFFFF) as i16 as i32;
    let handled = MENU.with(|m| {
        let Ok(mut g) = m.try_borrow_mut() else { return None };
        let st = g.as_mut()?;
        match msg {
            WM_ACTIVATE if (wp.0 & 0xFFFF) == 0 => {
                close(st);
                Some(LRESULT(0))
            }
            // Impr Pant con una ventana de liquid-shell delante: como liquid-shell es administrador, el atajo de
            // Windows no la ve; se abre la captura desde aquí.
            WM_KEYUP | WM_SYSKEYUP if wp.0 == 0x2C => {
                crate::apps::launch("ms-screenclip:");
                Some(LRESULT(0))
            }
            WM_KEYDOWN if wp.0 == 0x1B => {
                close(st);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                if !st.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    st.tracking = true;
                }
                let h = hit(st, y);
                let ph = on_pin(st, x);
                if h != st.hover || ph != st.pin_hover {
                    st.hover = h;
                    st.pin_hover = ph;
                    draw(st);
                }
                Some(LRESULT(0))
            }
            0x02A3 /* WM_MOUSELEAVE */ => {
                st.tracking = false;
                st.hover = None;
                draw(st);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if let Some(i) = hit(st, y) {
                    let cmd = match st.entries[i] {
                        Entry::Item { id, .. } | Entry::App { id, .. } => Some(id),
                        Entry::Jump { id, .. } => Some(if on_pin(st, x) { id + JUMP_PIN } else { id }),
                        _ => None,
                    };
                    if let Some(id) = cmd {
                        close(st);
                        unsafe {
                            let _ = PostMessageW(Some(st.owner), WM_MENU_CMD, WPARAM(id), LPARAM(0));
                        }
                    }
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    });
    if let Some(r) = handled {
        return r;
    }
    unsafe {
        if msg == WM_PAINT {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

pub fn init(comp: &Comp, owner: HWND) -> windows::core::Result<()> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc_),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("liquid-shell"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        let glass = GlassWindow::new(comp, hwnd, Color { A: 195, R: 20, G: 20, B: 24 })?;
        let st = State { hwnd, owner, glass, text: Text::new()?, entries: Vec::new(), hover: None, scale: 1.0, tracking: false, pin_hover: false };
        MENU.with(|m| *m.borrow_mut() = Some(st));
        Ok(())
    }
}

/// Abre el menú con su borde inferior centrado en (`cx`, `bottom`), en píxeles de pantalla.
pub fn show(entries: Vec<Entry>, cx: i32, bottom: i32, scale: f32, mon_left: i32, mon_right: i32) {
    MENU.with(|m| {
        let Ok(mut g) = m.try_borrow_mut() else { return };
        let Some(st) = g.as_mut() else { return };
        st.entries = entries;
        st.hover = None;
        st.scale = scale;
        // Con lista de accesos, más ancho para que quepan nombres de carpetas y proyectos.
        let wide = st.entries.iter().any(|e| matches!(e, Entry::Jump { .. }));
        let w = ((if wide { 320.0 } else { W }) * scale).round() as i32;
        let h = (height(&st.entries) * scale).round() as i32;
        let x = crate::gfx::acotar(cx - w / 2, mon_left + 8, mon_right - w - 8);
        let _ = st.glass.resize(w, h, RADIUS * scale);
        st.tracking = false;
        draw(st);
        unsafe {
            let _ = SetWindowPos(st.hwnd, Some(HWND_TOPMOST), x, bottom - h, w, h, SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(st.hwnd);
        }
    });
}

/// Cambia el velo del menú al tema actual.
pub fn apply_theme() {
    MENU.with(|m| {
        if let Ok(g) = m.try_borrow() {
            if let Some(st) = g.as_ref() {
                st.glass.apply_theme();
            }
        }
    });
}

/// ¿Está abierto el menú? (para no tapar con el texto emergente del dock)
pub fn visible() -> bool {
    MENU.with(|m| m.try_borrow().ok().and_then(|g| g.as_ref().map(|st| unsafe { IsWindowVisible(st.hwnd).as_bool() })).unwrap_or(false))
}
