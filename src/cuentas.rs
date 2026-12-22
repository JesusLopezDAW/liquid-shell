//! Varias cuentas: varias de Claude Code (cada una en su carpeta de configuración, como con
//! `CLAUDE_CONFIG_DIR`) y Codex de OpenAI. Cada cuenta visible tiene su widget en el dock.
//!
//! - Claude: `~/.claude` (la de siempre) y cualquier `~/.claude-*` o `~/.claude_*` con inicio de
//!   sesión, además de `CLAUDE_CONFIG_DIR` y las carpetas añadidas a mano en `cuentas.txt`.
//! - Codex: `~/.codex` (o `CODEX_HOME`). Sus límites salen de sus propios registros de sesión
//!   (`sessions/**/rollout-*.jsonl`, sin red) o, si hay `auth.json`, de su servicio de uso como
//!   mucho cada 5 min. Si no hay ninguna de las dos cosas se avisa de cómo arreglarlo.
//!
//! Los tokens nunca se muestran ni se guardan: se usan solo para la consulta.
//! Preferencias en `%APPDATA%\liquid-shell\cuentas.txt`: `id|visible|color` por línea, y
//! `extra|C:\ruta` para añadir carpetas de Claude que no se detecten solas.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, SystemTime};

use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prov {
    Claude,
    Codex,
}

#[derive(Clone, Debug)]
pub struct Cuenta {
    pub id: String,
    pub prov: Prov,
    pub dir: PathBuf,
    pub nombre: String,
    /// Correo o plan, para la Configuración.
    pub detalle: String,
    pub color: u32,
    pub visible: bool,
    /// La de `~/.claude`: la que usan los paneles de uso detallado y la isla.
    pub principal: bool,
}

/// Límite con su %, y cuándo se reinicia (texto).
#[derive(Clone, Debug, Default)]
pub struct Lim {
    pub pct: u32,
    pub resets: String,
}

#[derive(Clone, Debug, Default)]
pub struct Uso {
    pub session: Option<Lim>,
    pub week: Option<Lim>,
    /// Problema conocido con su solución (sin sesión, etc.).
    pub aviso: Option<String>,
}

/// Uso de las cuentas que no son la principal: (id, uso). Lo rellena el hilo de Claude.
pub static USOS: Mutex<Vec<(String, Uso)>> = Mutex::new(Vec::new());

/// Cuentas de la última búsqueda. Buscarlas lee la ficha de Claude Code (`~/.claude.json`, que puede
/// pesar varios MB): lo hace el hilo de Claude cada minuto y el dock solo copia el resultado.
static CONOCIDAS: Mutex<Option<Vec<Cuenta>>> = Mutex::new(None);

pub const PALETA: [u32; 6] = [0xD97757, 0x10A37F, 0x0A84FF, 0xBF5AF2, 0xFF9F0A, 0xFF375F];

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default())
}

fn prefs_path() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("liquid-shell").join("cuentas.txt")
}

struct Prefs {
    /// (id, visible, color)
    cuentas: Vec<(String, bool, u32)>,
    extra: Vec<PathBuf>,
}

fn load_prefs() -> Prefs {
    let mut p = Prefs { cuentas: Vec::new(), extra: Vec::new() };
    let Ok(t) = std::fs::read_to_string(prefs_path()) else { return p };
    for line in t.lines() {
        let f: Vec<&str> = line.split('|').collect();
        match f.as_slice() {
            ["extra", ruta] => p.extra.push(PathBuf::from(ruta.trim())),
            [id, vis, col] => {
                let color = u32::from_str_radix(col.trim().trim_start_matches('#'), 16).unwrap_or(PALETA[0]);
                p.cuentas.push((id.to_string(), vis.trim() == "si", color));
            }
            _ => {}
        }
    }
    p
}

/// Guarda visibilidad y color de cada cuenta (conserva las carpetas añadidas a mano).
pub fn guardar(cuentas: &[Cuenta]) {
    if let Ok(mut g) = CONOCIDAS.lock() {
        *g = Some(cuentas.to_vec());
    }
    let prefs = load_prefs();
    let mut t = String::new();
    for e in &prefs.extra {
        t.push_str(&format!("extra|{}\n", e.display()));
    }
    for c in cuentas {
        t.push_str(&format!("{}|{}|{:06X}\n", c.id, if c.visible { "si" } else { "no" }, c.color));
    }
    let p = prefs_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("txt.tmp");
    if std::fs::write(&tmp, t).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

fn json(p: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// Correo y plan de una carpeta de Claude Code (sin leer tokens).
fn claude_info(dir: &Path, principal: bool) -> (String, String, bool) {
    // La cuenta de siempre guarda su ficha en `~/.claude.json`; las demás, dentro de su carpeta.
    let ficha = if principal { home().join(".claude.json") } else { dir.join(".claude.json") };
    let email = json(&ficha)
        .and_then(|v| v.get("oauthAccount").and_then(|a| a.get("emailAddress")).and_then(|e| e.as_str()).map(String::from))
        .unwrap_or_default();
    let creds = json(&dir.join(".credentials.json")).and_then(|v| v.get("claudeAiOauth").cloned());
    let sesion = creds.as_ref().and_then(|o| o.get("refreshToken")).and_then(|r| r.as_str()).is_some_and(|r| !r.is_empty());
    let plan = creds
        .as_ref()
        .and_then(|o| o.get("subscriptionType"))
        .and_then(|s| s.as_str())
        .map(|s| {
            let mut c = s.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .unwrap_or_default();
    (email, plan, sesion)
}

/// Nombre que el usuario le dio a la cuenta (lo escribe la terminal de «Añadir cuenta»).
const NOMBRE_FILE: &str = "liquid-shell-nombre.txt";

fn nombre_propio(dir: &Path) -> Option<String> {
    let t = std::fs::read_to_string(dir.join(NOMBRE_FILE)).ok()?;
    let t = t.trim_start_matches('\u{feff}').trim().to_string();
    (!t.is_empty()).then_some(t)
}

// ---------------------------------------------------------------------------------------------
// Añadir cuentas, iniciar sesión y renombrar: en una terminal (cmd) que lo explica todo
// ---------------------------------------------------------------------------------------------

/// Qué hace la terminal.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Accion {
    /// Pide un nombre e inicia sesión (cuenta nueva).
    Anadir,
    /// Vuelve a iniciar sesión (o cambia de cuenta).
    Sesion,
    /// Solo cambia el nombre.
    Renombrar,
}

/// Carpeta libre para una cuenta nueva: `~/.claude-2`, `~/.claude-3`… o `~/.codex-2`…
fn nueva_carpeta(prov: Prov) -> PathBuf {
    let base = if prov == Prov::Codex { ".codex-" } else { ".claude-" };
    (2..1000).map(|n| home().join(format!("{base}{n}"))).find(|p| !p.exists()).unwrap_or_else(|| home().join(format!("{base}x")))
}

/// Añade una cuenta nueva del proveedor: crea su carpeta y abre la terminal.
pub fn anadir(prov: Prov) {
    let dir = nueva_carpeta(prov);
    let _ = std::fs::create_dir_all(&dir);
    terminal(prov, &dir, Accion::Anadir);
}

/// Abre una terminal que hace `accion` sobre la cuenta de `dir`. El guion se escribe en
/// `%APPDATA%\liquid-shell\cuenta.cmd`; no lleva ningún dato secreto.
pub fn terminal(prov: Prov, dir: &Path, accion: Accion) {
    let d = dir.display().to_string();
    let quien = if prov == Prov::Codex { "Codex" } else { "Claude" };
    let mut c = String::from("@echo off\r\nchcp 65001 >nul\r\nsetlocal EnableDelayedExpansion\r\n");
    c.push_str(&format!("title liquid-shell · Cuenta de {quien}\r\n"));
    c.push_str(&format!("echo.\r\necho   Cuenta de {quien} para liquid-shell\r\necho   Carpeta: {d}\r\necho.\r\n"));
    if accion != Accion::Sesion {
        c.push_str("set \"NOMBRE=\"\r\nset /p \"NOMBRE=  Nombre para esta cuenta (p. ej. Personal o Trabajo): \"\r\n");
        c.push_str(&format!("if defined NOMBRE (> \"{d}\\{NOMBRE_FILE}\" echo(!NOMBRE!)\r\n"));
    }
    if accion != Accion::Renombrar {
        match prov {
            Prov::Claude => {
                // La cuenta de siempre usa la carpeta por defecto; las demás, la suya.
                if dir != home().join(".claude") {
                    c.push_str(&format!("set \"CLAUDE_CONFIG_DIR={d}\"\r\n"));
                }
                c.push_str(&instalar("claude", "Claude Code", "@anthropic-ai/claude-code"));
                c.push_str("echo   Se abrirá el navegador para iniciar sesión en esta cuenta.\r\necho.\r\ncall claude auth login\r\n");
            }
            Prov::Codex => {
                c.push_str(&format!("set \"CODEX_HOME={d}\"\r\n"));
                // Que guarde la sesión en un archivo de su carpeta (no en el almacén de Windows),
                // para que liquid-shell pueda leer sus límites.
                c.push_str(&format!("if not exist \"{d}\\config.toml\" (> \"{d}\\config.toml\" echo cli_auth_credentials_store = \"file\")\r\n"));
                c.push_str(&instalar("codex", "Codex", "@openai/codex"));
                c.push_str("echo   Se abrirá el navegador para iniciar sesión en esta cuenta.\r\necho.\r\ncall codex login\r\n");
            }
        }
    }
    // Si el inicio de sesión falla (o se cancela), se dice; no se da por hecho.
    if accion != Accion::Renombrar {
        c.push_str("if errorlevel 1 goto fallo\r\n");
    }
    c.push_str("echo.\r\necho   Listo. liquid-shell lo verá en un minuto; ya puedes cerrar esta ventana.\r\npause >nul\r\nexit /b 0\r\n");
    c.push_str(":fallo\r\necho.\r\necho   No se ha completado. Vuelve a pulsar el botón en liquid-shell cuando quieras.\r\npause >nul\r\nexit /b 1\r\n");
    let script = PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("liquid-shell").join("cuenta.cmd");
    if let Some(p) = script.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    if std::fs::write(&script, c).is_ok() {
        crate::apps::launch_with("cmd.exe", &format!("/c \"\"{}\"\"", script.display()));
    }
}

/// Trozo del guion que comprueba que existe `cmd` y, si no, ofrece instalarlo con npm (y, si
/// falta Node.js, instalarlo antes con winget). Si no se instala, salta a `:fallo`.
fn instalar(cmd: &str, nombre: &str, paquete: &str) -> String {
    let mut c = String::new();
    c.push_str(&format!("where {cmd} >nul 2>nul && goto tiene_{cmd}\r\n"));
    c.push_str(&format!("echo   No encuentro {nombre} en este PC.\r\n"));
    c.push_str("choice /c SN /n /m \"  ¿Quieres instalarlo ahora? (S/N): \"\r\nif errorlevel 2 goto fallo\r\n");
    c.push_str("where npm >nul 2>nul && goto tiene_npm\r\n");
    c.push_str("echo.\r\necho   Para instalarlo hace falta Node.js, y tampoco está.\r\n");
    c.push_str("choice /c SN /n /m \"  ¿Instalo Node.js con winget? (S/N): \"\r\nif errorlevel 2 goto fallo\r\n");
    c.push_str("winget install -e --id OpenJS.NodeJS.LTS --accept-package-agreements --accept-source-agreements\r\nif errorlevel 1 goto fallo\r\n");
    // La terminal no ve aún el PATH nuevo: se añade a mano la carpeta de Node.
    c.push_str("set \"PATH=%PATH%;%ProgramFiles%\\nodejs;%APPDATA%\\npm\"\r\n");
    c.push_str(":tiene_npm\r\n");
    c.push_str(&format!("echo.\r\necho   Instalando {nombre}...\r\ncall npm install -g {paquete}\r\nif errorlevel 1 goto fallo\r\n"));
    c.push_str("set \"PATH=%PATH%;%APPDATA%\\npm\"\r\n");
    c.push_str(&format!("where {cmd} >nul 2>nul || goto fallo\r\necho.\r\n"));
    c.push_str(&format!(":tiene_{cmd}\r\n"));
    c
}

fn codex_dir() -> PathBuf {
    std::env::var("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|_| home().join(".codex"))
}

/// Cuentas encontradas en este PC, con las preferencias aplicadas.
/// Busca las cuentas y guarda el resultado para `conocidas`.
pub fn buscar() -> Vec<Cuenta> {
    let v = detectar();
    if let Ok(mut g) = CONOCIDAS.lock() {
        *g = Some(v.clone());
    }
    v
}

/// Las de la última búsqueda, sin tocar el disco (salvo la primera vez).
pub fn conocidas() -> Vec<Cuenta> {
    let v = CONOCIDAS.lock().ok().and_then(|g| g.clone());
    v.unwrap_or_else(buscar)
}

fn detectar() -> Vec<Cuenta> {
    let prefs = load_prefs();
    let mut dirs: Vec<(PathBuf, bool)> = vec![(home().join(".claude"), true)];
    if let Ok(rd) = std::fs::read_dir(home()) {
        let mut otras: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                (n.starts_with(".claude-") || n.starts_with(".claude_"))
                    && p.is_dir()
                    && (p.join(".credentials.json").exists() || p.join(NOMBRE_FILE).exists())
            })
            .collect();
        otras.sort();
        dirs.extend(otras.into_iter().map(|p| (p, false)));
    }
    if let Ok(d) = std::env::var("CLAUDE_CONFIG_DIR") {
        dirs.push((PathBuf::from(d), false));
    }
    dirs.extend(prefs.extra.iter().cloned().map(|p| (p, false)));
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (dir, principal) in dirs {
        let key = dir.to_string_lossy().to_lowercase();
        if seen.contains(&key) || !dir.exists() {
            continue;
        }
        seen.push(key);
        let (email, plan, _) = claude_info(&dir, principal);
        let id = if principal { "claude".to_string() } else { format!("claude:{}", dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()) };
        let detalle = match (email.is_empty(), plan.is_empty()) {
            (false, false) => format!("{email} · Plan {plan}"),
            (false, true) => email.clone(),
            (true, false) => format!("Plan {plan}"),
            (true, true) => dir.display().to_string(),
        };
        let nombre = nombre_propio(&dir).unwrap_or_else(|| {
            if principal {
                "Claude".to_string()
            } else if !email.is_empty() {
                format!("Claude · {}", email.split('@').next().unwrap_or(""))
            } else {
                "Claude (otra cuenta)".to_string()
            }
        });
        out.push(Cuenta { id, prov: Prov::Claude, dir, nombre, detalle, color: 0, visible: true, principal });
    }
    // Codex: la de siempre (~/.codex o CODEX_HOME) y las añadidas desde liquid-shell (~/.codex-N).
    let mut codex_dirs = vec![codex_dir()];
    if let Ok(rd) = std::fs::read_dir(home()) {
        let mut otras: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with(".codex-")))
            .collect();
        otras.sort();
        codex_dirs.extend(otras);
    }
    for (k, cx) in codex_dirs.into_iter().enumerate() {
        if !cx.exists() {
            continue;
        }
        let sesion = cx.join("auth.json").exists();
        let id = if k == 0 { "codex".to_string() } else { format!("codex:{}", cx.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()) };
        out.push(Cuenta {
            id,
            prov: Prov::Codex,
            nombre: nombre_propio(&cx).unwrap_or_else(|| if k == 0 { "Codex".into() } else { "Codex (otra cuenta)".into() }),
            detalle: if sesion { "Sesión iniciada".into() } else { "OpenAI".into() },
            dir: cx,
            color: 0,
            visible: true,
            principal: false,
        });
    }
    // Colores por defecto: Claude naranja, Codex verde, las demás de la paleta. Luego, lo elegido.
    let mut next = 2;
    for c in out.iter_mut() {
        c.color = match (c.prov, c.principal) {
            (Prov::Claude, true) => PALETA[0],
            (Prov::Codex, _) => PALETA[1],
            _ => {
                let col = PALETA[next % PALETA.len()];
                next += 1;
                col
            }
        };
        if let Some((_, vis, col)) = prefs.cuentas.iter().find(|(id, _, _)| *id == c.id) {
            c.visible = *vis;
            c.color = *col;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Codex
// ---------------------------------------------------------------------------------------------

/// Estado de la lectura de Codex (entre vueltas del hilo).
#[derive(Default)]
pub struct CodexState {
    last_api: Option<Instant>,
    last: Option<Uso>,
}

fn pct(v: &Value) -> Option<u32> {
    v.as_f64().map(|p| p.round().clamp(0.0, 100.0) as u32)
}

/// Un límite de Codex: (%, minutos de la ventana, reinicio en segundos Unix).
fn codex_lim(o: &Value, now: i64) -> Option<(u32, i64, i64)> {
    let p = pct(o.get("used_percent")?)?;
    let mins = o
        .get("window_minutes")
        .and_then(|x| x.as_i64())
        .or_else(|| o.get("limit_window_seconds").and_then(|x| x.as_i64()).map(|s| s / 60))
        .unwrap_or(0);
    let reset = o
        .get("resets_at")
        .or_else(|| o.get("reset_at"))
        .and_then(|x| x.as_i64())
        .or_else(|| o.get("resets_in_seconds").or_else(|| o.get("reset_after_seconds")).and_then(|x| x.as_i64()).map(|s| now + s))
        .unwrap_or(0);
    Some((p, mins, reset))
}

/// Reparte las ventanas por su duración (no por su posición: cambia según el plan).
fn codex_uso(lims: Vec<(u32, i64, i64)>) -> Uso {
    let mut u = Uso::default();
    for (p, mins, reset) in lims {
        let txt = if reset > 0 { crate::usage::reset_txt(reset, mins > 24 * 60) } else { String::new() };
        let l = Lim { pct: p, resets: txt };
        if mins > 0 && mins <= 24 * 60 {
            u.session = Some(l);
        } else {
            u.week = Some(l);
        }
    }
    u
}

/// Últimos límites que Codex dejó escritos en sus registros de sesión.
fn codex_from_logs(dir: &Path) -> Option<Uso> {
    fn newest(dir: &Path, best: &mut Option<(SystemTime, PathBuf)>, depth: u8) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() && depth < 4 {
                newest(&p, best, depth + 1);
            } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
                let m = md.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(t, _)| m > *t) {
                    *best = Some((m, p));
                }
            }
        }
    }
    let mut best = None;
    newest(&dir.join("sessions"), &mut best, 0);
    let (_, file) = best?;
    // Solo el final del archivo: ahí está lo último.
    let text = crate::activity::tail(&file, 512 * 1024)?;
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    for line in text.lines().rev() {
        if !line.contains("rate_limits") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let rl = v.get("payload").and_then(|p| p.get("rate_limits")).or_else(|| v.get("rate_limits"));
        let Some(rl) = rl else { continue };
        let lims: Vec<_> = ["primary", "secondary"].iter().filter_map(|k| rl.get(*k).and_then(|o| codex_lim(o, now))).collect();
        if !lims.is_empty() {
            return Some(codex_uso(lims));
        }
    }
    None
}

/// Límites desde el servicio de uso de Codex (el mismo que consulta la app), con su inicio de sesión.
fn codex_from_api(dir: &Path) -> Result<Uso, String> {
    let auth = json(&dir.join("auth.json")).ok_or("sin auth.json")?;
    let tokens = auth.get("tokens").ok_or("sin tokens")?;
    let access = tokens.get("access_token").and_then(|t| t.as_str()).ok_or("sin token")?;
    let account = tokens.get("account_id").and_then(|t| t.as_str()).unwrap_or("");
    let mut headers = format!("Authorization: Bearer {access}\r\nUser-Agent: codex_cli_rs\r\nAccept: application/json\r\n");
    if !account.is_empty() {
        headers.push_str(&format!("ChatGPT-Account-Id: {account}\r\n"));
    }
    let r = crate::usage::https("GET", "chatgpt.com", "/backend-api/wham/usage", &headers, None)?;
    if r.status == 401 || r.status == 403 {
        return Err("Abre Codex para renovar su sesión".into());
    }
    if r.status != 200 {
        return Err(format!("OpenAI respondió {}", r.status));
    }
    let v: Value = serde_json::from_slice(&r.body).map_err(|_| "respuesta ilegible".to_string())?;
    let rl = v.get("rate_limit").ok_or("sin límites")?;
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let lims: Vec<_> = ["primary_window", "secondary_window"].iter().filter_map(|k| rl.get(*k).and_then(|o| codex_lim(o, now))).collect();
    Ok(codex_uso(lims))
}

impl CodexState {
    pub fn leer(&mut self, dir: &Path) -> Uso {
        let has_auth = dir.join("auth.json").exists();
        // El servicio, como mucho cada 5 min; entre medias, lo último que se supo.
        if has_auth && self.last_api.is_none_or(|t| t.elapsed().as_secs() >= 300) {
            self.last_api = Some(Instant::now());
            match codex_from_api(dir) {
                Ok(u) => self.last = Some(u),
                Err(e) => {
                    if let Some(u) = codex_from_logs(dir) {
                        self.last = Some(u);
                    } else {
                        self.last = Some(Uso { aviso: Some(e), ..Default::default() });
                    }
                }
            }
        } else if !has_auth {
            self.last = Some(codex_from_logs(dir).unwrap_or(Uso {
                aviso: Some("Sin sesión de Codex en este PC: entra con «codex login»".into()),
                ..Default::default()
            }));
        }
        self.last.clone().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn limites_de_codex_por_duracion() {
        // Da igual en qué orden vengan: la de 5 h es la sesión y la de 7 días, la semana.
        let a = codex_lim(&json!({ "used_percent": 41.6, "window_minutes": 10080 }), 0).unwrap();
        let b = codex_lim(&json!({ "used_percent": 7, "limit_window_seconds": 18000 }), 0).unwrap();
        let u = codex_uso(vec![a, b]);
        assert_eq!(u.session.unwrap().pct, 7);
        assert_eq!(u.week.unwrap().pct, 42);
        assert!(codex_lim(&json!({}), 0).is_none());
    }
}
