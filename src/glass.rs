//! Cristal real: desenfoque acrílico de DWM detrás de la ventana.
//!
//! `SetWindowCompositionAttribute` (no documentada, la usan TranslucentTB y otras) mantiene el
//! desenfoque aunque la ventana no esté activa, que es justo lo que necesita un dock.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{s, w};

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32, // AABBGGRR
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut core::ffi::c_void,
    cb_data: usize,
}

const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

type SetWca = unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> i32;

/// `tint`: color de tinte en AABBGGRR (alfa = intensidad del tinte sobre el desenfoque).
pub fn apply(hwnd: HWND, tint: u32) {
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as _,
            size_of::<i32>() as u32,
        );
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as _,
            size_of_val(&corner) as u32,
        );
        let Ok(user32) = LoadLibraryW(w!("user32.dll")) else { return };
        let Some(proc_) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) else { return };
        let set: SetWca = std::mem::transmute(proc_);
        let mut policy = AccentPolicy {
            accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
            accent_flags: 2,
            gradient_color: tint,
            animation_id: 0,
        };
        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            pv_data: &mut policy as *mut _ as _,
            cb_data: size_of::<AccentPolicy>(),
        };
        set(hwnd, &mut data);
    }
}
