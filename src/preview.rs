//! Vista previa de las ventanas de una app (al pasar el ratón por un icono del dock con varias
//! ventanas): una tarjeta de cristal por ventana con su miniatura en vivo y su título.
//!
//! Las miniaturas son de DWM (`DwmRegisterThumbnail`): las compone Windows sin copiar píxeles,
//! así que no cuestan casi nada y se sueltan al esconder la vista previa. Mientras se ve, un
//! temporizador barato (150 ms) comprueba si el ratón sigue encima del icono o de la vista previa.

use std::cell::RefCell;

use windows::UI::Color;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1RenderTarget};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING};
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, w};
use windows_numerics::Vector2;

use crate::gfx::{self, Text, color, ink};
use crate::glasswin::{Comp, GlassWindow};

const CLASS: PCWSTR = w!("LiquidShellPreview");
const TIMER_WATCH: usize = 1;

// Medidas lógicas (rejilla de 4).
const PAD: f32 = 10.0;
const CARD_W: f32 = 220.0;
const THUMB_H: f32 = 124.0;
const CARD_PAD: f32 = 8.0;
const TITLE_H: f32 = 32.0;
const CARD_H: f32 = CARD_PAD + THUMB_H + TITLE_H;
const GAP: f32 = 8.0;
const RADIUS: f32 = 20.0;
const CARD_R: f32 = 14.0;

/// Una tarjeta: una ventana o un grupo de ajuste (varias ventanas lado a lado, como Windows).
struct Card {
    /// (ventana, miniatura de DWM, rectángulo en pantalla). La primera es la de la app.
    members: Vec<(HWND, isize, RECT)>,
    title: String,
    minimized: bool,
}

fn frame_rect(h: HWND) -> RECT {
    use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as _, size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    r
}

fn area(r: &RECT) -> i64 {
    ((r.right - r.left).max(0) as i64) * ((r.bottom - r.top).max(0) as i64)
}

fn overlap(a: &RECT, b: &RECT) -> i64 {
    let w = (a.right.min(b.right) - a.left.max(b.left)).max(0) as i64;
    let h = (a.bottom.min(b.bottom) - a.top.max(b.top)).max(0) as i64;
    w * h
}

/// Grupos de ajuste de Windows 11 (ventanas encajadas lado a lado). Windows no los publica, así
/// que se reconocen por la forma: varias ventanas visibles del mismo monitor, de las de más arriba,
/// que no se pisan y entre todas llenan el área de trabajo.
fn snap_groups() -> Vec<Vec<HWND>> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    let own = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
    // En orden Z (la de más arriba primero).
    let wins: Vec<HWND> = crate::apps::enum_app_windows(own).into_iter().map(|w| w.hwnd).filter(|h| unsafe { !IsIconic(*h).as_bool() && IsWindowVisible(*h).as_bool() }).collect();
    let mut groups: Vec<Vec<HWND>> = Vec::new();
    let mut used: Vec<HWND> = Vec::new();
    for &first in &wins {
        if used.contains(&first) {
            continue;
        }
        let mon = unsafe { MonitorFromWindow(first, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = GetMonitorInfoW(mon, &mut mi);
        }
        let work = mi.rcWork;
        let inside = |r: &RECT| r.left >= work.left - 8 && r.top >= work.top - 8 && r.right <= work.right + 8 && r.bottom <= work.bottom + 8;
        let fr = frame_rect(first);
        // Una maximizada ya llena la pantalla sola: no es un grupo.
        if !inside(&fr) || area(&fr) * 100 >= area(&work) * 95 {
            continue;
        }
        let mut members = vec![(first, fr)];
        let mut covered = area(&fr);
        for &h in &wins {
            if h == first || used.contains(&h) || unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) } != mon {
                continue;
            }
            let r = frame_rect(h);
            if !inside(&r) {
                continue;
            }
            // Si pisa a alguna de las de arriba, está detrás de ellas: no forma parte del mosaico.
            if members.iter().any(|(_, m)| overlap(m, &r) * 50 > area(&r).min(area(m))) {
                continue;
            }
            members.push((h, r));
            covered += area(&r);
            if covered * 100 >= area(&work) * 96 {
                break;
            }
        }
        if members.len() >= 2 && covered * 100 >= area(&work) * 96 {
            used.extend(members.iter().map(|(h, _)| *h));
            groups.push(members.into_iter().map(|(h, _)| h).collect());
        }
    }
    groups
}

/// ¿Alguna de estas ventanas está en un grupo de ajuste? (para enseñar la vista previa aunque la
/// app tenga una sola ventana).
pub fn any_grouped(wins: &[HWND]) -> bool {
    snap_groups().iter().any(|g| g.iter().any(|h| wins.contains(h)))
}

struct State {
    hwnd: HWND,
    glass: GlassWindow,
    text: Text,
    cards: Vec<Card>,
    hover: Option<usize>,
    hover_close: bool,
    scale: f32,
    /// Zona del icono del dock (pantalla): mientras el ratón esté aquí o encima, no se esconde.
    anchor: RECT,
    tracking: bool,
    outside: u8,
    /// Ventanas de la app del icono: la × de un grupo solo cierra estas, no las de otras apps.
    app_wins: Vec<HWND>,
}

thread_local! {
    static PREVIEW: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn card_rect(i: usize, s: f32) -> D2D_RECT_F {
    let left = (PAD + i as f32 * (CARD_W + GAP)) * s;
    D2D_RECT_F { left, top: PAD * s, right: left + CARD_W * s, bottom: (PAD + CARD_H) * s }
}

fn thumb_box(i: usize, s: f32) -> D2D_RECT_F {
    let c = card_rect(i, s);
    D2D_RECT_F { left: c.left + CARD_PAD * s, top: c.top + CARD_PAD * s, right: c.right - CARD_PAD * s, bottom: c.top + (CARD_PAD + THUMB_H) * s }
}

/// Encaja la miniatura en su hueco conservando la proporción de la ventana.
fn fit(src: SIZE, b: D2D_RECT_F) -> RECT {
    let (bw, bh) = (b.right - b.left, b.bottom - b.top);
    let (sw, sh) = (src.cx.max(1) as f32, src.cy.max(1) as f32);
    let k = (bw / sw).min(bh / sh);
    let (w, h) = (sw * k, sh * k);
    let l = b.left + (bw - w) / 2.0;
    let t = b.top + (bh - h) / 2.0;
    RECT { left: l.round() as i32, top: t.round() as i32, right: (l + w).round() as i32, bottom: (t + h).round() as i32 }
}

/// Quita el nombre de la app del final del título ("Nueva pestaña - Google Chrome"): ya se sabe
/// de qué app son, y así cabe lo que importa.
fn short_title(t: &str) -> String {
    for sep in [" - ", " — ", " – "] {
        if let Some(i) = t.rfind(sep) {
            let head = t[..i].trim();
            if !head.is_empty() {
                return head.to_string();
            }
        }
    }
    t.to_string()
}

fn unregister(c: &Card) {
    for (_, t, _) in &c.members {
        if *t != 0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(*t);
            }
        }
    }
}

fn release(st: &mut State) {
    for c in st.cards.drain(..) {
        unregister(&c);
    }
}

fn place_thumbs(st: &State) {
    let s = st.scale;
    for (i, c) in st.cards.iter().enumerate() {
        let tb = thumb_box(i, s);
        let set = |t: isize, dest: RECT| unsafe {
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: dest,
                opacity: 255,
                fVisible: true.into(),
                fSourceClientAreaOnly: false.into(),
                ..Default::default()
            };
            let _ = DwmUpdateThumbnailProperties(t, &props);
        };
        if c.members.len() == 1 {
            let t = c.members[0].1;
            if t != 0 {
                if let Ok(src) = unsafe { DwmQueryThumbnailSourceSize(t) } {
                    set(t, fit(src, tb));
                }
            }
            continue;
        }
        // Grupo: cada ventana en su sitio, a escala, dentro del hueco (como en la pantalla).
        let bb = c.members.iter().fold(c.members[0].2, |a, (_, _, r)| RECT { left: a.left.min(r.left), top: a.top.min(r.top), right: a.right.max(r.right), bottom: a.bottom.max(r.bottom) });
        let k = ((tb.right - tb.left) / (bb.right - bb.left).max(1) as f32).min((tb.bottom - tb.top) / (bb.bottom - bb.top).max(1) as f32);
        let ox = tb.left + ((tb.right - tb.left) - (bb.right - bb.left) as f32 * k) / 2.0;
        let oy = tb.top + ((tb.bottom - tb.top) - (bb.bottom - bb.top) as f32 * k) / 2.0;
        let g = 2.0 * s; // un hilo de separación entre ventanas
        for (_, t, r) in &c.members {
            if *t == 0 {
                continue;
            }
            let dest = D2D_RECT_F {
                left: ox + (r.left - bb.left) as f32 * k + g / 2.0,
                top: oy + (r.top - bb.top) as f32 * k + g / 2.0,
                right: ox + (r.right - bb.left) as f32 * k - g / 2.0,
                bottom: oy + (r.bottom - bb.top) as f32 * k - g / 2.0,
            };
            // La miniatura incluye el borde invisible de la ventana: se encaja en su rectángulo.
            if let Ok(src) = unsafe { DwmQueryThumbnailSourceSize(*t) } {
                set(*t, fit(src, dest));
            }
        }
    }
}

fn hit(st: &State, x: i32, y: i32) -> Option<usize> {
    let (fx, fy) = (x as f32, y as f32);
    (0..st.cards.len()).find(|&i| {
        let r = card_rect(i, st.scale);
        fx >= r.left && fx <= r.right && fy >= r.top && fy <= r.bottom
    })
}

fn draw(st: &mut State) {
    let (pw, ph) = st.glass.size();
    let Ok(dc) = st.glass.begin() else { return };
    let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
    let s = st.scale;
    unsafe {
        rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
        gfx::liquid_glass(&rt, pw as f32, ph as f32, RADIUS * s, s);
        let Ok(brush) = rt.CreateSolidColorBrush(&ink(1.0), None) else { return };
        for (i, c) in st.cards.iter().enumerate() {
            let cr = card_rect(i, s);
            let hover = st.hover == Some(i);
            // Cada ventana es una tarjeta de cristal; la de debajo del ratón se ilumina.
            brush.SetColor(&ink(if hover { 0.14 } else { 0.07 }));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: cr, radiusX: CARD_R * s, radiusY: CARD_R * s }, &brush);
            brush.SetColor(&color(1.0, 1.0, 1.0, if hover { 0.30 } else { 0.12 }));
            let edge = D2D_RECT_F { left: cr.left + 0.5, top: cr.top + 0.5, right: cr.right - 0.5, bottom: cr.bottom - 0.5 };
            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: edge, radiusX: CARD_R * s, radiusY: CARD_R * s }, &brush, 1.0, None);
            // Hueco de la miniatura (todas del mismo tamaño; la ventana se encaja dentro).
            let tb = thumb_box(i, s);
            brush.SetColor(&ink(0.05));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: tb, radiusX: 8.0 * s, radiusY: 8.0 * s }, &brush);
            if c.minimized || c.members.iter().all(|m| m.1 == 0) {
                brush.SetColor(&ink(0.55));
                if let Some(f) = st.text.format(11.5 * s, 500, DWRITE_TEXT_ALIGNMENT_CENTER) {
                    st.text.draw(&rt, &f, "Minimizada", tb, &brush);
                }
            }
            brush.SetColor(&ink(if hover { 1.0 } else { 0.82 }));
            let tr = D2D_RECT_F { left: cr.left + 12.0 * s, top: tb.bottom + 2.0 * s, right: cr.right - 36.0 * s, bottom: cr.bottom - 2.0 * s };
            if let Some(f) = st.text.line(12.0 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING) {
                st.text.draw_tal_cual(&rt, &f, &c.title, tr, &brush);
            }
            // × en todas las tarjetas (discreta; roja al pasar por encima).
            let r = title_close(i, s);
            let cc = Vector2 { X: (r.left + r.right) / 2.0, Y: (r.top + r.bottom) / 2.0 };
            let on_x = hover && st.hover_close;
            brush.SetColor(&if on_x { gfx::hex(0xFF5F57, 1.0) } else { ink(if hover { 0.16 } else { 0.09 }) });
            rt.FillEllipse(&D2D1_ELLIPSE { point: cc, radiusX: 10.0 * s, radiusY: 10.0 * s }, &brush);
            brush.SetColor(&if on_x { color(1.0, 1.0, 1.0, 1.0) } else { ink(if hover { 0.9 } else { 0.6 }) });
            if let Some(f) = st.text.icons(8.0 * s) {
                st.text.draw(&rt, &f, "\u{E711}", r, &brush);
            }
        }
    }
}

/// Botón de cerrar en la franja del título (a la derecha).
fn title_close(i: usize, s: f32) -> D2D_RECT_F {
    let cr = card_rect(i, s);
    let tb = thumb_box(i, s);
    let cy = (tb.bottom + cr.bottom) / 2.0 + 1.0 * s;
    let r = 10.0 * s;
    let cx = cr.right - 10.0 * s - r;
    D2D_RECT_F { left: cx - r, top: cy - r, right: cx + r, bottom: cy + r }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let x = (lp.0 & 0xFFFF) as i16 as i32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
    let handled = PREVIEW.with(|p| {
        let Ok(mut g) = p.try_borrow_mut() else { return None };
        let st = g.as_mut()?;
        match msg {
            WM_MOUSEACTIVATE => Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_MOUSEMOVE => {
                if !st.tracking {
                    let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    st.tracking = true;
                }
                let h = hit(st, x, y);
                let on_close = h.is_some_and(|i| {
                    let r = title_close(i, st.scale);
                    (x as f32) >= r.left && (x as f32) <= r.right && (y as f32) >= r.top && (y as f32) <= r.bottom
                });
                if h != st.hover || on_close != st.hover_close {
                    st.hover = h;
                    st.hover_close = on_close;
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
            WM_LBUTTONUP | WM_MBUTTONUP => {
                let h = hit(st, x, y);
                if let Some(i) = h {
                    let group: Vec<HWND> = st.cards[i].members.iter().map(|m| m.0).collect();
                    let r = title_close(i, st.scale);
                    let on_close = (x as f32) >= r.left && (x as f32) <= r.right && (y as f32) >= r.top && (y as f32) <= r.bottom;
                    if on_close || msg == WM_MBUTTONUP {
                        // Cerrar esa ventana: su tarjeta desaparece y el resto se recoloca.
                        for h in group.iter().filter(|h| st.app_wins.contains(h)) {
                            crate::apps::close(*h);
                        }
                        let c = st.cards.remove(i);
                        unregister(&c);
                        st.hover = None;
                        if st.cards.is_empty() {
                            hide_st(st);
                        } else {
                            relayout(st);
                        }
                    } else {
                        hide_st(st);
                        // Un grupo se trae entero (las demás primero; la de la app, encima).
                        for h in group.iter().rev() {
                            crate::apps::focus(*h);
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wp.0 == TIMER_WATCH => {
                let mut c = POINT::default();
                let mut wr = RECT::default();
                unsafe {
                    let _ = GetCursorPos(&mut c);
                    let _ = GetWindowRect(hwnd, &mut wr);
                }
                let inr = |r: &RECT, m: i32| c.x >= r.left - m && c.x <= r.right + m && c.y >= r.top - m && c.y <= r.bottom + m;
                // El hueco entre el icono y la vista previa también cuenta.
                let bridge = RECT { left: st.anchor.left.min(wr.left), top: wr.bottom, right: st.anchor.right.max(wr.right), bottom: st.anchor.top };
                if inr(&wr, 6) || inr(&st.anchor, 6) || inr(&bridge, 0) {
                    st.outside = 0;
                } else {
                    st.outside = st.outside.saturating_add(1);
                    if st.outside >= 2 {
                        hide_st(st);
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

fn size_of_cards(n: usize) -> (f32, f32) {
    let n = n.max(1) as f32;
    (PAD * 2.0 + n * CARD_W + (n - 1.0) * GAP, PAD * 2.0 + CARD_H)
}

fn relayout(st: &mut State) {
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.hwnd, &mut wr);
    }
    let (lw, lh) = size_of_cards(st.cards.len());
    let (w, h) = ((lw * st.scale).round() as i32, (lh * st.scale).round() as i32);
    let cx = (wr.left + wr.right) / 2;
    let _ = st.glass.resize(w, h, RADIUS * st.scale);
    unsafe {
        let _ = SetWindowPos(st.hwnd, Some(HWND_TOPMOST), cx - w / 2, wr.bottom - h, w, h, SWP_NOACTIVATE);
    }
    draw(st);
    place_thumbs(st);
}

fn hide_st(st: &mut State) {
    unsafe {
        let _ = KillTimer(Some(st.hwnd), TIMER_WATCH);
        let _ = ShowWindow(st.hwnd, SW_HIDE);
    }
    release(st);
    st.hover = None;
}

pub fn init(comp: &Comp) -> windows::core::Result<()> {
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
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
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
        let glass = GlassWindow::new(comp, hwnd, Color { A: 190, R: 20, G: 20, B: 24 })?;
        let st = State { hwnd, glass, text: Text::new()?, cards: Vec::new(), hover: None, hover_close: false, scale: 1.0, anchor: RECT::default(), tracking: false, outside: 0, app_wins: Vec::new() };
        PREVIEW.with(|p| *p.borrow_mut() = Some(st));
        Ok(())
    }
}

/// Muestra las ventanas `wins` con el borde inferior centrado en (`cx`, `bottom`). `anchor` es
/// la zona del icono (pantalla).
pub fn show(wins: &[HWND], cx: i32, bottom: i32, anchor: RECT, scale: f32, mon_left: i32, mon_right: i32) {
    PREVIEW.with(|p| {
        let Ok(mut g) = p.try_borrow_mut() else { return };
        let Some(st) = g.as_mut() else { return };
        release(st);
        st.scale = scale;
        st.anchor = anchor;
        st.hover = None;
        st.outside = 0;
        st.app_wins = wins.to_vec();
        st.glass.apply_theme();
        // Las que caben en el ancho del monitor.
        let max = (((mon_right - mon_left) as f32 / scale - PAD * 2.0 - 16.0) / (CARD_W + GAP)).floor().max(1.0) as usize;
        let groups = snap_groups();
        let mut done: Vec<HWND> = Vec::new();
        for &h in wins {
            if st.cards.len() >= max || done.contains(&h) {
                continue;
            }
            let minimized = unsafe { IsIconic(h).as_bool() };
            let name = |w: HWND| {
                let t = short_title(&crate::apps::window_title(w));
                if t.is_empty() { "Ventana".to_string() } else { t }
            };
            // Esta ventana y las de su grupo (si lo tiene), la de la app primero.
            let mut members = vec![h];
            if let Some(g) = groups.iter().find(|g| g.contains(&h)) {
                members.extend(g.iter().copied().filter(|w| *w != h));
            }
            done.extend(members.iter().copied());
            let title = if members.len() > 1 { format!("Grupo · {}", members.iter().map(|w| name(*w)).collect::<Vec<_>>().join(" · ")) } else { name(h) };
            let members = members
                .into_iter()
                .map(|w| {
                    let t = if minimized { 0 } else { unsafe { DwmRegisterThumbnail(st.hwnd, w).unwrap_or(0) } };
                    let mut r = RECT::default();
                    unsafe {
                        let _ = GetWindowRect(w, &mut r);
                    }
                    (w, t, r)
                })
                .collect();
            st.cards.push(Card { members, title, minimized });
        }
        let (lw, lh) = size_of_cards(st.cards.len());
        let (w, h) = ((lw * scale).round() as i32, (lh * scale).round() as i32);
        let x = gfx::acotar(cx - w / 2, mon_left + 8, mon_right - w - 8);
        let _ = st.glass.resize(w, h, RADIUS * scale);
        unsafe {
            let _ = SetWindowPos(st.hwnd, Some(HWND_TOPMOST), x, bottom - h, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            SetTimer(Some(st.hwnd), TIMER_WATCH, 150, None);
        }
        draw(st);
        place_thumbs(st);
    });
}

/// ¿Se están viendo las miniaturas? (el dock no se esconde mientras tanto)
pub fn visible() -> bool {
    PREVIEW.with(|p| p.try_borrow().ok().and_then(|g| g.as_ref().map(|st| unsafe { IsWindowVisible(st.hwnd).as_bool() })).unwrap_or(false))
}

pub fn hide() {
    PREVIEW.with(|p| {
        if let Ok(mut g) = p.try_borrow_mut() {
            if let Some(st) = g.as_mut() {
                if unsafe { IsWindowVisible(st.hwnd).as_bool() } {
                    hide_st(st);
                }
            }
        }
    });
}
