//! Utilidades de dibujo: texto con DirectWrite y anillos de progreso con Direct2D.

use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_ELLIPSE, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1Factory, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT,
    DWRITE_TEXT_METRICS, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::core::{HSTRING, w};
use windows_numerics::Vector2;

pub fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

pub fn hex(rgb: u32, a: f32) -> D2D1_COLOR_F {
    color(
        ((rgb >> 16) & 0xFF) as f32 / 255.0,
        ((rgb >> 8) & 0xFF) as f32 / 255.0,
        (rgb & 0xFF) as f32 / 255.0,
        a,
    )
}

/// Verde < 50 %, amarillo < 80 %, rojo a partir de ahí.
pub fn level_color(pct: f32) -> D2D1_COLOR_F {
    if pct >= 80.0 {
        hex(0xFF6B6B, 1.0)
    } else if pct >= 50.0 {
        hex(0xF5C542, 1.0)
    } else {
        hex(0x5FD68A, 1.0)
    }
}

pub struct Text {
    dw: IDWriteFactory,
    formats: HashMap<(u32, i32, i32), IDWriteTextFormat>,
}

impl Text {
    pub fn new() -> windows::core::Result<Self> {
        Ok(Self { dw: unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? }, formats: HashMap::new() })
    }

    pub fn format(&mut self, size: f32, weight: i32, align: DWRITE_TEXT_ALIGNMENT) -> Option<IDWriteTextFormat> {
        let key = ((size * 10.0) as u32, weight, align.0);
        if let Some(f) = self.formats.get(&key) {
            return Some(f.clone());
        }
        let f = unsafe {
            self.dw
                .CreateTextFormat(
                    w!("Segoe UI Variable Display"),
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
        }
        self.formats.insert(key, f.clone());
        Some(f)
    }

    pub fn draw(&self, rt: &ID2D1RenderTarget, fmt: &IDWriteTextFormat, text: &str, rect: D2D_RECT_F, brush: &ID2D1SolidColorBrush) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            rt.DrawText(&wide, fmt, &rect, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Tamaño que ocupa un texto (multilínea) con un ancho máximo.
    pub fn measure(&self, fmt: &IDWriteTextFormat, text: &str, max_w: f32) -> (f32, f32) {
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

#[allow(dead_code)]
pub fn hs(s: &str) -> HSTRING {
    HSTRING::from(s)
}
