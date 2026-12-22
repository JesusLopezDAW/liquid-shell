//! Actividad para la Dynamic Island:
//! - Sesiones de Claude Code y de Codex, de todas las cuentas visibles: si están trabajando o han
//!   terminado (se lee el final de sus transcripciones; solo lectura).
//! - Micrófono y cámara en uso, y por qué app (registro de permisos de Windows).
//!
//! Un hilo duerme esperando avisos del sistema (cambios en la carpeta y en el registro), así que
//! sin actividad no consume nada.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WAIT_FAILED, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
    RegCloseKey, RegEnumKeyExW, RegNotifyChangeKeyValue, RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects, WaitForSingleObject};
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
    /// Sesión de Codex (si no, de Claude Code).
    pub codex: bool,
    pub modified: SystemTime,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activity {
    /// Sesiones con actividad en los últimos 30 min: primero las que esperan permiso, luego las que
    /// trabajan y, dentro de cada grupo, la más reciente.
    pub sessions: Vec<Session>,
    pub mic: Vec<String>,
    pub cam: Vec<String>,
}

pub type Shared = Arc<Mutex<Activity>>;

// ---------------------------------------------------------------------------------------------
// Claude Code
// ---------------------------------------------------------------------------------------------

pub fn tail(path: &Path, bytes: u64) -> Option<String> {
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
        codex: false,
        modified,
    })
}

/// Sesión de Codex, por el final de su registro (`~/.codex/sessions/AAAA/MM/DD/rollout-*.jsonl`).
fn read_codex(path: &Path, modified: SystemTime) -> Option<Session> {
    let (mut working, mut cwd) = codex_estado(&tail(path, 160 * 1024)?);
    if cwd.is_empty() {
        // En una sesión larga la carpeta queda lejos del final: está en la primera línea.
        cwd = codex_cwd_inicio(path).unwrap_or_default();
    }
    let project = Path::new(&cwd).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // Sin escribir nada en 10 min, no está trabajando (se cerró a medias).
    let stale = modified.elapsed().unwrap_or_default() > Duration::from_secs(600);
    if stale && working == Some(true) {
        working = None;
    }
    Some(Session {
        id: path.file_stem()?.to_string_lossy().into_owned(),
        title: if project.is_empty() { "Codex".into() } else { String::new() },
        project,
        working: working == Some(true),
        waiting: false,
        done: working == Some(false),
        codex: true,
        modified,
    })
}

/// (trabajando, carpeta) según los últimos avisos del registro de Codex.
fn codex_estado(text: &str) -> (Option<bool>, String) {
    let mut working = None;
    let mut cwd = String::new();
    for line in text.lines().rev() {
        if working.is_some() && !cwd.is_empty() {
            break;
        }
        // Lo que devuelven las herramientas puede ser enorme: solo se interpretan los avisos.
        if !["event_msg", "turn_context", "session_meta"].iter().any(|k| line.contains(k)) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let p = v.get("payload");
        match v.get("type").and_then(|t| t.as_str()).unwrap_or("") {
            "event_msg" if working.is_none() => {
                working = match p.and_then(|p| p.get("type")).and_then(|t| t.as_str()) {
                    Some("task_started" | "turn_started" | "user_message") => Some(true),
                    Some("task_complete" | "turn_complete" | "turn_aborted") => Some(false),
                    _ => None,
                };
            }
            "turn_context" | "session_meta" if cwd.is_empty() => {
                cwd = p.and_then(|p| p.get("cwd")).and_then(|c| c.as_str()).unwrap_or("").to_string();
            }
            _ => {}
        }
    }
    (working, cwd)
}

fn codex_cwd_inicio(path: &Path) -> Option<String> {
    use std::io::BufRead;
    let f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let mut line = String::new();
    f.take(256 * 1024).read_line(&mut line).ok()?;
    let v: Value = serde_json::from_str(&line).ok()?;
    v.get("payload")?.get("cwd")?.as_str().map(String::from)
}

/// Carpeta de transcripciones de una cuenta y si es de Codex.
type Carpeta = (PathBuf, bool);

/// Las de todas las cuentas visibles (Configuración › Cuentas).
fn carpetas() -> Vec<Carpeta> {
    crate::cuentas::conocidas()
        .into_iter()
        .filter(|c| c.visible)
        .map(|c| match c.prov {
            crate::cuentas::Prov::Claude => (c.dir.join("projects"), false),
            crate::cuentas::Prov::Codex => (c.dir.join("sessions"), true),
        })
        .filter(|(d, _)| d.is_dir())
        .collect()
}

/// Transcripciones escritas en los últimos 30 min. `nivel` = carpetas que quedan por bajar.
fn recientes(dir: &Path, nivel: u8, out: &mut Vec<(PathBuf, SystemTime, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        let p = e.path();
        if md.is_dir() {
            if nivel > 0 {
                recientes(&p, nivel - 1, out);
            }
        } else if p.extension().is_some_and(|x| x == "jsonl") {
            let Ok(m) = md.modified() else { continue };
            if m.elapsed().unwrap_or_default() <= Duration::from_secs(30 * 60) {
                out.push((p, m, md.len()));
            }
        }
    }
}

/// Lo leído de cada transcripción, para no volver a interpretarla si no ha cambiado.
type Leidas = std::collections::HashMap<PathBuf, (SystemTime, u64, Option<Session>)>;

fn scan(carpetas: &[Carpeta], leidas: &mut Leidas) -> Vec<Session> {
    let mut out = Vec::new();
    let mut vivas = Leidas::new();
    for (dir, codex) in carpetas {
        let mut files = Vec::new();
        // Claude: proyecto/sesión. Codex: año/mes/día/sesión.
        recientes(dir, if *codex { 3 } else { 1 }, &mut files);
        for (p, m, len) in files {
            // Mientras trabaja, el paso del tiempo cambia su estado (espera permiso, se cortó).
            let igual = leidas.remove(&p).filter(|(m0, l0, s)| *m0 == m && *l0 == len && !s.as_ref().is_some_and(|s| s.working || s.waiting));
            let s = match igual {
                Some((_, _, s)) => s,
                None if *codex => read_codex(&p, m),
                None => read_session(&p, m),
            };
            out.extend(s.clone());
            vivas.insert(p, (m, len, s));
        }
    }
    *leidas = vivas;
    ordenar(&mut out);
    out
}

/// Primero lo que te necesita, luego lo que trabaja y al final lo terminado; como mucho seis.
fn ordenar(v: &mut Vec<Session>) {
    let grupo = |s: &Session| if s.waiting { 0 } else if s.working { 1 } else { 2 };
    v.sort_by(|a, b| grupo(a).cmp(&grupo(b)).then(b.modified.cmp(&a.modified)));
    v.truncate(6);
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
        let mut leidas = Leidas::new();
        let mut dirs = carpetas();
        let mut dirs_at = Instant::now();
        let mut avisos = vigilar(&dirs);
        let mut leida = Activity { sessions: scan(&dirs, &mut leidas), mic: in_use("microphone"), cam: in_use("webcam") };
        publish(leida.clone());

        let reg_event = CreateEventW(None, false, false, PCWSTR::null()).ok();
        let reg_key = open(HKEY_CURRENT_USER, CONSENT, KEY_NOTIFY);
        let arm_reg = || {
            if let (Some(k), Some(e)) = (reg_key, reg_event) {
                let _ = RegNotifyChangeKeyValue(k, true, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME, Some(e), true);
            }
        };
        arm_reg();
        loop {
            // El registro va el primero: con varias sesiones escribiendo a la vez, el micrófono y la
            // cámara se enteran igual.
            let handles: Vec<HANDLE> = reg_event.into_iter().chain(avisos.iter().copied()).collect();
            // Sin avisos, una pasada cada 15 s si hay sesiones trabajando (caducan solas) y, si no,
            // cada minuto. El registro solo se lee cuando cambia.
            let espera = if leida.sessions.iter().any(|s| s.working || s.waiting) { 15_000 } else { 60_000 };
            let mut permisos = reg_event.is_none();
            if handles.is_empty() {
                std::thread::sleep(Duration::from_secs(30));
            } else {
                let r = WaitForMultipleObjects(&handles, false, espera);
                let idx = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                match handles.get(idx) {
                    Some(h) if Some(*h) == reg_event => {
                        arm_reg();
                        permisos = true;
                    }
                    Some(_) => {
                        // Claude escribe muchas veces por segundo: agrupar.
                        std::thread::sleep(Duration::from_millis(1500));
                        // Con varias cuentas a la vez se rearman todas las que hayan avisado.
                        for h in &avisos {
                            if WaitForSingleObject(*h, 0) == WAIT_OBJECT_0 || Some(h) == handles.get(idx) {
                                let _ = FindNextChangeNotification(*h);
                            }
                        }
                    }
                    // Un aviso roto (carpeta borrada) volvería al momento una y otra vez.
                    None if r == WAIT_FAILED => {
                        std::thread::sleep(Duration::from_secs(5));
                        dirs.clear();
                        dirs_at = Instant::now() - Duration::from_secs(60);
                    }
                    None => {}
                }
            }
            // Cuentas añadidas, quitadas u ocultas: se vigilan otras carpetas.
            if dirs_at.elapsed() >= Duration::from_secs(60) {
                dirs_at = Instant::now();
                let nuevas = carpetas();
                if nuevas != dirs {
                    for h in avisos.drain(..) {
                        let _ = FindCloseChangeNotification(h);
                    }
                    avisos = vigilar(&nuevas);
                    dirs = nuevas;
                }
            }
            leida.sessions = scan(&dirs, &mut leidas);
            if permisos {
                (leida.mic, leida.cam) = (in_use("microphone"), in_use("webcam"));
            }
            publish(leida.clone());
        }
    });
}

/// Pide a Windows que avise cuando cambie algo en esas carpetas.
fn vigilar(dirs: &[Carpeta]) -> Vec<HANDLE> {
    let que = FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
    // Windows espera 64 avisos como mucho a la vez; nadie tiene tantas cuentas, pero por si acaso.
    dirs.iter().take(32).filter_map(|(d, _)| unsafe { FindFirstChangeNotificationW(&HSTRING::from(d.as_os_str()), true, que).ok() }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estado_de_codex() {
        let meta = r#"{"type":"session_meta","payload":{"cwd":"C:/web"}}"#;
        let empieza = r#"{"type":"event_msg","payload":{"type":"task_started"}}"#;
        let acaba = r#"{"type":"event_msg","payload":{"type":"task_complete"}}"#;
        let tokens = r#"{"type":"event_msg","payload":{"type":"token_count"}}"#;
        assert_eq!(codex_estado(&[meta, empieza, tokens].join("\n")), (Some(true), "C:/web".into()));
        assert_eq!(codex_estado(&[meta, empieza, acaba, tokens].join("\n")), (Some(false), "C:/web".into()));
        assert_eq!(codex_estado("cortada}\n"), (None, String::new()));
    }

    #[test]
    fn primero_lo_que_te_necesita() {
        let s = |id: &str, working, waiting, hace| Session {
            id: id.into(),
            project: "p".into(),
            title: String::new(),
            working,
            waiting,
            done: !working && !waiting,
            codex: false,
            modified: SystemTime::now() - Duration::from_secs(hace),
        };
        let mut v = vec![s("fin", false, false, 1), s("trabaja", true, false, 5), s("trabaja2", true, false, 2), s("espera", false, true, 60)];
        ordenar(&mut v);
        assert_eq!(v.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["espera", "trabaja2", "trabaja", "fin"]);
    }
}
