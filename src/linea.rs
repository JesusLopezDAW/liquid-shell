//! Línea de 1 píxel, casi transparente, en el borde de arriba de cada pantalla.
//!
//! Con la barra de Windows escondida, una ventana maximizada tapa la pantalla entera. Si no hay
//! nada encima, Windows puede dejar de componer esa pantalla y mandar la ventana directa al
//! monitor, y con algunos controladores de AMD el cursor se queda congelado allí: el ratón
//! funciona, pero no se ve moverse (github.com/GPUOpen-Drivers/AMD-Gfx-Drivers/issues/123). En la
//! pantalla con isla no pasaba, porque la isla siempre está encima; la línea hace lo mismo en todas.
//!
//! No recibe clics ni foco, y no se repinta: en reposo no gasta nada. Con un juego a pantalla
//! completa se esconde, como el resto de ventanas (ver `modo_juego` en `dock.rs`).

use std::cell::RefCell;

use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, LWA_ALPHA, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SetLayeredWindowAttributes, SetWindowPos, ShowWindow, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

/// Opacidad (de 255). Con 0, Windows la daría por invisible y no contaría.
const ALFA: u8 = 1;

thread_local! {
    static LINEAS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn proc_(
    h: HWND,
    m: u32,
    w: windows::Win32::Foundation::WPARAM,
    l: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

fn crear() -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let clase = w!("LiquidShellLinea");
        // Registrarla otra vez falla sin más: basta con la primera.
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc_),
            hInstance: hinst.into(),
            lpszClassName: clase,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        });
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let h = CreateWindowExW(ex, clase, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, Some(hinst.into()), None).ok()?;
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), ALFA, LWA_ALPHA);
        Some(h)
    }
}

/// Una línea por pantalla, en su sitio. Se llama al arrancar y cuando cambian las pantallas.
pub fn colocar(pantallas: &[RECT], ver: bool) {
    LINEAS.with_borrow_mut(|v| {
        while v.len() > pantallas.len() {
            if let Some(h) = v.pop() {
                let _ = unsafe { DestroyWindow(h) };
            }
        }
        while v.len() < pantallas.len() {
            let Some(h) = crear() else { break };
            v.push(h);
        }
        for (h, m) in v.iter().zip(pantallas) {
            let _ = unsafe { SetWindowPos(*h, Some(HWND_TOPMOST), m.left, m.top, m.right - m.left, 1, SWP_NOACTIVATE) };
        }
    });
    mostrar(ver);
}

pub fn mostrar(ver: bool) {
    LINEAS.with_borrow(|v| {
        for &h in v {
            let _ = unsafe { ShowWindow(h, if ver { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
        }
    });
}
