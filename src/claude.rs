//! Uso y límites de Claude.
//!
//! Un hilo reúne cada minuto lo de cada cuenta visible (`usage.rs` para Claude, `cuentas.rs` para
//! Codex), lo deja en memoria compartida y avisa al dock con `WM_CLAUDE`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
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
    /// Si al ritmo actual se llega al 100 % antes del reinicio: cuándo.
    pub eta: Option<String>,
    /// Si no se llega: % estimado al reiniciar.
    pub projected: Option<u32>,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)] // algunos campos se guardan para futuras vistas
pub struct Usage {
    pub session: Option<Limit>,
    pub week: Option<Limit>,
    pub plan: Option<String>,
    pub error: Option<String>,
    pub today_tokens: u64,
    pub today_msgs: u64,
    pub week_tokens: u64,
    pub week_msgs: u64,
    pub cache_today: u64,
    pub updated: String,
    /// Tokens de los últimos 7 días; el último es hoy.
    pub days: Vec<u64>,
    pub models: Vec<(String, u64)>,
    /// Límites semanales por modelo, p. ej. ("Fable", 69).
    pub scoped: Vec<(String, u32)>,
    /// Reparto del uso semanal por producto, en % del límite.
    pub breakdown: Vec<(String, u32)>,
    pub credits: Option<String>,
    /// Restablecimientos gratis: (tipo, cuántos quedan, caducidad).
    pub resets: Vec<(String, u32, String)>,
    /// Si los límites son los últimos guardados (Anthropic no respondió): hora de esos datos.
    pub stale_at: Option<String>,
    /// Detalle de los últimos 7 días; el último es hoy.
    pub day_detail: Vec<Day>,
    /// Semana del plan: 7 tramos de 24 h desde el último reinicio semanal.
    pub plan_days: Vec<Day>,
    /// Toda la semana del plan junta.
    pub plan_total: Day,
}

/// Lo gastado en un día concreto.
#[derive(Clone, Debug, Default)]
pub struct Day {
    /// Fecha `AAAA-MM-DD`.
    pub date: String,
    pub tokens: u64,
    pub msgs: u64,
    pub models: Vec<(String, u64)>,
    pub projects: Vec<(String, u64)>,
    /// Letra del día de la semana (L, M, X...).
    pub dow: String,
    /// Tramo aún por llegar (semana del plan).
    pub future: bool,
    /// Tramo en curso.
    pub current: bool,
}

fn parse_day(x: &Value) -> Day {
    let list = |k: &str| -> Vec<(String, u64)> {
        x.get(k)
            .and_then(|l| l.as_array())
            .map(|l| l.iter().filter_map(|p| Some((p.get(0)?.as_str()?.to_string(), p.get(1)?.as_u64()?))).collect())
            .unwrap_or_default()
    };
    let st = |k: &str| x.get(k).and_then(|d| d.as_str()).unwrap_or("").to_string();
    let b = |k: &str| x.get(k).and_then(|d| d.as_bool()).unwrap_or(false);
    Day {
        date: st("d"),
        tokens: x.get("t").and_then(|t| t.as_u64()).unwrap_or(0),
        msgs: x.get("msgs").and_then(|t| t.as_u64()).unwrap_or(0),
        models: list("models"),
        projects: list("projects"),
        dow: st("dow"),
        future: b("future"),
        current: b("current"),
    }
}

pub type Shared = Arc<Mutex<Option<Usage>>>;

fn parse(v: &Value) -> Result<Usage, String> {
    let lim = |k: &str| -> Option<Limit> {
        let o = v.get("limits")?.get(k)?;
        Some(Limit {
            pct: o.get("pct")?.as_f64()? as u32,
            resets: o.get("resetsTxt").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            eta: o.get("etaTxt").and_then(|x| x.as_str()).map(String::from),
            projected: o.get("projected").and_then(|x| x.as_u64()).map(|x| x as u32),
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
        week_msgs: n("week", "msgs"),
        cache_today: n("today", "cache"),
        updated: v.get("updated").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        days: v.get("days").and_then(|d| d.as_array()).map(|a| a.iter().map(|x| x.get("t").and_then(|t| t.as_u64()).unwrap_or(0)).collect()).unwrap_or_default(),
        models: v
            .get("models")
            .and_then(|d| d.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|m| Some((m.get(0)?.as_str()?.trim_start_matches("claude-").to_string(), m.get(1)?.as_u64()?)))
                    .collect()
            })
            .unwrap_or_default(),
        scoped: pairs(v, "scoped"),
        breakdown: pairs(v, "breakdown"),
        day_detail: v.get("days").and_then(|d| d.as_array()).map(|a| a.iter().map(parse_day).collect()).unwrap_or_default(),
        plan_days: v
            .get("planWeek")
            .and_then(|w| w.get("days"))
            .and_then(|d| d.as_array())
            .map(|a| a.iter().map(parse_day).collect())
            .unwrap_or_default(),
        plan_total: v.get("planWeek").and_then(|w| w.get("total")).map(parse_day).unwrap_or_default(),
        resets: v
            .get("limits")
            .and_then(|l| l.get("resets"))
            .and_then(|a| a.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        Some((
                            r.get("name")?.as_str()?.to_string(),
                            r.get("count")?.as_u64()? as u32,
                            r.get("expires").and_then(|e| e.as_str()).unwrap_or("").to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default(),
        stale_at: v
            .get("limits")
            .filter(|l| l.get("stale").is_some())
            .map(|l| l.get("at").and_then(|a| a.as_str()).unwrap_or("antes").to_string()),
        credits: v.get("limits").and_then(|l| l.get("creditsTxt")).and_then(|x| x.as_str()).map(String::from),
    })
}

fn pairs(v: &Value, key: &str) -> Vec<(String, u32)> {
    v.get("limits")
        .and_then(|l| l.get(key))
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| Some((x.get("name")?.as_str()?.to_string(), x.get("pct")?.as_u64()? as u32)))
                .collect()
        })
        .unwrap_or_default()
}

/// Claude activado en Configuración. Apagado, el hilo no lee archivos ni pregunta a Anthropic.
static ENABLED: AtomicBool = AtomicBool::new(true);
/// Para despertar el hilo al volver a activarlo (sin esperar al minuto).
static WAKE: Mutex<Option<Sender<()>>> = Mutex::new(None);

pub fn set_enabled(on: bool) {
    let was = ENABLED.swap(on, Ordering::Relaxed);
    if on && !was {
        if let Some(tx) = WAKE.lock().ok().and_then(|g| g.clone()) {
            let _ = tx.send(());
        }
    }
}

/// Hilo que actualiza los datos cada minuto y avisa a la ventana del dock. Los límites del plan se
/// piden a Anthropic como mucho cada 5 min (ver `usage.rs`).
pub fn spawn(hwnd: HWND, shared: Shared) {
    let raw = hwnd.0 as isize;
    let (tx, rx) = channel::<()>();
    if let Ok(mut g) = WAKE.lock() {
        *g = Some(tx);
    }
    std::thread::spawn(move || {
        let mut collector = crate::usage::Collector::new();
        let mut others: std::collections::HashMap<String, crate::usage::Collector> = Default::default();
        // Un estado por cuenta: con dos de Codex, una enseñaba los límites de la otra.
        let mut codex: std::collections::HashMap<String, crate::cuentas::CodexState> = Default::default();
        let mut primera = true;
        loop {
            if !ENABLED.load(Ordering::Relaxed) {
                let _ = rx.recv_timeout(Duration::from_secs(3600));
                continue;
            }
            let v = collector.collect();
            let u = parse(&v).unwrap_or_else(|e| Usage { error: Some(e), ..Default::default() });
            if let Ok(mut g) = shared.lock() {
                *g = Some(u);
            }
            // Las demás cuentas visibles (otras de Claude y Codex): cada una con lo suyo.
            let mut usos = Vec::new();
            for c in crate::cuentas::buscar().into_iter().filter(|c| c.visible && !c.principal) {
                let uso = match c.prov {
                    crate::cuentas::Prov::Codex => codex.entry(c.id.clone()).or_default().leer(&c.dir),
                    crate::cuentas::Prov::Claude => {
                        let col = others.entry(c.id.clone()).or_insert_with(|| {
                            let file = format!("ultimos_limites_{}.json", c.id.replace([':', '\\', '/'], "_"));
                            crate::usage::Collector::for_dir(c.dir.clone(), &file)
                        });
                        let u = parse(&col.collect()).unwrap_or_default();
                        let lim = |l: &Option<Limit>| l.as_ref().map(|l| crate::cuentas::Lim { pct: l.pct, resets: l.resets.clone() });
                        crate::cuentas::Uso { session: lim(&u.session), week: lim(&u.week), aviso: u.error.clone().filter(|_| u.session.is_none()) }
                    }
                };
                usos.push((c.id, uso));
            }
            if let Ok(mut g) = crate::cuentas::USOS.lock() {
                *g = usos;
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as _)), WM_CLAUDE, WPARAM(0), LPARAM(0));
            }
            if std::mem::take(&mut primera) {
                // La primera vez se leen las transcripciones de toda la semana.
                crate::sysinfo::soltar_montones();
            }
            let _ = rx.recv_timeout(Duration::from_secs(60));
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
