//! Uso de Claude, calculado dentro de liquid-shell (sin servicios aparte).
//!
//! - Transcripciones de Claude Code (`~/.claude/projects/**/*.jsonl`): tokens por día, proyecto y
//!   modelo, y la semana del plan. Se leen de forma incremental: de cada archivo solo lo nuevo.
//! - Límites del plan (sesión 5 h, semana, restablecimientos gratis): se consultan a Anthropic con
//!   el inicio de sesión de Claude Code (`~/.claude/.credentials.json`), que se renueva cuando
//!   caduca. Como mucho una consulta cada 5 min (Anthropic admite unas 30 por hora).
//! - Los últimos límites buenos se guardan en `%APPDATA%\liquid-shell\ultimos_limites.json` para
//!   mostrarlos al arrancar o si no hay conexión.
//!
//! El resultado tiene la misma forma JSON que daba el antiguo servicio de Python, así que el resto
//! del programa no cambia.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime,
};
use windows::core::{HSTRING, PCWSTR};

const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const TOKEN_HOSTS: [&str; 2] = ["console.anthropic.com", "platform.claude.com"];
const LIMITS_EVERY: u64 = 300;
const DOW_LETTER: [&str; 7] = ["D", "L", "M", "X", "J", "V", "S"]; // 0 = domingo
const DOW_SHORT: [&str; 7] = ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"];
const MONTHS: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];

// ---------------------------------------------------------------------------------------------
// Fechas (segundos Unix en UTC; la hora local la calcula Windows con su zona horaria)
// ---------------------------------------------------------------------------------------------

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn st_to_unix(st: &SYSTEMTIME) -> i64 {
    let mut ft = FILETIME::default();
    unsafe {
        let _ = SystemTimeToFileTime(st, &mut ft);
    }
    let t = ((ft.dwHighDateTime as i64) << 32) | ft.dwLowDateTime as i64;
    t / 10_000_000 - 11_644_473_600
}

fn unix_to_st(t: i64) -> SYSTEMTIME {
    let v = (t + 11_644_473_600) * 10_000_000;
    let ft = FILETIME { dwLowDateTime: v as u32, dwHighDateTime: (v >> 32) as u32 };
    let mut st = SYSTEMTIME::default();
    unsafe {
        let _ = FileTimeToSystemTime(&ft, &mut st);
    }
    st
}

/// Hora local de un instante.
fn local(t: i64) -> SYSTEMTIME {
    let utc = unix_to_st(t);
    let mut loc = SYSTEMTIME::default();
    unsafe {
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut loc);
    }
    loc
}

/// Instante de una hora local.
fn from_local(st: &SYSTEMTIME) -> i64 {
    let mut utc = SYSTEMTIME::default();
    unsafe {
        let _ = TzSpecificLocalTimeToSystemTime(None, st, &mut utc);
    }
    st_to_unix(&utc)
}

fn local_midnight(t: i64) -> i64 {
    let mut st = local(t);
    st.wHour = 0;
    st.wMinute = 0;
    st.wSecond = 0;
    st.wMilliseconds = 0;
    from_local(&st)
}

fn date_key(t: i64) -> String {
    let st = local(t);
    format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
}

fn hm(t: i64) -> String {
    let st = local(t);
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}

/// "22:30" o "mar 14:00".
pub(crate) fn reset_txt(t: i64, with_day: bool) -> String {
    let st = local(t);
    let h = format!("{:02}:{:02}", st.wHour, st.wMinute);
    if with_day { format!("{} {h}", DOW_SHORT[st.wDayOfWeek as usize % 7]) } else { h }
}

/// Fecha ISO 8601 ("2026-12-12T21:30:00.38+00:00", "...Z") -> segundos Unix.
fn parse_iso(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |a: usize, l: usize| s.get(a..a + l)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0, 4)?, n(5, 2)?, n(8, 2)?, n(11, 2)?, n(14, 2)?, n(17, 2)?);
    // Zona: lo que sigue a los segundos (y fracciones).
    let mut i = 19;
    while i < b.len() && (b[i] == b'.' || b[i].is_ascii_digit()) {
        i += 1;
    }
    let off = match b.get(i) {
        Some(b'+') | Some(b'-') => {
            let sign = if b[i] == b'+' { 1 } else { -1 };
            let oh = s.get(i + 1..i + 3)?.parse::<i64>().ok()?;
            let om = s.get(i + 4..i + 6).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
            sign * (oh * 3600 + om * 60)
        }
        _ => 0,
    };
    // Días desde 1970 (algoritmo de Howard Hinnant).
    let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + se - off)
}

// ---------------------------------------------------------------------------------------------
// HTTPS con WinHTTP (parte de Windows)
// ---------------------------------------------------------------------------------------------

pub(crate) struct Resp {
    pub status: u32,
    pub body: Vec<u8>,
    pub retry_after: Option<u64>,
}

struct H(*mut core::ffi::c_void);
impl Drop for H {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

pub(crate) fn https(method: &str, host: &str, path: &str, headers: &str, body: Option<&[u8]>) -> Result<Resp, String> {
    unsafe {
        let s = H(WinHttpOpen(&HSTRING::from("liquid-shell"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if s.0.is_null() {
            return Err("sin conexión".into());
        }
        let _ = WinHttpSetTimeouts(s.0, 10_000, 10_000, 15_000, 20_000);
        let c = H(WinHttpConnect(s.0, &HSTRING::from(host), 443, 0));
        if c.0.is_null() {
            return Err("sin conexión".into());
        }
        let r = H(WinHttpOpenRequest(c.0, &HSTRING::from(method), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if r.0.is_null() {
            return Err("sin conexión".into());
        }
        let hdr: Vec<u16> = headers.encode_utf16().collect();
        let (ptr, len) = match body {
            Some(b) => (Some(b.as_ptr() as *const core::ffi::c_void), b.len() as u32),
            None => (None, 0),
        };
        WinHttpSendRequest(r.0, Some(&hdr), ptr, len, len, 0).map_err(|_| "sin conexión".to_string())?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|_| "sin respuesta".to_string())?;
        let mut status = 0u32;
        let mut sz = 4u32;
        let mut idx = 0u32;
        let _ = WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as _), &mut sz, &mut idx);
        let mut retry = 0u32;
        let mut sz = 4u32;
        let mut idx = 0u32;
        let retry_after = WinHttpQueryHeaders(r.0, WINHTTP_QUERY_RETRY_AFTER | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut retry as *mut u32 as _), &mut sz, &mut idx)
            .ok()
            .map(|_| retry as u64);
        let mut out = Vec::new();
        loop {
            let mut avail = 0u32;
            // Un corte a medias es un error: antes se daba por buena la respuesta incompleta (y un
            // instalador a medio descargar se llegaba a abrir).
            WinHttpQueryDataAvailable(r.0, &mut avail).map_err(|_| "se cortó la conexión".to_string())?;
            if avail == 0 {
                break;
            }
            let mut buf = vec![0u8; avail as usize];
            let mut read = 0u32;
            WinHttpReadData(r.0, buf.as_mut_ptr() as _, avail, &mut read).map_err(|_| "se cortó la conexión".to_string())?;
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
        }
        Ok(Resp { status, body: out, retry_after })
    }
}

// ---------------------------------------------------------------------------------------------
// Transcripciones de Claude Code
// ---------------------------------------------------------------------------------------------

/// Un mensaje con su gasto. Hay decenas de miles en una semana, así que ocupa lo mínimo (32 bytes):
/// el identificador es un resumen (0 = no tiene) y los nombres, su número en `Nombres`.
#[derive(Clone)]
struct Rec {
    key: u64,
    /// Segundos Unix.
    ts: u32,
    inp: u32,
    out: u32,
    cache: u32,
    model: u16,
    project: u16,
}

#[derive(Default)]
struct FileCache {
    offset: u64,
    recs: Vec<Rec>,
}

/// Nombres de modelos y proyectos ya vistos, para no repetir cada uno miles de veces en memoria.
#[derive(Default)]
struct Nombres {
    numeros: HashMap<Arc<str>, u16>,
    textos: Vec<Arc<str>>,
    /// Carpeta de transcripciones → (carpeta de trabajo → proyecto).
    proyectos: HashMap<String, HashMap<String, u16>>,
}

impl Nombres {
    fn numero(&mut self, t: &str) -> u16 {
        if let Some(n) = self.numeros.get(t) {
            return *n;
        }
        // Más de 65 000 nombres distintos no los hay: los que sobraran irían con el último.
        let Ok(n) = u16::try_from(self.textos.len()) else { return u16::MAX };
        let a: Arc<str> = t.into();
        self.textos.push(a.clone());
        self.numeros.insert(a, n);
        n
    }

    fn texto(&self, n: u16) -> &str {
        self.textos.get(n as usize).map_or("?", |t| t)
    }

    fn proyecto(&mut self, cwd: &str, folder: &str) -> u16 {
        if let Some(p) = self.proyectos.get(folder).and_then(|m| m.get(cwd)) {
            return *p;
        }
        let p = self.numero(&project_name(cwd, folder));
        self.proyectos.entry(folder.to_string()).or_default().insert(cwd.to_string(), p);
        p
    }
}

/// Nombre del proyecto: la carpeta en la que se abrió la sesión (Claude Code guarda cada proyecto
/// en `~/.claude/projects/<ruta con guiones>`). Así `vidrio\src` cuenta como vidrio, y una sesión
/// que empezó en un espacio temporal y luego se movió de carpeta, también.
fn project_name(cwd: &str, folder: &str) -> String {
    if folder.contains("scratch-workspaces") {
        return "Espacio temporal".into();
    }
    let enc = |p: &str| p.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>().to_lowercase();
    let mut p = Path::new(cwd.trim_end_matches(['\\', '/']));
    loop {
        if enc(&p.to_string_lossy()) == folder.to_lowercase() {
            return p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned());
        }
        match p.parent() {
            Some(q) if q != p && !q.as_os_str().is_empty() => p = q,
            _ => break,
        }
    }
    folder.rsplit('-').next().filter(|s| !s.is_empty()).unwrap_or("?").to_string()
}

fn parse_line(line: &str, folder: &str, nombres: &mut Nombres) -> Option<Rec> {
    if !line.contains("\"usage\"") {
        return None;
    }
    let o: Value = serde_json::from_str(line).ok()?;
    let msg = o.get("message")?;
    let u = msg.get("usage")?;
    let ts = parse_iso(o.get("timestamp")?.as_str()?)?;
    let num = |k: &str| u.get(k).and_then(|x| x.as_u64()).unwrap_or(0).min(u32::MAX as u64) as u32;
    let id = msg.get("id").and_then(|x| x.as_str());
    let rq = o.get("requestId").and_then(|x| x.as_str());
    let key = if id.is_none() && rq.is_none() { 0 } else { resumen(id.unwrap_or(""), rq.unwrap_or("")).max(1) };
    Some(Rec {
        key,
        ts: u32::try_from(ts).ok()?,
        model: nombres.numero(msg.get("model").and_then(|x| x.as_str()).unwrap_or("?").trim_start_matches("claude-")),
        project: nombres.proyecto(o.get("cwd").and_then(|x| x.as_str()).unwrap_or(""), folder),
        inp: num("input_tokens"),
        out: num("output_tokens"),
        cache: num("cache_creation_input_tokens").saturating_add(num("cache_read_input_tokens")),
    })
}

fn resumen(id: &str, rq: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    (id, rq).hash(&mut h);
    h.finish()
}

fn walk_jsonl(dir: &Path, cutoff: SystemTime, out: &mut Vec<(PathBuf, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            walk_jsonl(&p, cutoff, out);
        } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") && md.modified().map(|m| m >= cutoff).unwrap_or(false) {
            out.push((p, md.len()));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Estado
// ---------------------------------------------------------------------------------------------

pub struct Collector {
    /// Carpeta de configuración de Claude Code de esta cuenta (`~/.claude` o la de
    /// `CLAUDE_CONFIG_DIR` de otra cuenta).
    dir: PathBuf,
    /// Dónde se guardan los últimos límites buenos de esta cuenta.
    cache: PathBuf,
    files: HashMap<PathBuf, FileCache>,
    nombres: Nombres,
    /// Últimas cuentas hechas y para qué día, semana y tramo: sin nada nuevo escrito, valen las mismas.
    hechas: Option<((i64, i64, i64), Value)>,
    limits: Option<Value>,
    limits_at: Option<Instant>,
    limits_wait: u64,
    good: Option<Value>,
    /// Última renovación rechazada: cuándo, el aviso y la fecha del archivo de sesión.
    refresh_fail: Option<(Instant, String, Option<SystemTime>)>,
}

fn config_dir() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("liquid-shell")
}

/// Acceso guardado, si es distinto del que caducó y sigue siendo válido.
fn token_nuevo(creds: &Value, caducado: &str) -> Option<String> {
    let o = creds.get("claudeAiOauth")?;
    let t = o.get("accessToken")?.as_str()?;
    let vale = o.get("expiresAt").and_then(|e| e.as_f64()).is_none_or(|e| e / 1000.0 > (now() + 60) as f64);
    (t != caducado && !t.is_empty() && vale).then(|| t.to_string())
}

impl Collector {
    /// La cuenta de siempre (`~/.claude`).
    pub fn new() -> Self {
        Self::for_dir(PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(".claude"), "ultimos_limites.json")
    }

    /// Una cuenta concreta: su carpeta de Claude Code y el nombre del archivo de últimos límites.
    pub fn for_dir(dir: PathBuf, cache_name: &str) -> Self {
        let cache = config_dir().join(cache_name);
        let good = std::fs::read_to_string(&cache).ok().and_then(|t| serde_json::from_str(&t).ok());
        Self { dir, cache, files: HashMap::new(), nombres: Nombres::default(), hechas: None, limits: None, limits_at: None, limits_wait: LIMITS_EVERY, good, refresh_fail: None }
    }

    fn creds_path(&self) -> PathBuf {
        self.dir.join(".credentials.json")
    }

    /// Todo junto, con la forma del antiguo servicio.
    pub fn collect(&mut self) -> Value {
        let lim = self.limits();
        let mut v = self.scan(&lim);
        v["limits"] = lim;
        v
    }

    // --- Transcripciones ---------------------------------------------------------------------

    /// Lee lo que se haya escrito desde la última vez. Devuelve si ha cambiado algo.
    fn refresh_files(&mut self) -> bool {
        let root = self.dir.join("projects");
        let cutoff = SystemTime::now() - Duration::from_secs(8 * 86_400);
        let viejo = now() - 9 * 86_400;
        let mut found = Vec::new();
        walk_jsonl(&root, cutoff, &mut found);
        let alive: HashSet<PathBuf> = found.iter().map(|(p, _)| p.clone()).collect();
        let antes = self.files.len();
        self.files.retain(|p, _| alive.contains(p));
        let mut cambio = self.files.len() != antes;
        let mut linea = Vec::new();
        for (path, len) in found {
            let folder = path
                .strip_prefix(&root)
                .ok()
                .and_then(|r| r.components().next())
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .unwrap_or_default();
            let fc = self.files.entry(path.clone()).or_default();
            // Lo de hace más de 8 días ya no sale en ningún sitio.
            fc.recs.retain(|r| r.ts as i64 >= viejo);
            if len < fc.offset {
                *fc = FileCache::default(); // el archivo se rehízo
            }
            if len == fc.offset {
                continue;
            }
            let Ok(mut f) = std::fs::File::open(&path) else { continue };
            if f.seek(SeekFrom::Start(fc.offset)).is_err() {
                continue;
            }
            cambio = true;
            // Línea a línea: hay transcripciones de cientos de MB y leerlas enteras llenaba la memoria.
            let mut f = BufReader::with_capacity(64 * 1024, f);
            loop {
                linea.clear();
                // La última línea puede estar a medio escribir: se deja para la próxima vez.
                match f.read_until(b'\n', &mut linea) {
                    Ok(n) if n > 0 && linea.ends_with(b"\n") => fc.offset += n as u64,
                    _ => break,
                }
                if let Some(r) = parse_line(&String::from_utf8_lossy(&linea), &folder, &mut self.nombres) {
                    fc.recs.push(r);
                }
            }
            fc.recs.shrink_to_fit();
        }
        cambio
    }

    fn scan(&mut self, lim: &Value) -> Value {
        let cambio = self.refresh_files();
        let t_now = now();
        let today0 = local_midnight(t_now);
        // Últimos 7 días naturales.
        let week0 = local_midnight(today0 - 6 * 86_400 + 3600);
        let day_keys: Vec<String> = (0..7).map(|i| date_key(week0 + i * 86_400 + 3 * 3600)).collect();
        // Medianoche local de cada uno (con el cambio de hora un día no dura 24 h) y la de mañana.
        let inicios: Vec<i64> = (0..8).map(|i| local_midnight(week0 + i * 86_400 + 3 * 3600)).collect();
        // Semana del plan: del último reinicio semanal, en 7 tramos de 24 h.
        let wstart = lim
            .get("week")
            .and_then(|w| w.get("resetsAt"))
            .and_then(|r| r.as_str())
            .and_then(parse_iso)
            .map(|end| end - 7 * 86_400)
            .filter(|s| *s <= t_now)
            .unwrap_or(week0);
        let para = (today0, wstart, (t_now - wstart).div_euclid(86_400));
        if let Some((_, v)) = self.hechas.as_ref().filter(|(p, _)| !cambio && *p == para) {
            let mut v = v.clone();
            v["updated"] = json!(hm(t_now));
            return v;
        }

        #[derive(Default)]
        struct Agg {
            t: u64,
            msgs: u64,
            models: HashMap<u16, u64>,
            projects: HashMap<u16, u64>,
        }
        impl Agg {
            fn add(&mut self, r: &Rec) {
                let n = r.inp as u64 + r.out as u64;
                self.t += n;
                self.msgs += 1;
                *self.models.entry(r.model).or_default() += n;
                *self.projects.entry(r.project).or_default() += n;
            }
        }
        let nombres = &self.nombres;
        let top = |m: &HashMap<u16, u64>, n: usize| {
            let mut v: Vec<(&u16, &u64)> = m.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            Value::Array(v.into_iter().take(n).map(|(k, x)| json!([nombres.texto(*k), x])).collect())
        };

        let mut seen: HashSet<u64> = HashSet::new();
        let mut plan: Vec<Agg> = (0..7).map(|_| Agg::default()).collect();
        let mut days: Vec<Agg> = (0..7).map(|_| Agg::default()).collect();
        let (mut ti, mut to, mut tc, mut tm) = (0u64, 0u64, 0u64, 0u64);
        let (mut wi, mut wo, mut wc, mut wm) = (0u64, 0u64, 0u64, 0u64);
        let mut models_today: HashMap<u16, u64> = HashMap::new();
        let mut sessions_today = 0usize;
        for fc in self.files.values() {
            let mut used_today = false;
            for r in &fc.recs {
                if r.key != 0 && !seen.insert(r.key) {
                    continue;
                }
                let bi = (r.ts as i64 - wstart).div_euclid(86_400);
                if (0..7).contains(&bi) {
                    plan[bi as usize].add(r);
                }
                let Some(di) = dia_de(&inicios, r.ts as i64) else { continue };
                days[di].add(r);
                wi += r.inp as u64;
                wo += r.out as u64;
                wc += r.cache as u64;
                wm += 1;
                if di == 6 {
                    ti += r.inp as u64;
                    to += r.out as u64;
                    tc += r.cache as u64;
                    tm += 1;
                    *models_today.entry(r.model).or_default() += r.inp as u64 + r.out as u64;
                    used_today = true;
                }
            }
            if used_today {
                sessions_today += 1;
            }
        }

        let mut total = Agg::default();
        let plan_days: Vec<Value> = plan
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let st = wstart + i as i64 * 86_400;
                let l = local(st);
                total.t += b.t;
                total.msgs += b.msgs;
                for (k, v) in &b.models {
                    *total.models.entry(*k).or_default() += v;
                }
                for (k, v) in &b.projects {
                    *total.projects.entry(*k).or_default() += v;
                }
                json!({
                    "d": date_key(st),
                    "dow": DOW_LETTER[l.wDayOfWeek as usize % 7],
                    "label": format!("{} {}", DOW_LETTER[l.wDayOfWeek as usize % 7], hm(st)),
                    "future": st > t_now,
                    "current": st <= t_now && t_now < st + 86_400,
                    "t": b.t, "msgs": b.msgs, "models": top(&b.models, 4), "projects": top(&b.projects, 5),
                })
            })
            .collect();
        let days_v: Vec<Value> = days
            .iter()
            .zip(&day_keys)
            .map(|(b, k)| json!({ "d": k, "t": b.t, "msgs": b.msgs, "models": top(&b.models, 4), "projects": top(&b.projects, 5) }))
            .collect();
        let v = json!({
            "planWeek": {
                "days": plan_days,
                "total": { "t": total.t, "msgs": total.msgs, "models": top(&total.models, 4), "projects": top(&total.projects, 5) },
            },
            "updated": hm(t_now),
            "today": { "in": ti, "out": to, "cache": tc, "msgs": tm },
            "week": { "in": wi, "out": wo, "cache": wc, "msgs": wm },
            "sessionsToday": sessions_today,
            "days": days_v,
            "models": top(&models_today, 4),
        });
        self.hechas = Some((para, v.clone()));
        v
    }

    // --- Límites -----------------------------------------------------------------------------

    fn limits(&mut self) -> Value {
        if let (Some(v), Some(at)) = (&self.limits, self.limits_at) {
            if at.elapsed().as_secs() < self.limits_wait {
                return v.clone();
            }
        }
        let (mut out, retry) = match self.fetch_limits() {
            Ok(v) => (v, None),
            Err((e, retry)) => (json!({ "session": null, "week": null, "plan": null, "error": e }), retry),
        };
        let error = out.get("error").and_then(|e| e.as_str()).map(String::from);
        match (&error, &self.good) {
            (Some(e), Some(good)) => {
                // Mejor los últimos datos buenos que nada; se reintenta más tarde.
                let mut keep = good.clone();
                keep["stale"] = json!(e);
                self.limits_wait = retry.unwrap_or(120);
                out = keep;
            }
            (None, _) => {
                out["at"] = json!(hm(now()));
                self.good = Some(out.clone());
                let dir = config_dir();
                let _ = std::fs::create_dir_all(&dir);
                let tmp = self.cache.with_extension("json.tmp");
                if std::fs::write(&tmp, out.to_string()).is_ok() {
                    let _ = std::fs::rename(&tmp, &self.cache);
                }
                self.limits_wait = LIMITS_EVERY;
            }
            _ => self.limits_wait = retry.unwrap_or(120),
        }
        self.limits = Some(out.clone());
        self.limits_at = Some(Instant::now());
        out
    }

    fn read_creds(&self) -> Result<Value, String> {
        let t = std::fs::read_to_string(self.creds_path()).map_err(|_| "no se encuentra el login de Claude Code".to_string())?;
        serde_json::from_str(&t).map_err(|_| "login de Claude Code ilegible".to_string())
    }

    /// Renueva el acceso (igual que Claude Code) y lo guarda en el mismo archivo.
    ///
    /// `caducado` es el acceso que no vale. Claude Code también lo renueva por su cuenta: antes de
    /// pedir otro (y después de un rechazo) se mira si ya dejó uno nuevo en el archivo.
    fn refresh_token(&mut self, caducado: &str) -> Result<String, String> {
        let mut full = self.read_creds()?;
        if let Some(t) = token_nuevo(&full, caducado) {
            self.refresh_fail = None;
            return Ok(t);
        }
        let fecha = std::fs::metadata(self.creds_path()).and_then(|m| m.modified()).ok();
        if let Some((at, e, f)) = &self.refresh_fail {
            // Si el archivo cambió, has vuelto a entrar: se prueba ya, sin esperar la media hora.
            if at.elapsed().as_secs() < 1800 && *f == fecha {
                return Err(e.clone());
            }
        }
        let rt = full
            .get("claudeAiOauth")
            .and_then(|o| o.get("refreshToken"))
            .and_then(|r| r.as_str())
            .ok_or("no hay token de renovación")?
            .to_string();
        let payload = json!({ "grant_type": "refresh_token", "refresh_token": rt, "client_id": CLIENT_ID }).to_string();
        let mut last = String::from("renovación fallida");
        for host in TOKEN_HOSTS {
            match https("POST", host, "/v1/oauth/token", "Content-Type: application/json\r\n", Some(payload.as_bytes())) {
                Ok(r) if r.status == 200 => {
                    let tok: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                    let Some(access) = tok.get("access_token").and_then(|a| a.as_str()) else {
                        last = "respuesta sin token".into();
                        continue;
                    };
                    let path = self.creds_path();
                    let bak = path.with_extension("json.bak-liquid-shell");
                    if !bak.exists() {
                        let _ = std::fs::write(&bak, full.to_string());
                    }
                    let o = full.get_mut("claudeAiOauth").and_then(|o| o.as_object_mut()).ok_or("login sin datos")?;
                    o.insert("accessToken".into(), json!(access));
                    if let Some(r) = tok.get("refresh_token").and_then(|x| x.as_str()) {
                        o.insert("refreshToken".into(), json!(r));
                    }
                    if let Some(e) = tok.get("expires_in").and_then(|x| x.as_f64()) {
                        o.insert("expiresAt".into(), json!(((now() as f64 + e) * 1000.0) as i64));
                    }
                    let tmp = path.with_extension("json.tmp-liquid-shell");
                    std::fs::write(&tmp, full.to_string()).map_err(|e| e.to_string())?;
                    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
                    self.refresh_fail = None;
                    return Ok(access.to_string());
                }
                Ok(r) => {
                    last = format!("Anthropic respondió {} al renovar la sesión", r.status);
                    if matches!(r.status, 400 | 401 | 403) {
                        if let Some(t) = self.read_creds().ok().and_then(|c| token_nuevo(&c, caducado)) {
                            self.refresh_fail = None;
                            return Ok(t);
                        }
                        last = "La sesión caducó: abre Claude Code para renovarla".into();
                        break;
                    }
                }
                Err(e) => last = format!("renovación: {e}"),
            }
        }
        self.refresh_fail = Some((Instant::now(), last.clone(), fecha));
        Err(last)
    }

    fn usage_request(token: &str) -> Result<Resp, String> {
        let headers = format!("Authorization: Bearer {token}\r\nanthropic-beta: oauth-2025-04-20\r\nContent-Type: application/json\r\n");
        // cedar_ember=1 añade los restablecimientos gratis (como OpenTokenUsage).
        https("GET", "api.anthropic.com", "/api/oauth/usage?cedar_ember=1", &headers, None)
    }

    fn fetch_limits(&mut self) -> Result<Value, (String, Option<u64>)> {
        let creds = self.read_creds().map_err(|e| (e, None))?;
        let oauth = creds.get("claudeAiOauth").cloned().unwrap_or(Value::Null);
        let plan = oauth.get("subscriptionType").cloned().unwrap_or(Value::Null);
        let mut token = oauth.get("accessToken").and_then(|t| t.as_str()).ok_or(("sin sesión de Claude Code".to_string(), None))?.to_string();
        if let Some(exp) = oauth.get("expiresAt").and_then(|e| e.as_f64()) {
            if exp / 1000.0 < (now() + 60) as f64 {
                token = self.refresh_token(&token).map_err(|e| (e, None))?;
            }
        }
        let mut r = Self::usage_request(&token).map_err(|e| (e, None))?;
        if r.status == 401 {
            token = self.refresh_token(&token).map_err(|e| (e, None))?;
            r = Self::usage_request(&token).map_err(|e| (e, None))?;
        }
        if r.status == 429 {
            return Err(("Anthropic respondió 429".into(), Some(r.retry_after.unwrap_or(0).max(300))));
        }
        if r.status != 200 {
            return Err((format!("Anthropic respondió {}", r.status), None));
        }
        let body: Value = serde_json::from_slice(&r.body).map_err(|_| ("respuesta ilegible".to_string(), None))?;
        Ok(build_limits(&body, plan))
    }
}

/// Día (0 a 6) en el que cae `ts`, según las medianoches que lo delimitan.
fn dia_de(inicios: &[i64], ts: i64) -> Option<usize> {
    inicios.windows(2).position(|w| ts >= w[0] && ts < w[1])
}

fn pick(body: &Value, k: &str, hours: i64) -> Value {
    let Some(v) = body.get(k).filter(|v| v.get("utilization").is_some_and(|u| !u.is_null())) else { return Value::Null };
    let pct = v
        .get("utilization_precise")
        .and_then(|x| x.as_f64())
        .or_else(|| v.get("utilization").and_then(|x| x.as_f64()))
        .unwrap_or(0.0);
    let res = v.get("resets_at").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let end = parse_iso(&res);
    let weekly = k != "five_hour";
    let mut d = json!({
        "pct": pct.round() as i64,
        "resetsAt": res,
        "resetsTxt": end.map(|e| reset_txt(e, weekly)).unwrap_or_else(|| "?".into()),
        "etaTxt": null,
        "projected": null,
    });
    // Ritmo medio desde que empezó la ventana -> cuándo llegarías al 100 %.
    if let Some(end) = end {
        let t = now();
        let start = end - hours * 3600;
        let elapsed = (t - start) as f64;
        let left = (end - t) as f64;
        if pct > 0.5 && elapsed > 600.0 {
            let rate = pct / elapsed;
            let to_full = (100.0 - pct) / rate;
            if to_full < left {
                d["etaTxt"] = json!(reset_txt(t + to_full as i64, hours > 5));
            } else {
                d["projected"] = json!((pct + rate * left).min(100.0).round() as i64);
            }
        }
    }
    d
}

fn build_limits(body: &Value, plan: Value) -> Value {
    let mut out = Map::new();
    out.insert("plan".into(), plan);
    out.insert("session".into(), pick(body, "five_hour", 5));
    out.insert("week".into(), pick(body, "seven_day", 168));
    out.insert("weekOpus".into(), pick(body, "seven_day_opus", 168));
    // Límites semanales por modelo (p. ej. "Fable 69 %").
    let scoped: Vec<Value> = body
        .get("limits")
        .and_then(|l| l.as_array())
        .map(|a| {
            a.iter()
                .filter(|l| l.get("kind").and_then(|k| k.as_str()) == Some("weekly_scoped"))
                .map(|l| {
                    let name = l.pointer("/scope/model/display_name").and_then(|x| x.as_str()).unwrap_or("Modelo");
                    json!({ "name": name, "pct": l.get("percent").and_then(|p| p.as_f64()).unwrap_or(0.0).round() as i64 })
                })
                .collect()
        })
        .unwrap_or_default();
    out.insert("scoped".into(), Value::Array(scoped));
    // Reparto del uso semanal por producto (Claude Code, chats, Cowork...).
    let breakdown: Vec<Value> = body
        .pointer("/seven_day_breakdown/rows")
        .and_then(|r| r.as_array())
        .map(|a| {
            a.iter()
                .filter(|r| r.get("percent_of_limit").and_then(|p| p.as_f64()).unwrap_or(0.0) > 0.0)
                .map(|r| {
                    let name = r.get("display_name").or_else(|| r.get("key")).and_then(|x| x.as_str()).unwrap_or("?");
                    json!({ "name": name, "pct": r.get("percent_of_limit").and_then(|p| p.as_f64()).unwrap_or(0.0).round() as i64 })
                })
                .collect()
        })
        .unwrap_or_default();
    out.insert("breakdown".into(), Value::Array(breakdown));
    // Restablecimientos gratis (cedar_ember.grants).
    let mut resets = Vec::new();
    if let Some(grants) = body.pointer("/cedar_ember/grants").and_then(|g| g.as_array()) {
        for g in grants {
            let st = g.get("status").or_else(|| g.get("state")).and_then(|s| s.as_str()).unwrap_or("").to_lowercase();
            if ["spent", "expired", "paused", "unusable", "used"].contains(&st.as_str())
                || g.get("unusable").and_then(|x| x.as_bool()) == Some(true)
                || g.get("is_usable").and_then(|x| x.as_bool()) == Some(false)
            {
                continue;
            }
            let n = g.get("resets_left").or_else(|| g.get("count")).and_then(|x| x.as_i64()).unwrap_or(1);
            if n <= 0 {
                continue;
            }
            let clears: Vec<String> = match g.get("clears") {
                Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                Some(Value::String(s)) => vec![s.clone()],
                _ => Vec::new(),
            };
            let typ = g.get("type").and_then(|x| x.as_str()).unwrap_or("").to_lowercase();
            let name = if g.get("gives_back_weekly").and_then(|x| x.as_bool()).unwrap_or(false) {
                "Fable"
            } else if typ == "session" {
                "Sesión 5 h"
            } else if typ == "weekly" {
                "Semana"
            } else if typ == "full" {
                "Completo"
            } else if !clears.is_empty() {
                let five = clears.iter().any(|c| c == "five_hour");
                if five && clears.len() > 1 { "Completo" } else if five { "Sesión 5 h" } else { "Semana" }
            } else {
                "Restablecimiento"
            };
            let exp = g
                .get("ends_at")
                .and_then(|x| x.as_str())
                .and_then(parse_iso)
                .map(|t| {
                    let l = local(t);
                    format!("{} {} {}", l.wDay, MONTHS[(l.wMonth as usize).clamp(1, 12) - 1], l.wYear)
                })
                .unwrap_or_default();
            resets.push(json!({ "name": name, "count": n, "expires": exp }));
        }
    }
    out.insert("resets".into(), Value::Array(resets));
    // Créditos de uso extra (se gastan al llegar al límite del plan).
    let ex = body.get("extra_usage").cloned().unwrap_or(Value::Null);
    let used = body.pointer("/spend/used").cloned().unwrap_or(Value::Null);
    let money = |v: &Value| {
        let minor = v.get("amount_minor").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let exp = v.get("exponent").and_then(|x| x.as_i64()).unwrap_or(2) as i32;
        minor / 10f64.powi(exp)
    };
    let cur = used.get("currency").and_then(|c| c.as_str()).unwrap_or("USD").to_string();
    let mut parts = vec![
        if ex.get("is_enabled").and_then(|x| x.as_bool()).unwrap_or(false) { "activados".to_string() } else { "desactivados".to_string() },
        format!("gastado {:.2} {cur}", money(&used)).replace('.', ","),
    ];
    if let Some(m) = ex.get("monthly_limit").filter(|m| !m.is_null()) {
        parts.push(format!("tope mensual {m}"));
    }
    if let Some(bal) = body.pointer("/spend/balance").filter(|b| b.get("amount_minor").is_some_and(|a| !a.is_null())) {
        let c = bal.get("currency").and_then(|c| c.as_str()).unwrap_or(&cur).to_string();
        parts.push(format!("saldo {:.2} {c}", money(bal)).replace('.', ","));
    }
    out.insert("creditsTxt".into(), json!(format!("Créditos extra: {}", parts.join(" · "))));
    let none = out.get("session").is_some_and(|v| v.is_null()) && out.get("week").is_some_and(|v| v.is_null());
    out.insert("error".into(), if none { json!("la respuesta no trae porcentajes") } else { Value::Null });
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn iso() {
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("2026-12-12T21:30:00.382539+00:00"), Some(1_797_111_000));
        assert_eq!(parse_iso("2026-12-12T22:30:00+01:00"), Some(1_797_111_000));
    }

    #[test]
    fn proyecto_de_la_carpeta_de_la_sesion() {
        assert_eq!(project_name("", "C--Users-ana-Desktop-tienda"), "tienda");
        assert_eq!(project_name("x", "algo-scratch-workspaces-1"), "Espacio temporal");
        #[cfg(windows)]
        assert_eq!(project_name(r"C:\Proyectos\mi-web\src", "C--Proyectos-mi-web"), "mi-web");
    }

    #[test]
    fn dias_por_medianoches() {
        let ini = [0, 100, 190, 300]; // el segundo día es más corto (cambio de hora)
        assert_eq!(dia_de(&ini, -1), None);
        assert_eq!(dia_de(&ini, 99), Some(0));
        assert_eq!(dia_de(&ini, 189), Some(1));
        assert_eq!(dia_de(&ini, 190), Some(2));
        assert_eq!(dia_de(&ini, 300), None);
    }

    #[test]
    fn linea_de_transcripcion() {
        let mut n = Nombres::default();
        let l = r#"{"cwd":"","timestamp":"1970-01-01T00:01:00Z","requestId":"r","message":{"id":"m","model":"claude-x","usage":{"input_tokens":3,"output_tokens":4,"cache_read_input_tokens":5}}}"#;
        let r = parse_line(l, "a-tienda", &mut n).unwrap();
        assert_eq!((r.ts, r.inp, r.out, r.cache), (60, 3, 4, 5));
        assert_eq!(n.texto(r.project), "tienda");
        // El «claude-» sobra en los modelos, pero no en un proyecto que se llame así.
        assert_eq!(n.texto(r.model), "x");
        let de_claude = n.proyecto("/a/claude-web", "-a-claude-web");
        assert_eq!(n.texto(de_claude), "claude-web");
        assert_eq!(size_of::<Rec>(), 32);
        assert_eq!(parse_line(l, "a-tienda", &mut n).unwrap().key, r.key);
        assert!(parse_line("{\"usage\"", "a", &mut n).is_none());
    }

    #[test]
    fn sesion_renovada_por_claude_code() {
        let c = |exp: i64| json!({ "claudeAiOauth": { "accessToken": "nuevo", "expiresAt": exp * 1000 } });
        assert_eq!(token_nuevo(&c(now() + 3600), "viejo").as_deref(), Some("nuevo"));
        assert_eq!(token_nuevo(&c(now() - 1), "viejo"), None);
        assert_eq!(token_nuevo(&c(now() + 3600), "nuevo"), None);
    }
}
