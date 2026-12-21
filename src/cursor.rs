//! Diario del puntero, para dar con el cursor que se queda invisible en la segunda pantalla.
//!
//! `liquid-shell --cursor archivo.txt` mira durante un minuto, diez veces por segundo, qué cursor
//! dice Windows que hay y qué ventana tiene el foco, y apunta una línea solo cuando algo cambia. No
//! interviene en nada: se puede usar con liquid-shell abierto o cerrado y comparar los dos diarios.
//! De las ventanas se apunta el programa y el tipo, nunca el título.

use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSOR_SUPPRESSED, CURSORINFO, GA_ROOT, GUITHREADINFO, GetAncestor, GetCursorInfo, GetForegroundWindow, GetGUIThreadInfo,
    IsIconic, WindowFromPoint,
};

use crate::apps;

fn ventana(h: HWND) -> String {
    if h.is_invalid() {
        return "ninguna".into();
    }
    let exe = apps::window_exe(h).unwrap_or_default();
    let exe = exe.rsplit('\\').next().filter(|e| !e.is_empty()).unwrap_or("?").to_string();
    let min = if unsafe { IsIconic(h).as_bool() } { ", minimizada" } else { "" };
    format!("{exe} [{}{min}]", apps::class_name(h))
}

/// Estado del puntero en una línea (sin la hora ni la posición exacta, que cambian siempre).
fn estado() -> String {
    let mut ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    let mut gui = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe {
        if GetCursorInfo(&mut ci).is_err() {
            return "Windows no deja leer el cursor (pantalla bloqueada o aviso de administrador)".into();
        }
        let _ = GetGUIThreadInfo(0, &mut gui);
        let que = if ci.flags == CURSOR_SHOWING {
            if ci.hCursor.is_invalid() { "SIN DIBUJO (la app puso un cursor vacío)" } else { "visible" }
        } else if ci.flags == CURSOR_SUPPRESSED {
            "SUPRIMIDO (Windows cree que usas lápiz o pantalla táctil)"
        } else {
            "OCULTO (alguien llamó a ShowCursor para esconderlo)"
        };
        let bajo = GetAncestor(WindowFromPoint(ci.ptScreenPos), GA_ROOT);
        let origen = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTONEAREST);
        let pantalla = if MonitorFromPoint(ci.ptScreenPos, MONITOR_DEFAULTTONEAREST) == origen { "principal" } else { "otra" };
        let mut t = format!("cursor {que} · pantalla {pantalla} · debajo {} · delante {}", ventana(bajo), ventana(GetForegroundWindow()));
        let _ = write!(t, " · foco {} · captura {}", ventana(gui.hwndFocus), ventana(gui.hwndCapture));
        t
    }
}

pub fn diario(archivo: &Path, cuanto: Duration) {
    let inicio = Instant::now();
    let mut texto = format!("liquid-shell {} · diario del cursor\n", env!("CARGO_PKG_VERSION"));
    let mut antes = String::new();
    while inicio.elapsed() < cuanto {
        let e = estado();
        if e != antes {
            let _ = writeln!(texto, "{:>6.1} s  {e}", inicio.elapsed().as_secs_f32());
            // Se guarda en cada cambio: el archivo sirve aunque se corte antes del minuto.
            let _ = std::fs::write(archivo, &texto);
            antes = e;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = writeln!(texto, "{:>6.1} s  fin", inicio.elapsed().as_secs_f32());
    let _ = std::fs::write(archivo, texto);
}
