//! Utilidades de dibujo: texto con DirectWrite y anillos de progreso con Direct2D.

use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::{D2D1_GRADIENT_STOP, D2D_RECT_F, D2D_SIZE_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, ID2D1LinearGradientBrush, D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_ELLIPSE, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1Factory, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::core::w;
use windows_numerics::Vector2;

pub fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

// ---------------------------------------------------------------------------------------------
// Tema: claro u oscuro. Los colores neutros (texto, tarjetas, rellenos al pasar el ratón) salen
// de `ink`/`paper`, así cambian de golpe; los de acento (verde, azul, naranja) se quedan.
// ---------------------------------------------------------------------------------------------

static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_light(on: bool) {
    LIGHT.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_light() -> bool {
    LIGHT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Color de "tinta": casi blanco sobre el cristal oscuro, casi negro sobre el claro.
pub fn ink(a: f32) -> D2D1_COLOR_F {
    if is_light() { color(0.07, 0.07, 0.09, a) } else { color(0.97, 0.97, 0.98, a) }
}

/// Lo contrario de `ink`: texto oscuro sobre un botón blanco (o claro sobre uno negro).
pub fn paper(a: f32) -> D2D1_COLOR_F {
    if is_light() { color(1.0, 1.0, 1.0, a) } else { color(0.07, 0.07, 0.09, a) }
}

/// Deja `v` entre `min` y `max`. Si no cabe (un panel más ancho que la pantalla), gana `min`:
/// `i32::clamp` se detiene con un fallo en ese caso y cerraba liquid-shell.
pub fn acotar(v: i32, min: i32, max: i32) -> i32 {
    v.min(max).max(min)
}

pub fn hex(rgb: u32, a: f32) -> D2D1_COLOR_F {
    color(
        ((rgb >> 16) & 0xFF) as f32 / 255.0,
        ((rgb >> 8) & 0xFF) as f32 / 255.0,
        (rgb & 0xFF) as f32 / 255.0,
        a,
    )
}

/// Colores de acento que se pueden elegir, como los de macOS. El primero es el de siempre.
pub const ACENTOS: [u32; 8] = [0x0A84FF, 0xA550F0, 0xFF375F, 0xFF453A, 0xFF9F0A, 0x28B463, 0x1FA8B8, 0x8E8E93];
static ACENTO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(ACENTOS[0]);

pub fn set_acento(rgb: u32) {
    ACENTO.store(rgb, std::sync::atomic::Ordering::Relaxed);
}

fn acento_rgb() -> u32 {
    ACENTO.load(std::sync::atomic::Ordering::Relaxed)
}

/// Color de acento: botones principales, lo elegido, el día de hoy…
pub fn acento(a: f32) -> D2D1_COLOR_F {
    hex(acento_rgb(), a)
}

/// El acento para líneas finas y textos: más claro sobre el cristal oscuro, más oscuro sobre el blanco.
pub fn acento_fino(a: f32) -> D2D1_COLOR_F {
    let (hacia, k) = if is_light() { (0x000000, 0.2) } else { (0xFFFFFF, 0.4) };
    hex(mezcla(acento_rgb(), hacia, k), a)
}

/// Texto o dibujo encima del acento: blanco, salvo en los claros (el naranja).
pub fn sobre_acento(a: f32) -> D2D1_COLOR_F {
    if claro(acento_rgb()) { color(0.07, 0.07, 0.09, a) } else { color(1.0, 1.0, 1.0, a) }
}

/// Verde de los interruptores; con un acento que no sea el azul, el elegido (como en macOS).
pub fn encendido() -> D2D1_COLOR_F {
    if acento_rgb() == ACENTOS[0] { hex(0x34C759, 1.0) } else { acento(1.0) }
}

/// Los dos tonos (arriba y abajo) de una losa con el acento, como el botón de inicio.
pub fn losa_acento() -> (D2D1_COLOR_F, D2D1_COLOR_F) {
    let c = acento_rgb();
    if c == ACENTOS[0] { (hex(0x4FC3FF, 1.0), hex(0x1257E0, 1.0)) } else { (hex(mezcla(c, 0xFFFFFF, 0.35), 1.0), hex(mezcla(c, 0x000000, 0.3), 1.0)) }
}

/// `a` con una parte `k` (0 a 1) de `b`.
fn mezcla(a: u32, b: u32, k: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |rgb, d| {
        let (x, y) = (((a >> d) & 0xFF) as f32, ((b >> d) & 0xFF) as f32);
        rgb | (((x + (y - x) * k).round() as u32) << d)
    })
}

/// ¿Se lee mejor con texto oscuro encima? (luminosidad percibida)
fn claro(rgb: u32) -> bool {
    let c = |d: u32| ((rgb >> d) & 0xFF) as f32 / 255.0;
    0.299 * c(16) + 0.587 * c(8) + 0.114 * c(0) > 0.64
}

/// Verde < 50 %, amarillo anaranjado < 80 %, rojo a partir de ahí. En modo claro, tonos más
/// oscuros para que se lean sobre el cristal blanco.
pub fn level_color(pct: f32) -> D2D1_COLOR_F {
    if !is_light() {
        return level_dark(pct);
    }
    if pct >= 80.0 {
        hex(0xD93A3A, 1.0)
    } else if pct >= 50.0 {
        hex(0xC86E00, 1.0)
    } else {
        hex(0x1E9E4A, 1.0)
    }
}

/// Colores de nivel sobre fondo oscuro (la isla es siempre negra).
pub fn level_dark(pct: f32) -> D2D1_COLOR_F {
    if pct >= 80.0 {
        hex(0xFF6B6B, 1.0)
    } else if pct >= 50.0 {
        hex(0xFFB347, 1.0)
    } else {
        hex(0x5FD68A, 1.0)
    }
}

pub struct Text {
    dw: IDWriteFactory,
    formats: HashMap<(u32, i32, i32, u8), IDWriteTextFormat>,
}

impl Text {
    pub fn new() -> windows::core::Result<Self> {
        Ok(Self { dw: unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? }, formats: HashMap::new() })
    }

    pub fn format(&mut self, size: f32, weight: i32, align: DWRITE_TEXT_ALIGNMENT) -> Option<IDWriteTextFormat> {
        self.format_ex(size, weight, align, 0)
    }

    /// Una sola línea, cortada con «…» si no cabe.
    pub fn line(&mut self, size: f32, weight: i32, align: DWRITE_TEXT_ALIGNMENT) -> Option<IDWriteTextFormat> {
        self.format_ex(size, weight, align, 1)
    }

    /// Fuente de iconos de Windows 11 (Segoe Fluent Icons), centrada.
    pub fn icons(&mut self, size: f32) -> Option<IDWriteTextFormat> {
        self.format_ex(size, 400, DWRITE_TEXT_ALIGNMENT_CENTER, 2)
    }

    fn format_ex(&mut self, size: f32, weight: i32, align: DWRITE_TEXT_ALIGNMENT, kind: u8) -> Option<IDWriteTextFormat> {
        let key = ((size * 10.0) as u32, weight, align.0, kind);
        if let Some(f) = self.formats.get(&key) {
            return Some(f.clone());
        }
        let f = unsafe {
            self.dw
                .CreateTextFormat(
                    if kind == 2 { w!("Segoe Fluent Icons") } else { w!("Segoe UI Variable Display") },
                    None,
                    DWRITE_FONT_WEIGHT(weight),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("es-es"),
                )
                .ok()?
        };
        unsafe {
            let _ = f.SetTextAlignment(align);
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if kind == 1 {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(&f) {
                    let _ = f.SetTrimming(&trim, &sign);
                }
            }
        }
        self.formats.insert(key, f.clone());
        Some(f)
    }

    /// Texto de liquid-shell, en el idioma elegido.
    pub fn draw(&self, rt: &ID2D1RenderTarget, fmt: &IDWriteTextFormat, text: &str, rect: D2D_RECT_F, brush: &ID2D1SolidColorBrush) {
        if crate::idioma::ingles() {
            return self.draw_tal_cual(rt, fmt, &crate::idioma::traducir(text), rect, brush);
        }
        self.draw_tal_cual(rt, fmt, text, rect, brush);
    }

    /// Texto que no es nuestro (canciones, carpetas, lo que escribe el usuario): no se traduce.
    pub fn draw_tal_cual(&self, rt: &ID2D1RenderTarget, fmt: &IDWriteTextFormat, text: &str, rect: D2D_RECT_F, brush: &ID2D1SolidColorBrush) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            rt.DrawText(&wide, fmt, &rect, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Tamaño que ocupa un texto (multilínea) con un ancho máximo.
    pub fn measure(&self, fmt: &IDWriteTextFormat, text: &str, max_w: f32) -> (f32, f32) {
        if crate::idioma::ingles() {
            return self.measure_tal_cual(fmt, &crate::idioma::traducir(text), max_w);
        }
        self.measure_tal_cual(fmt, text, max_w)
    }

    /// Lo que ocupa un texto dibujado con `draw_tal_cual`.
    pub fn measure_tal_cual(&self, fmt: &IDWriteTextFormat, text: &str, max_w: f32) -> (f32, f32) {
        unsafe {
            let wide: Vec<u16> = text.encode_utf16().collect();
            let Ok(layout) = self.dw.CreateTextLayout(&wide, fmt, max_w, 10_000.0) else { return (0.0, 0.0) };
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = layout.GetMetrics(&mut m);
            (m.widthIncludingTrailingWhitespace, m.height)
        }
    }
}

pub fn round_stroke(d2d: &ID2D1Factory) -> Option<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        ..Default::default()
    };
    unsafe { d2d.CreateStrokeStyle(&props, None).ok() }
}

/// Anillo de progreso: pista tenue + arco desde arriba en sentido horario.
#[allow(clippy::too_many_arguments)]
pub fn ring(
    d2d: &ID2D1Factory,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: Option<&ID2D1StrokeStyle>,
    c: Vector2,
    r: f32,
    width: f32,
    pct: f32,
    track: D2D1_COLOR_F,
    fill: D2D1_COLOR_F,
) {
    unsafe {
        brush.SetColor(&track);
        rt.DrawEllipse(&D2D1_ELLIPSE { point: c, radiusX: r, radiusY: r }, brush, width, None);
        let p = (pct / 100.0).clamp(0.0, 1.0);
        brush.SetColor(&fill);
        if p >= 0.999 {
            rt.DrawEllipse(&D2D1_ELLIPSE { point: c, radiusX: r, radiusY: r }, brush, width, None);
            return;
        }
        let p = p.max(0.02);
        let a0 = -std::f32::consts::FRAC_PI_2;
        let a1 = a0 + p * std::f32::consts::TAU;
        let start = Vector2 { X: c.X + r * a0.cos(), Y: c.Y + r * a0.sin() };
        let end = Vector2 { X: c.X + r * a1.cos(), Y: c.Y + r * a1.sin() };
        let Ok(geo) = d2d.CreatePathGeometry() else { return };
        let Ok(sink) = geo.Open() else { return };
        sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: end,
            size: D2D_SIZE_F { width: r, height: r },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if p > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sink.Close();
        rt.DrawGeometry(&geo, brush, width, stroke);
    }
}

// ---------------------------------------------------------------------------------------------
// Liquid Glass
// ---------------------------------------------------------------------------------------------

pub fn linear(rt: &ID2D1RenderTarget, a: Vector2, b: Vector2, stops: &[(f32, D2D1_COLOR_F)]) -> Option<ID2D1LinearGradientBrush> {
    let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, color)| D2D1_GRADIENT_STOP { position, color }).collect();
    unsafe {
        let coll = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
        rt.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: a, endPoint: b },
            None,
            &coll,
        )
        .ok()
    }
}

/// Cristal casi invisible de los widgets transparentes: un reflejo arriba y un canto de luz fino.
pub fn cristal_fino(rt: &ID2D1RenderTarget, w: f32, h: f32, radius: f32, s: f32) {
    let rr = |inset: f32| D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: inset, top: inset, right: w - inset, bottom: h - inset },
        radiusX: (radius - inset).max(0.0),
        radiusY: (radius - inset).max(0.0),
    };
    let blanco = |a: f32| color(1.0, 1.0, 1.0, a);
    let top = Vector2 { X: 0.0, Y: 0.0 };
    unsafe {
        if let Some(b) = linear(rt, top, Vector2 { X: 0.0, Y: h }, &[(0.0, blanco(0.16)), (0.5, blanco(0.05)), (1.0, blanco(0.08))]) {
            rt.FillRoundedRectangle(&rr(0.0), &b);
        }
        if let Some(b) = linear(rt, top, Vector2 { X: w * 0.6, Y: h * 1.2 }, &[(0.0, blanco(0.70)), (0.35, blanco(0.22)), (0.7, blanco(0.14)), (1.0, blanco(0.40))]) {
            rt.DrawRoundedRectangle(&rr(0.6 * s), &b, 1.2 * s, None);
        }
    }
}

/// Pinta el cuerpo de cristal líquido sobre el desenfoque de DWM:
/// cuerpo translúcido, brillo superior, sombra interior inferior y un borde de luz que es
/// intenso arriba a la izquierda y se apaga hacia abajo, como el canto de un vidrio grueso.
pub fn liquid_glass(rt: &ID2D1RenderTarget, w: f32, h: f32, radius: f32, s: f32) {
    let rr = |inset: f32, rad: f32| D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: inset, top: inset, right: w - inset, bottom: h - inset },
        radiusX: (rad - inset).max(0.0),
        radiusY: (rad - inset).max(0.0),
    };
    let top = Vector2 { X: 0.0, Y: 0.0 };
    let bottom = Vector2 { X: 0.0, Y: h };
    unsafe {
        // Cuerpo: un velo blanco muy suave, más denso arriba.
        if let Some(b) = linear(rt, top, bottom, &[(0.0, color(1.0, 1.0, 1.0, 0.13)), (0.5, color(1.0, 1.0, 1.0, 0.05)), (1.0, color(1.0, 1.0, 1.0, 0.03))]) {
            rt.FillRoundedRectangle(&rr(0.0, radius), &b);
        }
        // Brillo especular en la mitad superior.
        if let Some(b) = linear(rt, top, Vector2 { X: 0.0, Y: h * 0.55 }, &[(0.0, color(1.0, 1.0, 1.0, 0.16)), (1.0, color(1.0, 1.0, 1.0, 0.0))]) {
            let r = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: 2.0 * s, top: 1.5 * s, right: w - 2.0 * s, bottom: h * 0.55 },
                radiusX: radius - 2.0 * s,
                radiusY: radius - 2.0 * s,
            };
            rt.FillRoundedRectangle(&r, &b);
        }
        // Sombra interior abajo: da volumen.
        if let Some(b) = linear(rt, Vector2 { X: 0.0, Y: h * 0.6 }, bottom, &[(0.0, color(0.0, 0.0, 0.0, 0.0)), (1.0, color(0.0, 0.0, 0.0, 0.10))]) {
            rt.FillRoundedRectangle(&rr(0.0, radius), &b);
        }
        // Borde de luz en diagonal.
        let rim = [
            (0.0, color(1.0, 1.0, 1.0, 0.85)),
            (0.28, color(1.0, 1.0, 1.0, 0.30)),
            (0.62, color(1.0, 1.0, 1.0, 0.10)),
            (1.0, color(1.0, 1.0, 1.0, 0.42)),
        ];
        if let Some(b) = linear(rt, top, Vector2 { X: w * 0.35, Y: h * 1.6 }, &rim) {
            rt.DrawRoundedRectangle(&rr(0.75 * s, radius), &b, 1.4 * s, None);
        }
        // Segundo canto interior, muy tenue: el grosor del vidrio.
        if let Some(b) = linear(rt, top, bottom, &[(0.0, color(1.0, 1.0, 1.0, 0.14)), (1.0, color(1.0, 1.0, 1.0, 0.04))]) {
            rt.DrawRoundedRectangle(&rr(2.6 * s, radius), &b, 1.0 * s, None);
        }
    }
}
// ---------------------------------------------------------------------------------------------
// Muelles como los de SwiftUI (WWDC23 «Animate with springs»): duración y rebote.
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct Muelle {
    pub v: f32,
    pub o: f32,
    pub vel: f32,
    k: f32,
    c: f32,
    eps: f32,
}

impl Muelle {
    /// Masa 1, rigidez (2π/d)², amortiguación 4π(1−rebote)/d.
    pub fn apple(v: f32, d: f32, rebote: f32, eps: f32) -> Self {
        let k = (std::f32::consts::TAU / d).powi(2);
        let c = 4.0 * std::f32::consts::PI * (1.0 - rebote) / d;
        Self { v, o: v, vel: 0.0, k, c, eps }
    }

    pub fn quieto(&self) -> bool {
        self.vel == 0.0 && self.v == self.o
    }

    /// Avanza `dt` segundos en pasos de 1/120 s como mucho (estable con cualquier fps).
    pub fn paso(&mut self, dt: f32) -> bool {
        if self.quieto() {
            return false;
        }
        let n = ((dt * 120.0).ceil() as usize).clamp(1, 240);
        let h = dt / n as f32;
        for _ in 0..n {
            self.vel += ((self.o - self.v) * self.k - self.vel * self.c) * h;
            self.v += self.vel * h;
        }
        if self.vel.abs() < self.eps * 10.0 && (self.o - self.v).abs() < self.eps {
            self.v = self.o;
            self.vel = 0.0;
        }
        true
    }

    pub fn fijar(&mut self, v: f32) {
        self.v = v;
        self.o = v;
        self.vel = 0.0;
    }
}

/// Losa de color con aspecto de vidrio (como un icono de Mac): degradado, brillo arriba y canto de luz.
pub fn losa(rt: &ID2D1RenderTarget, r: D2D_RECT_F, radio: f32, s: f32, arriba: D2D1_COLOR_F, abajo: D2D1_COLOR_F) {
    let rr = |i: f32| D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: r.left + i, top: r.top + i, right: r.right - i, bottom: r.bottom - i },
        radiusX: radio - i,
        radiusY: radio - i,
    };
    let (a, b) = (Vector2 { X: r.left, Y: r.top }, Vector2 { X: r.left, Y: r.bottom });
    unsafe {
        if let Some(g) = linear(rt, a, b, &[(0.0, arriba), (1.0, abajo)]) {
            rt.FillRoundedRectangle(&rr(0.0), &g);
        }
        if let Some(g) = linear(rt, a, b, &[(0.0, color(1.0, 1.0, 1.0, 0.28)), (0.5, color(1.0, 1.0, 1.0, 0.0)), (1.0, color(1.0, 1.0, 1.0, 0.0))]) {
            rt.FillRoundedRectangle(&rr(0.0), &g);
        }
        if let Some(g) = linear(rt, a, b, &[(0.0, color(1.0, 1.0, 1.0, 0.70)), (0.5, color(1.0, 1.0, 1.0, 0.10)), (1.0, color(1.0, 1.0, 1.0, 0.25))]) {
            rt.DrawRoundedRectangle(&rr(0.5 * s), &g, 1.0 * s, None);
        }
    }
}

/// Burbuja de cristal líquido (píldora) en `r`: cuerpo translúcido, brillo arriba, canto de luz
/// y una sombra suave debajo. `alpha` la funde (0 = invisible).
pub fn glass_bubble(rt: &ID2D1RenderTarget, r: D2D_RECT_F, s: f32, alpha: f32) {
    if alpha <= 0.01 {
        return;
    }
    let h = r.bottom - r.top;
    let rad = h / 2.0;
    let rr = |inset: f32| D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: r.left + inset, top: r.top + inset, right: r.right - inset, bottom: r.bottom - inset },
        radiusX: (rad - inset).max(0.0),
        radiusY: (rad - inset).max(0.0),
    };
    let top = Vector2 { X: r.left, Y: r.top };
    let bottom = Vector2 { X: r.left, Y: r.bottom };
    let light = is_light();
    unsafe {
        // Sombra
        if let Ok(b) = rt.CreateSolidColorBrush(&color(0.0, 0.0, 0.0, (if light { 0.10 } else { 0.22 }) * alpha), None) {
            let mut sh = rr(0.0);
            sh.rect.top += 1.5 * s;
            sh.rect.bottom += 1.5 * s;
            rt.FillRoundedRectangle(&sh, &b);
        }
        // Cuerpo: en oscuro, vidrio blanco translúcido; en claro, casi blanco.
        let (a0, a1) = if light { (0.98, 0.86) } else { (0.30, 0.16) };
        if let Some(b) = linear(rt, top, bottom, &[(0.0, color(1.0, 1.0, 1.0, a0 * alpha)), (1.0, color(1.0, 1.0, 1.0, a1 * alpha))]) {
            rt.FillRoundedRectangle(&rr(0.0), &b);
        }
        // Brillo especular arriba
        let mid = Vector2 { X: r.left, Y: r.top + h * 0.55 };
        if let Some(b) = linear(rt, top, mid, &[(0.0, color(1.0, 1.0, 1.0, 0.22 * alpha)), (1.0, color(1.0, 1.0, 1.0, 0.0))]) {
            let hl = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: r.left + 2.0 * s, top: r.top + 1.0 * s, right: r.right - 2.0 * s, bottom: r.top + h * 0.55 },
                radiusX: (rad - 2.0 * s).max(0.0),
                radiusY: (rad - 2.0 * s).max(0.0),
            };
            rt.FillRoundedRectangle(&hl, &b);
        }
        // Canto de luz: intenso arriba, se apaga y vuelve un poco abajo (vidrio grueso).
        let rim = [
            (0.0, color(1.0, 1.0, 1.0, 0.85 * alpha)),
            (0.45, color(1.0, 1.0, 1.0, 0.18 * alpha)),
            (1.0, color(1.0, 1.0, 1.0, 0.45 * alpha)),
        ];
        if let Some(b) = linear(rt, top, bottom, &rim) {
            rt.DrawRoundedRectangle(&rr(0.5 * s), &b, 1.0 * s, None);
        }
    }
}
