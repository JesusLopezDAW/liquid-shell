//! Escritorios virtuales de Windows: cuántos hay, cómo se llaman y en cuál estás.
//!
//! Windows no ofrece una forma pública de preguntarlo (`IVirtualDesktopManager` solo habla de
//! ventanas sueltas) y la interna cambia con cada versión. El Explorador lo deja escrito en el
//! registro, así que se lee de ahí. Un hilo dormido espera a que cambie: en reposo no gasta nada.
//! Para moverse se usan los atajos de Windows (Win+Ctrl+flechas).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegCloseKey,
    RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_D, VK_F4, VK_LEFT, VK_LWIN, VK_RIGHT, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, PCWSTR, w};

use crate::apps::hotkey;

/// Avisa al dock de que han cambiado (WM_APP + 16).
pub const WM_ESCRITORIOS: u32 = 0x8000 + 16;

const CLAVE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Escritorios {
    /// Nombres en orden; vacío en los que no tienen uno puesto.
    pub nombres: Vec<String>,
    pub actual: usize,
}

impl Escritorios {
    pub fn nombre(&self, i: usize) -> String {
        match self.nombres.get(i) {
            Some(n) if !n.is_empty() => n.clone(),
            _ => format!("Escritorio {}", i + 1),
        }
    }

    /// El que toca al pulsar: el siguiente y, desde el último, el primero.
    pub fn siguiente(&self) -> usize {
        if self.actual + 1 < self.nombres.len() { self.actual + 1 } else { 0 }
    }
}

pub type Shared = Arc<Mutex<Escritorios>>;

fn binario(nombre: PCWSTR) -> Vec<u8> {
    let mut n = 0u32;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, CLAVE, nombre, RRF_RT_REG_BINARY, None, None, Some(&mut n)) != ERROR_SUCCESS {
            return Vec::new();
        }
        let mut v = vec![0u8; n as usize];
        if RegGetValueW(HKEY_CURRENT_USER, CLAVE, nombre, RRF_RT_REG_BINARY, None, Some(v.as_mut_ptr() as _), Some(&mut n)) != ERROR_SUCCESS {
            return Vec::new();
        }
        v.truncate(n as usize);
        v
    }
}

/// Nombre puesto por el usuario: está en `Desktops\{identificador}`.
fn nombre_de(id: &[u8; 16]) -> String {
    let g = windows::core::GUID {
        data1: u32::from_le_bytes([id[0], id[1], id[2], id[3]]),
        data2: u16::from_le_bytes([id[4], id[5]]),
        data3: u16::from_le_bytes([id[6], id[7]]),
        data4: [id[8], id[9], id[10], id[11], id[12], id[13], id[14], id[15]],
    };
    let sub = HSTRING::from(format!("{}\\Desktops\\{{{g:?}}}", unsafe { CLAVE.to_string() }.unwrap_or_default()));
    let mut v = [0u16; 128];
    let mut n = size_of_val(&v) as u32;
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, &sub, w!("Name"), RRF_RT_REG_SZ, None, Some(v.as_mut_ptr() as _), Some(&mut n)) } == ERROR_SUCCESS;
    if !ok {
        return String::new();
    }
    let fin = v.iter().position(|c| *c == 0).unwrap_or(v.len());
    String::from_utf16_lossy(&v[..fin])
}

/// Posición del escritorio en uso dentro de la lista (16 bytes por escritorio).
fn posicion(ids: &[u8], actual: &[u8]) -> usize {
    ids.chunks_exact(16).position(|x| x == actual).unwrap_or(0)
}

fn leer() -> Escritorios {
    let ids = binario(w!("VirtualDesktopIDs"));
    let nombres = ids.chunks_exact(16).filter_map(|c| c.try_into().ok()).map(|c| nombre_de(&c)).collect();
    Escritorios { nombres, actual: posicion(&ids, &binario(w!("CurrentVirtualDesktop"))) }
}

pub fn spawn(hwnd: HWND, shared: Shared) {
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let Ok(aviso) = CreateEventW(None, false, false, PCWSTR::null()) else { return };
        loop {
            let mut k = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, CLAVE, None, KEY_NOTIFY, &mut k) != ERROR_SUCCESS {
                // Windows crea la clave al usar los escritorios por primera vez.
                std::thread::sleep(Duration::from_secs(60));
                continue;
            }
            // Primero se pide el aviso y luego se lee: así no se escapa un cambio entre medias.
            while RegNotifyChangeKeyValue(k, true, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME, Some(aviso), true) == ERROR_SUCCESS {
                let e = leer();
                let cambio = shared.lock().is_ok_and(|mut g| {
                    let c = *g != e;
                    *g = e;
                    c
                });
                if cambio {
                    let _ = PostMessageW(Some(HWND(raw as _)), WM_ESCRITORIOS, WPARAM(0), LPARAM(0));
                }
                WaitForSingleObject(aviso, INFINITE);
                // Al crear o cerrar uno, Windows escribe varios valores seguidos.
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = RegCloseKey(k);
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

/// Va del escritorio `de` al `a`, uno a uno, como con el teclado.
pub fn ir(de: usize, a: usize) {
    let tecla = if a > de { VK_RIGHT } else { VK_LEFT };
    for _ in 0..a.abs_diff(de) {
        hotkey(&[VK_LWIN, VK_CONTROL, tecla]);
    }
}

pub fn nuevo() {
    hotkey(&[VK_LWIN, VK_CONTROL, VK_D]);
}

/// Cierra el que está en uso; sus ventanas pasan al de al lado.
pub fn cerrar() {
    hotkey(&[VK_LWIN, VK_CONTROL, VK_F4]);
}

pub fn ver_todos() {
    hotkey(&[VK_LWIN, VK_TAB]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posicion_y_siguiente() {
        let ids: Vec<u8> = (0..3u8).flat_map(|i| [i; 16]).collect();
        assert_eq!(posicion(&ids, &[2; 16]), 2);
        // Sin dato (aún no se ha cambiado de escritorio) se está en el primero.
        assert_eq!(posicion(&ids, &[]), 0);
        let mut e = Escritorios { nombres: vec![String::new(), "Trabajo".into(), String::new()], actual: 1 };
        assert_eq!((e.siguiente(), e.nombre(1), e.nombre(2)), (2, "Trabajo".into(), "Escritorio 3".into()));
        e.actual = 2;
        assert_eq!(e.siguiente(), 0);
    }
}
