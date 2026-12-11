//! Uso y límites de Claude.
//!
//! De momento se leen del resumen local (`usage_server.py`, en 127.0.0.1:47815), que es quien
//! renueva el inicio de sesión de Claude Code. Si Vidrio también lo renovara, los dos programas
//! se pisarían el token de renovación y la sesión acabaría invalidada. Cuando Seelen se retire,
//! esa lógica pasará aquí y el script desaparecerá.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_CLAUDE: u32 = 0x8000 + 1; // WM_APP + 1

#[derive(Clone, Debug, Default)]
pub struct Limit {
    pub pct: u32,
    pub resets: String,
}

#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub session: Option<Limit>,
    pub week: Option<Limit>,
    pub plan: Option<String>,
    pub error: Option<String>,
    pub today_tokens: u64,
    pub today_msgs: u64,
    pub week_tokens: u64,
}

pub type Shared = Arc<Mutex<Option<Usage>>>;

fn fetch() -> Result<Usage, String> {
    let addr = "127.0.0.1:47815".parse().unwrap();
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|_| "el resumen local no responde".to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(30))).ok();
    s.write_all(b"GET / HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&buf);
    let body = text.split_once("\r\n\r\n").map(|x| x.1).ok_or("respuesta vacía")?;
    let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let lim = |k: &str| -> Option<Limit> {
        let o = v.get("limits")?.get(k)?;
        Some(Limit {
            pct: o.get("pct")?.as_f64()? as u32,
            resets: o.get("resetsTxt").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        })
    };
    let n = |a: &str, b: &str| v.get(a).and_then(|x| x.get(b)).and_then(|x| x.as_u64()).unwrap_or(0);
    Ok(Usage {
        session: lim("session"),
        week: lim("week"),
        plan: v.get("limits").and_then(|l| l.get("plan")).and_then(|x| x.as_str()).map(String::from),
        error: v.get("limits").and_then(|l| l.get("error")).and_then(|x| x.as_str()).map(String::from),
        today_tokens: n("today", "in") + n("today", "out"),
        today_msgs: n("today", "msgs"),
        week_tokens: n("week", "in") + n("week", "out"),
    })
}

/// Hilo que actualiza los datos cada minuto y avisa a la ventana del dock.
pub fn spawn(hwnd: HWND, shared: Shared) {
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        loop {
            let u = fetch().unwrap_or_else(|e| Usage { error: Some(e), ..Default::default() });
            *shared.lock().unwrap() = Some(u);
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as _)), WM_CLAUDE, WPARAM(0), LPARAM(0));
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

pub fn fmt_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1000 {
        format!("{}k", (n as f64 / 1e3).round() as u64)
    } else {
        n.to_string()
    }
}
