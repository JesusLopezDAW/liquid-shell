//! Actividad para la Dynamic Island:
//! - Sesiones de Claude Code: si están trabajando o han terminado (se lee el final de sus
//!   transcripciones en `~\.claude\projects`; solo lectura).
//! - Micrófono y cámara en uso, y por qué app (registro de permisos de Windows).
//!
//! Un hilo duerme esperando avisos del sistema (cambios en la carpeta y en el registro), así que
//! sin actividad no consume nada.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::Value;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
    RegCloseKey, RegEnumKeyExW, RegNotifyChangeKeyValue, RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, PCWSTR, PWSTR};

pub const WM_ACTIVITY: u32 = 0x8000 + 7;

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    /// Carpeta del proyecto (último tramo de `cwd`).
    pub project: String,
    /// Título de la conversación, si tiene.
    pub title: String,
    pub working: bool,
    /// Claude pidió usar una herramienta y lleva un rato sin respuesta: casi seguro espera tu
    /// permiso.
    pub waiting: bool,
    /// Claude terminó su turno: te toca responder.
    pub done: bool,
    pub modified: SystemTime,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activity {
    /// Sesiones con actividad en los últimos 30 min, la más reciente primero.
    pub sessions: Vec<Session>,
    pub mic: Vec<String>,
    pub cam: Vec<String>,
}

pub type Shared = Arc<Mutex<Activity>>;

// ---------------------------------------------------------------------------------------------
// Claude Code
// ---------------------------------------------------------------------------------------------

fn projects_dir() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(".claude").join("projects")
}

fn tail(path: &Path, bytes: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(bytes);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn read_session(path: &Path, modified: SystemTime) -> Option<Session> {
    let text = tail(path, 160 * 1024)?;
    let mut working: Option<bool> = None;
    let mut pending_tool = false;
    let mut cwd = String::new();
    let mut title = String::new();
    // De la última línea hacia atrás (la primera puede estar cortada).
    for line in text.lines().rev() {
        if working.is_some() && !cwd.is_empty() && !title.is_empty() {
            break;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if title.is_empty() {
            if let Some(t) = v.get("customTitle").or_else(|| v.get("agentName")).and_then(|t| t.as_str()) {
                title = t.to_string();
            }
        }
        if cwd.is_empty() {
            if let Some(c) = v.get("cwd").and_then(|c| c.as_str()) {
                cwd = c.to_string();
            }
        }
        if working.is_none() {
            match kind {
                "assistant" => {
                    let stop = v.get("message").and_then(|m| m.get("stop_reason")).and_then(|s| s.as_str());
                    working = Some(stop != Some("end_turn"));
                    pending_tool = stop == Some("tool_use");
                }
                // Un mensaje del usuario o el resultado de una herramienta: Claude tiene que responder.
                "user" => working = Some(true),
                _ => {}
            }
        }
    }
    let project = Path::new(&cwd).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if project.is_empty() && title.is_empty() {
        return None;
    }
    // Si lleva 10 min sin escribir nada, no está trabajando (se cortó o espera algo).
    let quiet = modified.elapsed().unwrap_or_default();
    let stale = quiet > Duration::from_secs(600);
    let busy = working.unwrap_or(false);
    // Una herramienta pedida y 45 s sin que nada se escriba: esperando permiso.
    let waiting = busy && pending_tool && quiet > Duration::from_secs(45) && !stale;
    Some(Session {
        id: path.file_stem()?.to_string_lossy().into_owned(),
        project,
        title,
        working: busy && !waiting && !stale,
        waiting,
        done: working == Some(false),
        modified,
    })
}

fn scan_claude() -> Vec<Session> {
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(projects_dir()) else { return out };
    for d in dirs.flatten() {
        let Ok(files) = std::fs::read_dir(d.path()) else { continue };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(m) = f.metadata().and_then(|m| m.modified()) else { continue };
            if m.elapsed().unwrap_or_default() > Duration::from_secs(30 * 60) {
                continue;
            }
            if let Some(s) = read_session(&p, m) {
                out.push(s);
            }
        }
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified));
    out.truncate(4);
    out
}

// ---------------------------------------------------------------------------------------------
// Micrófono y cámara
// ---------------------------------------------------------------------------------------------

const CONSENT: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

fn open(parent: HKEY, sub: &str, access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Option<HKEY> {
    let mut k = HKEY::default();
    unsafe { RegOpenKeyExW(parent, &HSTRING::from(sub), Some(0), access, &mut k).ok().ok()? };
    Some(k)
}

fn subkeys(k: HKEY) -> Vec<String> {
    let mut out = Vec::new();
    for i in 0.. {
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let r = unsafe { RegEnumKeyExW(k, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) };
        if r.is_err() {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
    }
    out
}

fn qword(k: HKEY, name: &str) -> u64 {
    let mut v = 0u64;
    let mut size = 8u32;
    unsafe {
        let _ = RegQueryValueExW(k, &HSTRING::from(name), None, None, Some(&mut v as *mut u64 as *mut u8), Some(&mut size));
    }
    v
}

fn app_name(key: &str) -> String {
    if key.contains('#') {
        // Ruta de un .exe con '#' en lugar de '\'.
        let file = key.rsplit('#').next().unwrap_or(key);
        let stem = file.trim_end_matches(".exe").trim_end_matches(".EXE");
        match stem.to_lowercase().as_str() {
            "chrome" => "Chrome".into(),
            "msedge" => "Edge".into(),
            "discord" => "Discord".into(),
            "ms-teams" | "teams" => "Teams".into(),
            "zoom" => "Zoom".into(),
            _ => {
                let mut c = stem.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            }
        }
    } else {
        // Paquete de la Store: "Microsoft.WindowsCamera_8wekyb3d8bbwe" -> "WindowsCamera".
        let base = key.split('_').next().unwrap_or(key);
        base.rsplit('.').next().unwrap_or(base).to_string()
    }
}

fn in_use(cap: &str) -> Vec<String> {
    let mut apps = Vec::new();
    let Some(root) = open(HKEY_CURRENT_USER, &format!(r"{CONSENT}\{cap}"), KEY_READ) else { return apps };
    let mut check = |parent: HKEY, name: &str| {
        if let Some(k) = open(parent, name, KEY_READ) {
            if qword(k, "LastUsedTimeStart") != 0 && qword(k, "LastUsedTimeStop") == 0 {
                apps.push(app_name(name));
            }
            unsafe {
                let _ = RegCloseKey(k);
            }
        }
    };
    for name in subkeys(root) {
        if name == "NonPackaged" {
            if let Some(np) = open(root, "NonPackaged", KEY_READ) {
                for n in subkeys(np) {
                    check(np, &n);
                }
                unsafe {
                    let _ = RegCloseKey(np);
                }
            }
        } else {
            check(root, &name);
        }
    }
    unsafe {
        let _ = RegCloseKey(root);
    }
    apps.sort();
    apps.dedup();
    apps
}

// ---------------------------------------------------------------------------------------------
// Hilo
// ---------------------------------------------------------------------------------------------

pub fn spawn(hwnd: HWND, shared: Shared) {
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let post = || {
            let _ = PostMessageW(Some(HWND(raw as _)), WM_ACTIVITY, WPARAM(0), LPARAM(0));
        };
        let publish = |a: Activity| {
            let changed = shared.lock().map(|mut g| {
                let c = *g != a;
                *g = a;
                c
            });
            if changed.unwrap_or(false) {
                post();
            }
        };
        let gather = || Activity { sessions: scan_claude(), mic: in_use("microphone"), cam: in_use("webcam") };
        publish(gather());

        let dir = projects_dir();
        let dir_h = FindFirstChangeNotificationW(
            &HSTRING::from(dir.as_os_str()),
            true,
            FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE,
        )
        .ok();
        let reg_event = CreateEventW(None, false, false, PCWSTR::null()).ok();
        let reg_key = open(HKEY_CURRENT_USER, CONSENT, KEY_NOTIFY);
        let arm_reg = || {
            if let (Some(k), Some(e)) = (reg_key, reg_event) {
                let _ = RegNotifyChangeKeyValue(k, true, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME, Some(e), true);
            }
        };
        arm_reg();
        let handles: Vec<HANDLE> = [dir_h, reg_event].into_iter().flatten().collect();
        loop {
            // Sin avisos, una pasada cada 15 s (las sesiones "trabajando" caducan solas).
            let r = if handles.is_empty() {
                std::thread::sleep(Duration::from_secs(30));
                WAIT_OBJECT_0
            } else {
                WaitForMultipleObjects(&handles, false, 15_000)
            };
            let idx = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            if idx < handles.len() {
                if Some(handles[idx]) == dir_h {
                    // Claude escribe muchas veces por segundo: agrupar.
                    std::thread::sleep(Duration::from_millis(1500));
                    let _ = FindNextChangeNotification(handles[idx]);
                } else {
                    arm_reg();
                }
            }
            publish(gather());
        }
    });
}
