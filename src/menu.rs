//! Menú contextual de cristal (clic derecho en el dock).
//!
//! Ventana propia con filas: cabecera, opciones y separadores. Se cierra al hacer clic fuera,
//! con Esc o al elegir una opción, y avisa al dock con `WM_MENU_CMD` (wParam = id de la opción).

use std::cell::RefCell;

use windows::UI::Color;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1RenderTarget};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, PAINTSTRUCT};
use windows::Win32::Graphics::Imaging::IWICBitmapSource;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, w};

use crate::gfx::{self, Text, color, ink};
use crate::glasswin::{Comp, GlassWindow};

pub const WM_MENU_CMD: u32 = 0x8000 + 2; // WM_APP + 2

const CLASS: PCWSTR = w!("LiquidShellMenu");
const W: f32 = 264.0;
const W_APP: f32 = 320.0;
const PAD: f32 = 10.0;
const ROW: f32 = 34.0;
const RADIUS: f32 = 20.0;
/// Margen interior y esquinas de las tarjetas que agrupan opciones.
const CARD_PAD: f32 = 4.0;
const CARD_R: f32 = 13.0;

/// Botón de la fila de acciones (símbolo encima de su nombre).
#[derive(Clone, Debug)]
pub struct Accion {
    pub id: usize,
    pub label: String,
    pub glyph: char,
    pub danger: bool,
}

#[derive(Clone, Debug)]
pub enum Entry {
    Header(String),
    /// `glyph`: símbolo de Windows a la izquierda (chincheta, cerrar...).
    Item { id: usize, label: String, check: bool, danger: bool, glyph: Option<char> },
    /// La propia app: icono grande, nombre y cómo está. Clic abre una ventana nueva.
    App { id: usize, label: String, sub: String, icon: Option<IWICBitmapSource> },
    /// Acciones de la app, en una fila de botones.
    Acciones(Vec<Accion>),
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
const PIN_W: f32 = 32.0;

/// Algo que se puede pulsar: dónde está (lógicos) y qué manda.
#[derive(Clone, Debug)]
struct Zona {
    r: D2D_RECT_F,
    id: usize,
    /// Lleva chincheta a la derecha.
    pin: bool,
}

/// Sitio de cada cosa (lógicos): una caja por entrada, las tarjetas de fondo y las zonas pulsables.
#[derive(Default)]
struct Sitio {
    cajas: Vec<D2D_RECT_F>,
    tarjetas: Vec<D2D_RECT_F>,
    zonas: Vec<Zona>,
    alto: f32,
}

struct State {
    hwnd: HWND,
    owner: HWND,
    glass: GlassWindow,
    text: Text,
    entries: Vec<Entry>,
    sitio: Sitio,
    /// Zona bajo el ratón o elegida con las flechas.
    hover: Option<usize>,
    scale: f32,
    tracking: bool,
    /// El ratón está sobre la chincheta del elemento resaltado.
    pin_hover: bool,
}

thread_local! {
    static MENU: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn es_fila(e: &Entry) -> bool {
    matches!(e, Entry::Item { .. } | Entry::Jump { .. })
}

/// Reparte las entradas de arriba abajo. Las filas seguidas comparten tarjeta.
fn colocar(entries: &[Entry], w: f32) -> Sitio {
    let mut st = Sitio::default();
    let (l, r) = (PAD, w - PAD);
    let mut y = PAD;
    let mut tarjeta: Option<f32> = None;
    for (i, e) in entries.iter().enumerate() {
        let fila = es_fila(e);
        if !fila {
            if let Some(top) = tarjeta.take() {
                y += CARD_PAD;
                st.tarjetas.push(D2D_RECT_F { left: l, top, right: r, bottom: y });
            }
        } else if tarjeta.is_none() {
            tarjeta = Some(y);
            y += CARD_PAD;
        }
        let h = match e {
            Entry::App { .. } => 52.0,
            Entry::Acciones(_) => 62.0,
            Entry::Header(_) => 34.0,
            // Tras otra tarjeta necesita más aire que al principio.
            Entry::Section(_) => if i == 0 { 24.0 } else { 30.0 },
            Entry::Separator => 8.0,
            Entry::Item { .. } | Entry::Jump { .. } => ROW,
        };
        let margen = if fila { CARD_PAD } else { 0.0 };
        let caja = D2D_RECT_F { left: l + margen, top: y, right: r - margen, bottom: y + h };
        match e {
            Entry::App { id, .. } => st.zonas.push(Zona { r: D2D_RECT_F { bottom: y + h - 4.0, ..caja }, id: *id, pin: false }),
            Entry::Item { id, .. } => st.zonas.push(Zona { r: caja, id: *id, pin: false }),
            Entry::Jump { id, .. } => st.zonas.push(Zona { r: caja, id: *id, pin: true }),
            Entry::Acciones(v) => {
                let hueco = 6.0;
                let bw = (r - l - hueco * (v.len().max(1) - 1) as f32) / v.len().max(1) as f32;
                for (n, a) in v.iter().enumerate() {
                    let x = l + n as f32 * (bw + hueco);
                    st.zonas.push(Zona { r: D2D_RECT_F { left: x, top: y + 4.0, right: x + bw, bottom: y + h - 4.0 }, id: a.id, pin: false });
                }
            }
            _ => {}
        }
        st.cajas.push(caja);
        y += h;
    }
    if let Some(top) = tarjeta {
        y += CARD_PAD;
        st.tarjetas.push(D2D_RECT_F { left: l, top, right: r, bottom: y });
    }
    st.alto = y + PAD;
    st
}

/// Zona bajo un punto (píxeles de ventana) y si cae en su chincheta.
fn hit(st: &State, x: i32, y: i32) -> (Option<usize>, bool) {
    let (fx, fy) = (x as f32 / st.scale, y as f32 / st.scale);
    let z = st.sitio.zonas.iter().position(|z| fx >= z.r.left && fx < z.r.right && fy >= z.r.top && fy < z.r.bottom);
    (z, z.is_some_and(|i| st.sitio.zonas[i].pin && fx >= st.sitio.zonas[i].r.right - PIN_W))
}

fn draw(st: &mut State) {
    let (pw, ph) = st.glass.size();
    let Ok(dc) = st.glass.begin() else { return };
    let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
    let s = st.scale;
    let (fg, suave) = (ink(1.0), ink(0.55));
    let red: D2D1_COLOR_F = gfx::hex(if gfx::is_light() { 0xD70015 } else { 0xFF7B72 }, 1.0);
    let px = |r: &D2D_RECT_F| D2D_RECT_F { left: r.left * s, top: r.top * s, right: r.right * s, bottom: r.bottom * s };
    let redondo = |rect: D2D_RECT_F, radio: f32| D2D1_ROUNDED_RECT { rect, radiusX: radio * s, radiusY: radio * s };
    let encima = st.hover.and_then(|h| st.sitio.zonas.get(h)).map(|z| z.id);
    unsafe {
        rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
        gfx::liquid_glass(&rt, pw as f32, ph as f32, RADIUS * s, s);
        let Ok(brush) = rt.CreateSolidColorBrush(&fg, None) else { return };
        for t in &st.sitio.tarjetas {
            brush.SetColor(&ink(0.06));
            rt.FillRoundedRectangle(&redondo(px(t), CARD_R), &brush);
        }
        for (e, caja) in st.entries.iter().zip(&st.sitio.cajas) {
            let row = px(caja);
            let texto = |tx: &mut Text, t: &str, r: D2D_RECT_F, size: f32, peso: i32, c: &D2D1_COLOR_F| {
                brush.SetColor(c);
                if let Some(f) = tx.line(size * s, peso, DWRITE_TEXT_ALIGNMENT_LEADING) {
                    tx.draw(&rt, &f, t, r, &brush);
                }
            };
            let simbolo = |tx: &mut Text, g: char, r: D2D_RECT_F, size: f32, c: &D2D1_COLOR_F| {
                brush.SetColor(c);
                if let Some(f) = tx.icons(size * s) {
                    tx.draw(&rt, &f, &g.to_string(), r, &brush);
                }
            };
            let icono = D2D_RECT_F { left: row.left + 6.0 * s, right: row.left + 30.0 * s, ..row };
            match e {
                Entry::Separator => {}
                Entry::Header(t) => texto(&mut st.text, t, D2D_RECT_F { left: row.left + 8.0 * s, bottom: row.bottom - 4.0 * s, ..row }, 14.0, 700, &fg),
                Entry::Section(t) => texto(&mut st.text, t, D2D_RECT_F { left: row.left + 8.0 * s, top: row.bottom - 22.0 * s, ..row }, 11.0, 600, &suave),
                Entry::App { id, label, sub, icon } => {
                    if encima == Some(*id) {
                        brush.SetColor(&ink(0.12));
                        rt.FillRoundedRectangle(&redondo(D2D_RECT_F { bottom: row.bottom - 4.0 * s, ..row }, CARD_R), &brush);
                    }
                    if let Some(b) = icon.as_ref().and_then(|w| rt.CreateBitmapFromWicBitmap(w, None).ok()) {
                        let lado = (32.0 * s).round();
                        let (x, y) = ((row.left + 8.0 * s).round(), (row.top + 8.0 * s).round());
                        let r = D2D_RECT_F { left: x, top: y, right: x + lado, bottom: y + lado };
                        // Cúbica de calidad: el icono viene grande y se reduce sin dientes de sierra.
                        dc.DrawBitmap(&b, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                    }
                    let t = D2D_RECT_F { left: row.left + 50.0 * s, right: row.right - 8.0 * s, ..row };
                    texto(&mut st.text, label, D2D_RECT_F { top: row.top + 6.0 * s, bottom: row.top + 26.0 * s, ..t }, 14.0, 700, &fg);
                    texto(&mut st.text, sub, D2D_RECT_F { top: row.top + 25.0 * s, bottom: row.top + 42.0 * s, ..t }, 11.5, 500, &suave);
                }
                Entry::Acciones(v) => {
                    for a in v {
                        let Some(r) = st.sitio.zonas.iter().find(|z| z.id == a.id).map(|z| px(&z.r)) else { continue };
                        let sobre = encima == Some(a.id);
                        brush.SetColor(&if a.danger && sobre { gfx::hex(0xFF453A, 0.28) } else { ink(if sobre { 0.16 } else { 0.07 }) });
                        rt.FillRoundedRectangle(&redondo(r, CARD_R), &brush);
                        let c = if a.danger { &red } else { &fg };
                        simbolo(&mut st.text, a.glyph, D2D_RECT_F { top: r.top + 8.0 * s, bottom: r.top + 28.0 * s, ..r }, 15.0, c);
                        brush.SetColor(c);
                        if let Some(f) = st.text.line(11.0 * s, 600, DWRITE_TEXT_ALIGNMENT_CENTER) {
                            st.text.draw(&rt, &f, &a.label, D2D_RECT_F { left: r.left + 4.0 * s, top: r.top + 30.0 * s, right: r.right - 4.0 * s, bottom: r.top + 48.0 * s }, &brush);
                        }
                    }
                }
                Entry::Jump { id, label, pinned, glyph } => {
                    let hover = encima == Some(*id);
                    if hover {
                        brush.SetColor(&ink(0.12));
                        rt.FillRoundedRectangle(&redondo(row, CARD_R - CARD_PAD), &brush);
                    }
                    simbolo(&mut st.text, *glyph, icono, 14.0, &ink(0.75));
                    texto(&mut st.text, label, D2D_RECT_F { left: row.left + 36.0 * s, right: row.right - PIN_W * s, ..row }, 13.0, 500, &fg);
                    // Chincheta: siempre en los fijados; en los demás, solo al pasar por encima.
                    if *pinned || hover {
                        let pr = D2D_RECT_F { left: row.right - PIN_W * s, ..row };
                        if hover && st.pin_hover {
                            brush.SetColor(&ink(0.14));
                            let c = windows_numerics::Vector2 { X: (pr.left + pr.right) / 2.0, Y: (pr.top + pr.bottom) / 2.0 };
                            rt.FillEllipse(&windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE { point: c, radiusX: 12.0 * s, radiusY: 12.0 * s }, &brush);
                        }
                        let g = if *pinned && hover && st.pin_hover { '\u{E77A}' } else { '\u{E718}' };
                        simbolo(&mut st.text, g, pr, 12.0, &ink(if hover { 0.9 } else { 0.45 }));
                    }
                }
                Entry::Item { id, label, check, danger, glyph } => {
                    if encima == Some(*id) {
                        brush.SetColor(&if *danger { gfx::hex(0xFF453A, 0.22) } else { ink(0.12) });
                        rt.FillRoundedRectangle(&redondo(row, CARD_R - CARD_PAD), &brush);
                    }
                    let c = if *danger { &red } else { &fg };
                    if let Some(g) = glyph {
                        simbolo(&mut st.text, *g, icono, 14.0, if *danger { &red } else { &suave });
                    }
                    // Con símbolo, el texto se alinea con el de las listas de la app.
                    let x = if glyph.is_some() { 36.0 } else { 10.0 };
                    let fin = if *check { 24.0 } else { 8.0 };
                    texto(&mut st.text, label, D2D_RECT_F { left: row.left + x * s, right: row.right - fin * s, ..row }, 13.0, 500, c);
                    if *check {
                        // La ventana que tienes delante.
                        brush.SetColor(&gfx::acento_fino(1.0));
                        let c = windows_numerics::Vector2 { X: row.right - 14.0 * s, Y: (row.top + row.bottom) / 2.0 };
                        rt.FillEllipse(&windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE { point: c, radiusX: 3.0 * s, radiusY: 3.0 * s }, &brush);
                    }
                }
            }
        }
    }
}

/// Cierra el menú y manda la opción `i` al dock.
fn elegir(st: &State, i: usize, pin: bool) {
    let Some(z) = st.sitio.zonas.get(i) else { return };
    let id = if pin { z.id + JUMP_PIN } else { z.id };
    close(st);
    unsafe {
        let _ = PostMessageW(Some(st.owner), WM_MENU_CMD, WPARAM(id), LPARAM(0));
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
            WM_CLOSE => {
                close(st); // Alt+F4: Windows destruiría la ventana
                Some(LRESULT(0))
            }
            WM_KEYDOWN if wp.0 == 0x1B => {
                close(st);
                Some(LRESULT(0))
            }
            // Flechas e Intro, como en cualquier menú.
            WM_KEYDOWN if wp.0 == 0x26 || wp.0 == 0x28 => {
                let n = st.sitio.zonas.len();
                if n > 0 {
                    st.hover = Some(match (st.hover, wp.0 == 0x28) {
                        (Some(i), true) => (i + 1) % n,
                        (Some(i), false) => (i + n - 1) % n,
                        (None, true) => 0,
                        (None, false) => n - 1,
                    });
                    st.pin_hover = false;
                    draw(st);
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN if wp.0 == 0x0D => {
                if let Some(i) = st.hover {
                    elegir(st, i, false);
                }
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
                let (h, ph) = hit(st, x, y);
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
                if let (Some(i), pin) = hit(st, x, y) {
                    elegir(st, i, pin);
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
        let st = State { hwnd, owner, glass, text: Text::new()?, entries: Vec::new(), sitio: Sitio::default(), hover: None, scale: 1.0, tracking: false, pin_hover: false };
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
        // El de las apps, más ancho: caben los botones y los nombres de carpetas y proyectos.
        let ancho = if st.entries.iter().any(|e| matches!(e, Entry::App { .. })) { W_APP } else { W };
        st.sitio = colocar(&st.entries, ancho);
        let w = (ancho * scale).round() as i32;
        let h = (st.sitio.alto * scale).round() as i32;
        let x = crate::gfx::acotar(cx - w / 2, mon_left + 8, mon_right - w - 8);
        // Se abre hacia arriba, salvo que no quepa (un widget en lo alto de la pantalla).
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = unsafe { GetMonitorInfoW(MonitorFromPoint(POINT { x: cx, y: bottom }, MONITOR_DEFAULTTONEAREST), &mut mi) };
        let y = if bottom - h < mi.rcMonitor.top { bottom.min(mi.rcMonitor.bottom - h) } else { bottom - h };
        let _ = st.glass.resize(w, h, RADIUS * scale);
        st.tracking = false;
        draw(st);
        st.glass.aparecer();
        unsafe {
            let _ = SetWindowPos(st.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn las_filas_seguidas_comparten_tarjeta() {
        let fila = |id| Entry::Item { id, label: String::new(), check: false, danger: false, glyph: None };
        let botones = [1, 2, 3].map(|id| Accion { id, label: String::new(), glyph: ' ', danger: false }).to_vec();
        let e = [Entry::Header(String::new()), fila(10), fila(11), Entry::Separator, fila(12), Entry::Acciones(botones)];
        let st = colocar(&e, W);
        assert_eq!((st.cajas.len(), st.tarjetas.len(), st.zonas.len()), (6, 2, 6));
        // Nada se pisa ni se sale.
        assert!(st.cajas.windows(2).all(|c| c[1].top >= c[0].bottom));
        assert!(st.tarjetas[1].top >= st.tarjetas[0].bottom && st.alto > st.cajas[5].bottom);
        assert!(st.zonas[3..].windows(2).all(|z| z[1].r.left > z[0].r.right) && st.zonas[5].r.right <= W - PAD + 0.01);
    }
}
