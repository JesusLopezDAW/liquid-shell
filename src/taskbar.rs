//! Ocultar y restaurar la barra de tareas nativa de Windows.
//!
//! Estrategia (estudiada en Seelen, reescrita aquí):
//! - Poner la barra en auto-ocultar con `ABM_SETSTATE` solo si hace falta (cambiarlo de más
//!   puede hacer que explorer la vuelva a mostrar o incluso se cuelgue).
//! - `ShowWindow(SW_HIDE)` en `Shell_TrayWnd` y `Shell_SecondaryTrayWnd`.
//! - Volver a ocultarla cuando explorer la enseña (evento SHOW), cuando explorer se reinicia
//!   (`TaskbarCreated`) o cambian los monitores.
//! - Al salir, devolver el estado original (auto-ocultar o no) y mostrarla.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, IsWindowVisible, SW_HIDE, SW_SHOWNORMAL, ShowWindowAsync,
};
use windows::core::w;

static HIDDEN: AtomicBool = AtomicBool::new(false);
/// Estado de auto-ocultar que tenía la barra antes de que liquid-shell la tocara.
static ORIGINAL_STATE: AtomicU32 = AtomicU32::new(u32::MAX);

fn taskbars() -> Vec<HWND> {
    let mut out = Vec::new();
    unsafe {
        // liquid-shell tiene su propia Shell_TrayWnd (bandeja): hay que coger la de explorer.
        if let Some(h) = crate::tray::explorer_tray() {
            out.push(h);
        }
        let mut after = HWND::default();
        while let Ok(h) = FindWindowExW(None, Some(after), w!("Shell_SecondaryTrayWnd"), None) {
            if h.is_invalid() {
                break;
            }
            out.push(h);
            after = h;
        }
    }
    out
}

fn appbar_state(primary: HWND) -> u32 {
    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: primary,
        ..Default::default()
    };
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) as u32 }
}

fn set_appbar_state(primary: HWND, state: u32) {
    let mut abd = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: primary,
        lParam: LPARAM(state as isize),
        rc: RECT::default(),
        ..Default::default()
    };
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut abd);
    }
}

/// Oculta la barra nativa. Es seguro llamarlo muchas veces.
pub fn hide() {
    let bars = taskbars();
    let Some(&primary) = bars.first() else { return };
    let state = appbar_state(primary);
    let _ = ORIGINAL_STATE.compare_exchange(u32::MAX, state, Ordering::SeqCst, Ordering::SeqCst);
    if state & ABS_AUTOHIDE == 0 {
        set_appbar_state(primary, ABS_AUTOHIDE);
    }
    for h in bars {
        unsafe {
            if IsWindowVisible(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_HIDE);
            }
        }
    }
    HIDDEN.store(true, Ordering::SeqCst);
}

/// Restaura la barra nativa tal como estaba. Solo actúa si liquid-shell la ocultó.
pub fn restore() {
    if !HIDDEN.swap(false, Ordering::SeqCst) {
        return;
    }
    let bars = taskbars();
    if let Some(&primary) = bars.first() {
        let original = ORIGINAL_STATE.load(Ordering::SeqCst);
        let state = if original == u32::MAX { ABS_ALWAYSONTOP } else { original };
        set_appbar_state(primary, state);
    }
    for h in bars {
        unsafe {
            let _ = ShowWindowAsync(h, SW_SHOWNORMAL);
        }
    }
}

pub fn is_hidden_by_us() -> bool {
    HIDDEN.load(Ordering::SeqCst)
}

/// ¿Es esta ventana una de las barras nativas?
pub fn is_taskbar_class(class: &str) -> bool {
    class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd"
}
