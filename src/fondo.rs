//! Cómo de claro es el fondo de escritorio en cada sitio. Los widgets transparentes lo necesitan para
//! escribir en blanco sobre un fondo oscuro y en negro sobre uno claro.
//!
//! Se mira en otro hilo (Windows puede tardar en contestar) y solo al poner los widgets o al cambiar
//! el fondo. De cada pantalla queda una rejilla de 384 bytes; la imagen se suelta.

use std::sync::Mutex;

use windows::Win32::Foundation::{GENERIC_READ, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat24bppBGR, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::UI::Shell::{DWPOS_STRETCH, DesktopWallpaper, IDesktopWallpaper};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, PCWSTR, PWSTR};

const COLS: usize = 24;
const FILAS: usize = 16;

struct Mapa {
    mon: RECT,
    /// De 0 (negro) a 255 (blanco), por filas.
    luz: [u8; COLS * FILAS],
}

static MAPAS: Mutex<Vec<Mapa>> = Mutex::new(Vec::new());

/// Vuelve a mirar el fondo y, al terminar, manda `msg` con `wp` a `dueno`.
pub fn mirar(dueno: HWND, msg: u32, wp: usize) {
    let dueno = dueno.0 as isize;
    std::thread::spawn(move || unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return;
        }
        let nuevos = leer();
        CoUninitialize();
        crate::sysinfo::soltar_montones();
        if let (Ok(n), Ok(mut m)) = (nuevos, MAPAS.lock()) {
            *m = n;
        }
        let _ = PostMessageW(Some(HWND(dueno as _)), msg, WPARAM(wp), LPARAM(0));
    });
}

/// Claridad media (0 a 1) del fondo detrás de `r`. Si no se sabe, la de un fondo más bien oscuro.
pub fn claridad(r: &RECT) -> f32 {
    let Ok(mapas) = MAPAS.lock() else { return 0.35 };
    let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let mapa = mapas.iter().find(|m| x >= m.mon.left && x < m.mon.right && y >= m.mon.top && y < m.mon.bottom);
    mapa.map_or(0.35, |m| media(m, r))
}

fn media(m: &Mapa, r: &RECT) -> f32 {
    let celda = |v: i32, desde: i32, hasta: i32, n: usize| ((v - desde).max(0) as usize * n / (hasta - desde).max(1) as usize).min(n - 1);
    let (c0, c1) = (celda(r.left, m.mon.left, m.mon.right, COLS), celda(r.right - 1, m.mon.left, m.mon.right, COLS));
    let (f0, f1) = (celda(r.top, m.mon.top, m.mon.bottom, FILAS), celda(r.bottom - 1, m.mon.top, m.mon.bottom, FILAS));
    let (mut suma, mut n) = (0u32, 0u32);
    for f in f0..=f1 {
        for c in c0..=c1 {
            suma += m.luz[f * COLS + c] as u32;
            n += 1;
        }
    }
    suma as f32 / n.max(1) as f32 / 255.0
}

fn gris(r: u8, g: u8, b: u8) -> u8 {
    ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000) as u8
}

/// Texto que Windows nos da en memoria suya.
unsafe fn texto(p: PWSTR) -> HSTRING {
    unsafe {
        let t = p.to_hstring();
        CoTaskMemFree(Some(p.0 as _));
        t
    }
}

unsafe fn leer() -> windows::core::Result<Vec<Mapa>> {
    unsafe {
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_LOCAL_SERVER)?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let color = dw.GetBackgroundColor().map(|c| c.0).unwrap_or(0);
        let liso = gris(color as u8, (color >> 8) as u8, (color >> 16) as u8);
        let estirado = dw.GetPosition().is_ok_and(|p| p == DWPOS_STRETCH);
        let mut mapas = Vec::new();
        for i in 0..dw.GetMonitorDevicePathCount()? {
            let id = texto(dw.GetMonitorDevicePathAt(i)?);
            // Las pantallas que estuvieron conectadas y ya no, dan error aquí.
            let Ok(mon) = dw.GetMonitorRECT(&id) else { continue };
            let luz = dw.GetWallpaper(&id).map(|p| texto(p)).ok().filter(|p| !p.is_empty()).and_then(|p| imagen(&wic, &p, &mon, estirado).ok());
            mapas.push(Mapa { mon, luz: luz.unwrap_or([liso; COLS * FILAS]) });
        }
        Ok(mapas)
    }
}

/// Rejilla de claridad de una imagen puesta como fondo de `mon`: llena la pantalla y lo que sobra se
/// recorta por igual a los dos lados, que es lo normal en Windows.
unsafe fn imagen(wic: &IWICImagingFactory, ruta: &HSTRING, mon: &RECT, estirado: bool) -> windows::core::Result<[u8; COLS * FILAS]> {
    unsafe {
        let dec = wic.CreateDecoderFromFilename(PCWSTR(ruta.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let (pw, ph) = if estirado { (COLS as u32, FILAS as u32) } else { medidas(w, h, (mon.right - mon.left) as u32, (mon.bottom - mon.top) as u32) };
        let esc = wic.CreateBitmapScaler()?;
        esc.Initialize(&frame, pw, ph, WICBitmapInterpolationModeFant)?;
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&esc, &GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let paso = (pw * 3).next_multiple_of(4);
        let mut px = vec![0u8; (paso * ph) as usize];
        conv.CopyPixels(std::ptr::null(), paso, &mut px)?;
        let (dx, dy) = ((pw as usize - COLS) / 2, (ph as usize - FILAS) / 2);
        Ok(std::array::from_fn(|i| {
            let p = (i / COLS + dy) * paso as usize + (i % COLS + dx) * 3;
            gris(px[p + 2], px[p + 1], px[p])
        }))
    }
}

/// A qué tamaño reducir la imagen para que, llenando la pantalla, a esta le toque la rejilla entera.
fn medidas(w: u32, h: u32, mw: u32, mh: u32) -> (u32, u32) {
    let (w, h, mw, mh) = (w.max(1) as f32, h.max(1) as f32, mw.max(1) as f32, mh.max(1) as f32);
    let k = (mw / w).max(mh / h);
    let limite = |v: f32, n: usize| (v.round() as u32).clamp(n as u32, 4096);
    (limite(w * k / mw * COLS as f32, COLS), limite(h * k / mh * FILAS as f32, FILAS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_imagen_llena_la_pantalla() {
        assert_eq!(medidas(3840, 2160, 1920, 1080), (24, 16));
        // Una más ancha que la pantalla se recorta por los lados; una vertical, por arriba y abajo.
        assert_eq!(medidas(3840, 1080, 1920, 1080), (48, 16));
        assert!(medidas(1080, 1920, 1920, 1080).1 > 16);
    }

    #[test]
    fn cada_sitio_con_su_claridad() {
        // Mitad izquierda negra y mitad derecha blanca, en una pantalla a la izquierda de la principal.
        let luz = std::array::from_fn(|i| if i % COLS < COLS / 2 { 0 } else { 255 });
        let m = Mapa { mon: RECT { left: -1920, top: 0, right: 0, bottom: 1080 }, luz };
        assert_eq!(media(&m, &RECT { left: -1900, top: 10, right: -1700, bottom: 200 }), 0.0);
        assert_eq!(media(&m, &RECT { left: -200, top: 10, right: 40, bottom: 1200 }), 1.0);
    }
}
