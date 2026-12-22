//! Dynamic Island: píldora negra arriba en el centro.
//!
//! - Compacta: Claude trabajando, lo que suena (carátula + ecualizador) o el uso de Claude.
//! - Expandida (ratón encima): música con controles, límites de Claude, actividad,
//!   historial del portapapeles y captura de pantalla.
//! - Avisos: canción nueva, Claude terminado o esperando permiso, límite cerca, texto copiado.
//! - Con una ventana maximizada se queda en una rayita para no tapar pestañas ni títulos.
//!
//! Es un submódulo del dock para compartir sus datos (música, Claude) y sus mapas de bits.
//! Consumo: sin animación no hay temporizadores rápidos; el ecualizador va a ~15 fps y solo
//! mientras suena algo con la isla compacta o con el aviso de canción.

use std::time::{Duration, Instant};

use windows::UI::Color;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1RenderTarget, ID2D1SolidColorBrush};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING};
use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
    OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_LSHIFT, VK_LWIN, VK_S};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, w};
use windows_numerics::Vector2;

use super::{Dock, Kind, PanelKind, fill_image};
use crate::apps;
use crate::gfx::{color, hex, level_dark as level_color};
use crate::glasswin::{Comp, GlassWindow};
use crate::media;

pub const WM_ISLAND: u32 = 0x8000 + 6; // ratón y portapapeles de la isla, reenviados al dock
pub const TIMER_ISLAND_ANIM: usize = 6;
/// Cada cuánto (ms) saltan de sitio los puntos que giran.
const SALTO: u32 = 125;
pub const TIMER_ISLAND_HOVER: usize = 7;
pub const TIMER_ISLAND_TICK: usize = 8;
pub const TIMER_ISLAND_ALERT: usize = 9;

const CLASS: PCWSTR = w!("LiquidShellIsland");
// Ventana fija (lógicos); la píldora se dibuja dentro, centrada arriba.
const WIN_W: f32 = 480.0;
const WIN_H: f32 = 336.0; // cabe el portapapeles lleno (8 textos), también con la isla flotante
const EXP_W: f32 = 464.0;
const EXP_H: f32 = 156.0;
const PAD: f32 = 16.0;
/// Color de la isla (el mismo del velo del cristal).
const ISLA: (f32, f32, f32) = (10.0 / 255.0, 10.0 / 255.0, 12.0 / 255.0);
const CLIP_MAX: usize = 8;
/// Rayita (ancho, alto) y su separación del borde de arriba: una píldora suelta, bien redonda.
const RAYA: (f32, f32) = (104.0, 10.0);
const RAYA_GAP: f32 = 5.0;
/// Separación de la isla flotante.
const FLOAT_GAP: f32 = 8.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Hidden,
    Mini,
    Compact,
    Alert,
    Expanded,
    Clipboard,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum IHit {
    Prev,
    Play,
    Next,
    OpenMedia,
    Claude,
    Clipboard,
    Capture,
    ClipItem(usize),
    ClipBack,
    ClipClear,
    /// Botón "Actualizar" del aviso de versión nueva.
    Actualizar,
}

/// Qué enseña la isla compacta (para animar el paso de uno a otro).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CKey {
    Idle,
    Music,
    Claude,
    ClaudeMusic,
}

#[derive(Clone)]
enum AlertKind {
    Song,
    Copied(String),
    Claude(u32),
    /// Otra cuenta cerca del límite: (nombre, %, se reinicia).
    Cuenta(String, u32, String),
    /// Una sesión de Claude Code o de Codex ha terminado: (título, proyecto, quién).
    ClaudeDone(String, String, &'static str),
    /// Una sesión espera tu permiso: (título, proyecto, quién).
    ClaudeWaiting(String, String, &'static str),
    /// Micrófono o cámara empiezan a usarse: (app, es cámara).
    Privacy(String, bool),
    /// Volumen cambiado con la rueda.
    Volumen(u32),
    /// Hay una versión nueva de liquid-shell: (versión, primera novedad).
    Version(String, String),
}

/// Muelle amortiguado (un poco de rebote, como en iOS).
#[derive(Clone, Copy)]
struct Spring {
    x: f32,
    v: f32,
}

impl Spring {
    fn step(&mut self, target: f32, dt: f32) -> bool {
        let n = ((dt / 0.004).ceil() as usize).max(1);
        let h = dt / n as f32;
        for _ in 0..n {
            // Casi crítico (amortiguación ~0.9): entra suave, con un rebote apenas perceptible.
            let a = 210.0 * (target - self.x) - 26.0 * self.v;
            self.v += a * h;
            self.x += self.v * h;
        }
        if (target - self.x).abs() < 0.25 && self.v.abs() < 1.0 {
            self.x = target;
            self.v = 0.0;
            false
        } else {
            true
        }
    }
}

pub struct Island {
    pub hwnd: HWND,
    glass: GlassWindow,
    mode: Mode,
    /// Lo que hay "debajo" del ratón y de los avisos: compacta o rayita.
    resting: Mode,
    w: Spring,
    h: Spring,
    last: Instant,
    hovering: bool,
    hover_hit: Option<IHit>,
    hits: Vec<(D2D_RECT_F, IHit)>,
    region: (i32, i32),
    alert: Option<AlertKind>,
    clips: Vec<String>,
    ignore_clip: bool,
    claude_alerted: u32,
    /// Último aviso de límite de cada una de las otras cuentas (id → 80/90/100).
    cuentas_alerted: std::collections::HashMap<String, u32>,
    last_track: String,
    eq_phase: f32,
    win_size: (i32, i32),
    /// Desde cuándo trabaja cada sesión de Claude Code (por id).
    working_since: std::collections::HashMap<String, Instant>,
    /// Contenido compacto actual y anterior, y avance del cambio entre ambos (1 = terminado).
    ckey: CKey,
    prev_ckey: CKey,
    ctrans: f32,
    /// Última sesión de Claude que trabajaba (para dibujarla mientras desaparece).
    last_claude: Option<crate::activity::Session>,
}

fn forward(owner: HWND, msg: u32, lp: LPARAM) {
    unsafe {
        let _ = PostMessageW(Some(owner), WM_ISLAND, WPARAM(msg as usize), lp);
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let owner = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as _);
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut tme);
                forward(owner, msg, lp);
                LRESULT(0)
            }
            // El dock no usa las coordenadas de la rueda: en su lugar va el giro.
            WM_MOUSEWHEEL => {
                forward(owner, msg, LPARAM(((wp.0 >> 16) & 0xFFFF) as i16 as isize));
                LRESULT(0)
            }
            WM_LBUTTONUP | WM_RBUTTONUP | 0x02A3 /* WM_MOUSELEAVE */ | 0x031D /* WM_CLIPBOARDUPDATE */ => {
                forward(owner, msg, lp);
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
                windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
                let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

impl Island {
    /// ¿Hay que recolocar la ventana (cambio de escala)?
    pub fn win_size_dirty(&self, s: f32) -> bool {
        ((WIN_W * s).round() as i32, (WIN_H * s).round() as i32) != self.win_size
    }

    /// `portapapeles`: solo la isla de la pantalla principal escucha el portapapeles; el dock
    /// reparte cada copia a las demás.
    pub fn new(comp: &Comp, owner: HWND, portapapeles: bool) -> windows::core::Result<Self> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc_),
                hInstance: hinst.into(),
                lpszClassName: CLASS,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
                CLASS,
                w!("liquid-shell isla"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(hinst.into()),
                None,
            )?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, owner.0 as isize);
            // Opaca: un notch de verdad es negro; así los "hombros" casan exactamente.
            let glass = GlassWindow::new(comp, hwnd, Color { A: 255, R: 10, G: 10, B: 12 })?;
            if portapapeles {
                let _ = AddClipboardFormatListener(hwnd);
            }
            Ok(Self {
                hwnd,
                glass,
                mode: Mode::Compact,
                resting: Mode::Compact,
                w: Spring { x: 120.0, v: 0.0 },
                h: Spring { x: 30.0, v: 0.0 },
                last: Instant::now(),
                hovering: false,
                hover_hit: None,
                hits: Vec::new(),
                region: (0, 0),
                alert: None,
                clips: Vec::new(),
                ignore_clip: false,
                claude_alerted: 0,
                cuentas_alerted: Default::default(),
                last_track: String::new(),
                eq_phase: 0.0,
                win_size: (0, 0),
                working_since: std::collections::HashMap::new(),
                ckey: CKey::Idle,
                prev_ckey: CKey::Idle,
                ctrans: 1.0,
                last_claude: None,
            })
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Portapapeles
// ---------------------------------------------------------------------------------------------

/// ¿La copia pide no guardarse en ningún historial? (`CanIncludeInClipboardHistory` = 0)
unsafe fn copia_privada(formato: u32) -> bool {
    unsafe {
        let Ok(h) = GetClipboardData(formato) else { return false };
        let g = windows::Win32::Foundation::HGLOBAL(h.0);
        let p = GlobalLock(g) as *const u32;
        if p.is_null() {
            return false;
        }
        let v = p.read_unaligned();
        let _ = GlobalUnlock(g);
        v == 0
    }
}

pub fn read_clipboard(hwnd: HWND) -> Option<String> {
    unsafe {
        // Los gestores de contraseñas marcan lo que no se debe guardar en ningún historial.
        let excl = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        let hist = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if IsClipboardFormatAvailable(excl).is_ok() {
            return None;
        }
        IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).ok()?;
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(Some(hwnd)).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        if !opened {
            return None;
        }
        let text = (|| {
            // Este formato también lo ponen apps normales con un 1 ("sí se puede guardar").
            if IsClipboardFormatAvailable(hist).is_ok() && copia_privada(hist) {
                return None;
            }
            let h = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            let g = windows::Win32::Foundation::HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0usize;
            while n < 200_000 && *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(g);
            Some(s)
        })();
        let _ = CloseClipboard();
        text.filter(|t| !t.trim().is_empty())
    }
}

/// Pone un texto en el portapapeles. `false` si otra app lo tenía ocupado.
pub fn write_clipboard(hwnd: HWND, text: &str) -> bool {
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }
        let mut ok = false;
        let _ = EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                let _ = GlobalUnlock(g);
                ok = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(g.0))).is_ok();
            }
            if !ok {
                // Windows solo se queda con la memoria si aceptó el texto.
                let _ = windows::Win32::Foundation::GlobalFree(Some(g));
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

/// Nombre de quien lleva la sesión, para los textos.
fn quien(s: &crate::activity::Session) -> &'static str {
    if s.codex { "Codex" } else { "Claude" }
}

fn one_line(s: &str) -> String {
    let t: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > 80 { t.chars().take(79).collect::<String>() + "…" } else { t }
}

fn fmt_left(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

// ---------------------------------------------------------------------------------------------
// Lógica
// ---------------------------------------------------------------------------------------------

impl Dock {
    fn island_target(&self) -> (f32, f32) {
        let isl = &self.island;
        match isl.mode {
            Mode::Hidden => (0.0, 0.0),
            // Con una ventana maximizada se esconde hacia arriba para no tapar pestañas ni títulos;
            // se despliega al llevar el ratón al borde de arriba (ver `island_poll`).
            // Con "Rayita" en Configuración queda una línea fina que se abre al pasar el ratón.
            Mode::Mini if self.cfg.isla_max == crate::config::IslaMax::Rayita => (RAYA.0, RAYA.1),
            Mode::Mini => (self.compact_w(), 0.0),
            Mode::Compact => (self.compact_w(), 32.0),
            Mode::Alert => match &isl.alert {
                Some(AlertKind::Copied(_) | AlertKind::Volumen(_)) => (300.0, 38.0),
                Some(AlertKind::Privacy(..)) => (300.0, 38.0),
                Some(AlertKind::Song) => (360.0, 64.0),
                Some(AlertKind::Version(..)) => (400.0, 68.0),
                _ => (340.0, 56.0),
            },
            Mode::Expanded => (EXP_W, EXP_H + self.activity_rows() as f32 * 24.0 + if self.activity_rows() > 0 { 8.0 } else { 0.0 }),
            Mode::Clipboard => {
                let n = isl.clips.len().max(1) as f32;
                (EXP_W, 52.0 + n * 32.0 + 10.0)
            }
        }
    }

    fn compact_key(&self) -> CKey {
        let playing = self.media.as_ref().is_some_and(|m| m.playing);
        match (self.claude_working().is_some(), playing) {
            (true, true) => CKey::ClaudeMusic,
            (true, false) => CKey::Claude,
            (false, true) => CKey::Music,
            (false, false) => CKey::Idle,
        }
    }

    /// Detecta si cambió el contenido compacto y arranca la transición.
    fn island_sync_key(&mut self) {
        if let Some(w) = self.claude_working().cloned() {
            self.island.last_claude = Some(w);
        }
        let key = self.compact_key();
        if key != self.island.ckey {
            self.island.prev_ckey = self.island.ckey;
            self.island.ckey = key;
            self.island.ctrans = 0.0;
        }
    }

    fn compact_w(&self) -> f32 {
        let base = match self.compact_key() {
            CKey::ClaudeMusic => 316.0,
            CKey::Claude | CKey::Music => 250.0,
            CKey::Idle => 150.0,
        };
        base + if self.privacy_active() { 22.0 } else { 0.0 }
    }

    /// La sesión de Claude Code que está trabajando (la más reciente).
    fn claude_working(&self) -> Option<&crate::activity::Session> {
        self.activity.sessions.iter().find(|s| s.working)
    }

    fn privacy_active(&self) -> bool {
        !self.activity.mic.is_empty() || !self.activity.cam.is_empty()
    }

    fn activity_rows(&self) -> usize {
        self.activity.sessions.len().min(3) + usize::from(self.privacy_active())
    }

    /// Nuevos datos de actividad: avisos de "Claude ha terminado" y de micrófono/cámara.
    pub fn activity_updated(&mut self, old: crate::activity::Activity) {
        let now = Instant::now();
        let sessions = self.activity.sessions.clone();
        for s in &sessions {
            if s.working {
                self.island.working_since.entry(s.id.clone()).or_insert(now);
            } else if let Some(start) = self.island.working_since.remove(&s.id) {
                let was = old.sessions.iter().any(|o| o.id == s.id && o.working);
                // Solo avisa si trabajó un rato (no por cada respuesta corta).
                if was && s.done && start.elapsed() > Duration::from_secs(20) {
                    let title = if s.title.is_empty() { s.project.clone() } else { s.title.clone() };
                    self.island_alert(AlertKind::ClaudeDone(title, s.project.clone(), quien(s)), 6000);
                }
            }
        }
        // Una sesión que se queda esperando tu permiso: aviso (más largo, es importante).
        if let Some(w) = sessions.iter().find(|s| s.waiting && !old.sessions.iter().any(|o| o.id == s.id && o.waiting)) {
            let title = if w.title.is_empty() { w.project.clone() } else { w.title.clone() };
            self.island_alert(AlertKind::ClaudeWaiting(title, w.project.clone(), quien(w)), 9000);
        }
        let alive: Vec<String> = self.activity.sessions.iter().filter(|s| s.working).map(|s| s.id.clone()).collect();
        self.island.working_since.retain(|k, _| alive.contains(k));
        if let Some(app) = self.activity.cam.iter().find(|a| !old.cam.contains(a)) {
            self.island_alert(AlertKind::Privacy(app.clone(), true), 3500);
        } else if let Some(app) = self.activity.mic.iter().find(|a| !old.mic.contains(a)) {
            self.island_alert(AlertKind::Privacy(app.clone(), false), 3500);
        }
        self.island_start_anim();
    }

    pub fn island_working_secs(&self, id: &str) -> u64 {
        self.island.working_since.get(id).map(|t| t.elapsed().as_secs()).unwrap_or(0)
    }

    /// Indicador giratorio (Claude trabajando).
    fn spinner(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, r: f32, alpha: f32) {
        let s = self.scale_dpi;
        let t = (self.island.eq_phase * 1000.0 / SALTO as f32).floor() % 8.0 * std::f32::consts::TAU / 8.0;
        unsafe {
            for k in 0..8 {
                let ang = t + k as f32 * std::f32::consts::TAU / 8.0;
                let a = 0.25 + 0.75 * (k as f32 / 7.0);
                brush.SetColor(&hex(0xE8825A, a * alpha));
                let p = Vector2 { X: cx + ang.cos() * r, Y: cy + ang.sin() * r };
                rt.FillEllipse(&D2D1_ELLIPSE { point: p, radiusX: 1.4 * s, radiusY: 1.4 * s }, brush);
            }
        }
    }

    /// Puntos de privacidad (naranja = micrófono, verde = cámara) pegados a la derecha.
    fn privacy_dots(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, right: f32, cy: f32, alpha: f32) {
        let s = self.scale_dpi;
        let mut x = right - 6.0 * s;
        unsafe {
            for (on, c) in [(!self.activity.cam.is_empty(), 0x34C759), (!self.activity.mic.is_empty(), 0xFF9F0A)] {
                if on {
                    brush.SetColor(&hex(c, alpha));
                    rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: cy }, radiusX: 3.0 * s, radiusY: 3.0 * s }, brush);
                    x -= 9.0 * s;
                }
            }
        }
    }

    fn island_set_mode(&mut self, m: Mode) {
        if self.island.mode != m {
            self.island.mode = m;
            self.island.hover_hit = None;
            self.island_start_anim();
            if matches!(m, Mode::Expanded | Mode::Clipboard) {
                // Solo mientras está abierta (ver `island_tick`).
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_ISLAND_TICK, 1000, None);
                }
            }
        }
    }

    fn island_start_anim(&mut self) {
        self.island.last = Instant::now();
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_ISLAND_ANIM, 8, None);
        }
    }

    /// Lo que se ve sin ratón ni avisos, según la ventana de delante.
    pub fn island_context(&mut self, fullscreen: bool, maximized: bool) {
        self.island_ctx = (fullscreen, maximized);
        let rest = if fullscreen || !self.cfg.isla || !self.con_isla {
            Mode::Hidden
        } else if maximized && self.cfg.isla_max != crate::config::IslaMax::Visible {
            Mode::Mini
        } else {
            Mode::Compact
        };
        if rest != self.island.resting {
            self.island.resting = rest;
            if matches!(self.island.mode, Mode::Compact | Mode::Mini | Mode::Hidden) {
                self.island_set_mode(rest);
            }
        }
    }

    /// Tras cambiar la Configuración: isla activada o no y su forma con ventanas maximizadas.
    pub fn island_settings_changed(&mut self) {
        let (f, m) = self.island_ctx;
        self.island.region = (-1, -1); // la forma (flotante o integrada) cambia la región
        // Un valor que island_context nunca da: así siempre recalcula el reposo.
        self.island.resting = Mode::Expanded;
        self.island_context(f, m);
        if !self.cfg.isla || !self.con_isla {
            self.island.alert = None;
            self.island.hovering = false;
            self.island_set_mode(Mode::Hidden);
        }
        self.island_start_anim();
    }

    fn island_rest(&mut self) {
        let r = self.island.resting;
        self.island_set_mode(r);
    }

    fn island_alert(&mut self, kind: AlertKind, ms: u32) {
        if !self.cfg.isla || !self.isla_de_avisos() {
            return;
        }
        if matches!(self.island.mode, Mode::Expanded | Mode::Clipboard | Mode::Hidden) {
            return; // no interrumpir lo que el usuario está mirando
        }
        self.island.alert = Some(kind);
        self.island_set_mode(Mode::Alert);
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_ISLAND_ALERT, ms, None);
        }
    }

    /// La enseña aunque la isla esté abierta (la rueda suele girarse encima); luego vuelve a abrirse.
    pub(super) fn island_volumen(&mut self, v: u32) {
        if !self.cfg.isla || !self.con_isla || self.island.mode == Mode::Hidden {
            return;
        }
        self.island.alert = Some(AlertKind::Volumen(v));
        self.island_set_mode(Mode::Alert);
        self.island_start_anim();
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_ISLAND_ALERT, 1200, None);
        }
    }

    pub fn island_alert_done(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_ISLAND_ALERT);
        }
        if self.island.mode == Mode::Alert {
            self.island.alert = None;
            if self.island.hovering {
                self.island_set_mode(Mode::Expanded);
            } else {
                self.island_rest();
            }
        }
    }

    /// Avisos al cambiar los datos de música y de Claude.
    pub fn island_data_changed(&mut self) {
        if let Some(m) = &self.media {
            let track = format!("{}|{}", m.title, m.artist);
            if m.playing && track != self.island.last_track && !self.island.last_track.is_empty() {
                self.island.last_track = track;
                self.island_alert(AlertKind::Song, 3500);
            } else {
                self.island.last_track = track;
            }
        }
        if let Some(p) = self.claude.as_ref().filter(|_| self.cfg.claude).and_then(|u| u.session.as_ref()).map(|l| l.pct) {
            let level = [100, 90, 80].into_iter().find(|&t| p >= t).unwrap_or(0);
            if level > self.island.claude_alerted && self.island.claude_alerted != u32::MAX {
                self.island.claude_alerted = level;
                self.island_alert(AlertKind::Claude(p), 6000);
            } else if level < self.island.claude_alerted {
                self.island.claude_alerted = level; // la sesión se reinició
            }
        }
        // Las demás cuentas (otra de Claude, Codex): mismo aviso, con su nombre. La primera vez solo
        // se apunta el nivel, para no avisar al arrancar de algo ya sabido.
        let usos = if self.cfg.claude { self.usos.clone() } else { Vec::new() };
        for (id, u) in usos {
            let Some(l) = u.session.clone() else { continue };
            let level = [100, 90, 80].into_iter().find(|&t| l.pct >= t).unwrap_or(0);
            let prev = self.island.cuentas_alerted.get(&id).copied();
            self.island.cuentas_alerted.insert(id.clone(), level);
            if prev.is_some_and(|p| level > p) {
                let name = self.cuentas.iter().find(|c| c.id == id).map(|c| c.nombre.clone()).unwrap_or(id);
                self.island_alert(AlertKind::Cuenta(name, l.pct, l.resets), 6000);
            }
        }
        self.island_start_anim();
    }

    /// ¿La copia que llega la hizo esta isla? (al pulsar un texto del historial)
    pub fn island_ignora_copia(&mut self) -> bool {
        std::mem::take(&mut self.island.ignore_clip)
    }

    /// Texto copiado en cualquier app: al historial de esta isla.
    pub fn island_clipboard(&mut self, t: &str) {
        self.island.clips.retain(|c| c != t);
        self.island.clips.insert(0, t.to_string());
        self.island.clips.truncate(CLIP_MAX);
        self.island_alert(AlertKind::Copied(one_line(t)), 1400);
        if self.island.mode == Mode::Clipboard {
            self.island_start_anim();
        }
    }

    /// Cada segundo con la isla abierta: avanza la barra de la música y el tiempo de las sesiones, y
    /// comprueba que el ratón sigue encima (Windows no siempre avisa de que ha salido, y la isla se
    /// quedaba abierta).
    pub fn island_tick(&mut self) {
        if !matches!(self.island.mode, Mode::Expanded | Mode::Clipboard) {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_ISLAND_TICK);
            }
            return;
        }
        if !self.raton_en_isla() {
            self.island.hovering = false;
            self.island.hover_hit = None;
            self.island_rest();
            return;
        }
        let avanza = self.media.as_ref().is_some_and(|m| m.playing) || self.claude_working().is_some();
        if avanza && self.island.mode == Mode::Expanded {
            self.island_draw();
        }
    }

    /// ¿El ratón está sobre la píldora (con un margen) o pegado al borde de encima?
    fn raton_en_isla(&self) -> bool {
        let mut p = windows::Win32::Foundation::POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_err() {
            return true; // sesión bloqueada: no se sabe, se deja como está
        }
        let s = self.scale_dpi;
        let mon = self.monitor_rect();
        let (tw, th) = self.island_target();
        let margen = 24.0 * s;
        let cx = (mon.left + mon.right) as f32 / 2.0;
        // Como mínimo, la franja del borde que la despliega (ver `island_poll`).
        let medio = (tw / 2.0).max(116.0) * s;
        (p.x as f32 - cx).abs() <= medio + margen && p.y >= mon.top && p.y as f32 <= mon.top as f32 + (th + FLOAT_GAP) * s + margen
    }

    /// ¿Se ve algo de la isla? Escondida (ventana maximizada, juego) no hay nada que animar.
    fn isla_a_la_vista(&self) -> bool {
        !self.modo_juego && self.island_target().1 > RAYA.1
    }

    pub fn island_mouse(&mut self, msg: u32, lp: LPARAM) {
        let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32);
        let hit = self.island.hits.iter().rev().find(|(r, _)| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom).map(|(_, h)| *h);
        match msg {
            WM_MOUSEWHEEL => self.rueda(lp.0 as i32),
            WM_MOUSEMOVE => {
                if !self.island.hovering {
                    self.island.hovering = true;
                    unsafe {
                        SetTimer(Some(self.hwnd), TIMER_ISLAND_HOVER, 140, None);
                    }
                }
                if hit != self.island.hover_hit {
                    self.island.hover_hit = hit;
                    self.island_draw();
                }
            }
            0x02A3 => {
                self.island.hovering = false;
                self.island.hover_hit = None;
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_ISLAND_HOVER, 380, None);
                }
                self.island_draw();
            }
            WM_LBUTTONUP => match (self.island.mode, hit) {
                (Mode::Expanded | Mode::Clipboard, Some(h)) => self.island_action(h),
                (Mode::Expanded | Mode::Clipboard, None) => {}
                // Aviso de versión nueva: abre Configuración, donde están las novedades y el botón.
                (Mode::Alert, Some(IHit::Actualizar)) => {
                    self.island.alert = None;
                    self.island_rest();
                    self.settings_action(super::Hit::Actualizar);
                }
                (Mode::Alert, _) if matches!(self.island.alert, Some(AlertKind::Version(..))) => {
                    self.island.alert = None;
                    self.island_rest();
                    self.open_settings(usize::MAX);
                }
                _ => self.island_set_mode(Mode::Expanded),
            },
            WM_RBUTTONUP => {
                // Clic derecho: plegar al momento.
                self.island_rest();
            }
            _ => {}
        }
    }

    /// Aviso de versión nueva (solo sale en la isla de los avisos).
    pub fn island_aviso_version(&mut self, version: &str, nota: &str) {
        self.island_alert(AlertKind::Version(version.to_string(), one_line(nota)), 12000);
    }

    /// La isla está escondida y solo sale al llevar el ratón al borde de arriba (hay que vigilarlo).
    pub fn isla_espera_borde(&self) -> bool {
        self.con_isla && self.island.mode == Mode::Mini && !self.island.hovering
    }

    /// Los avisos salen en una sola isla: la de la pantalla principal (o la primera que tenga isla).
    fn isla_de_avisos(&self) -> bool {
        self.con_isla && !self.pantallas[..self.cur].iter().flatten().any(|p| p.con_isla)
    }

    /// Sondeo barato del dock (cada 100-150 ms con una ventana encima): el ratón pegado al
    /// borde de arriba despliega la rayita aunque otra ventana se quede esos píxeles.
    pub fn island_poll(&mut self, cursor: windows::Win32::Foundation::POINT) {
        if self.island.mode != Mode::Mini || self.island.hovering {
            return;
        }
        let mon = self.monitor_rect();
        let cx = (mon.left + mon.right) / 2;
        if cursor.y <= mon.top + 3 && (cursor.x - cx).abs() < (140.0 * self.scale_dpi) as i32 {
            self.island.hovering = true;
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_ISLAND_HOVER, 140, None);
            }
        }
    }

    /// Temporizador de "intención": expandir al quedarse encima, plegar al salir.
    pub fn island_hover_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_ISLAND_HOVER);
        }
        // El sondeo del borde despliega la isla sin que el ratón haya llegado a entrar en ella: si ya
        // se ha ido, no se abre.
        if self.island.hovering && self.island.mode == Mode::Mini && !self.raton_en_isla() {
            self.island.hovering = false;
        }
        if self.island.hovering {
            if matches!(self.island.mode, Mode::Compact | Mode::Mini | Mode::Alert) {
                self.island.alert = None;
                self.island_set_mode(Mode::Expanded);
            }
        } else if matches!(self.island.mode, Mode::Expanded | Mode::Clipboard) {
            self.island_rest();
        }
    }

    fn island_action(&mut self, h: IHit) {
        match h {
            IHit::Prev => media::command(media::Cmd::Prev),
            IHit::Play => media::command(media::Cmd::PlayPause),
            IHit::Next => media::command(media::Cmd::Next),
            IHit::OpenMedia => self.open_media_app(),
            IHit::Claude => {
                if let Some(i) = self.items.iter().position(|it| it.kind == Kind::Claude && it.acct.is_none()) {
                    self.island_rest();
                    self.panel_from_island = true;
                    self.open_panel(PanelKind::Claude, i);
                }
            }
            IHit::Clipboard => self.island_set_mode(Mode::Clipboard),
            IHit::ClipBack => self.island_set_mode(Mode::Expanded),
            IHit::ClipClear => {
                // El historial es el mismo en todas las pantallas.
                self.en_todas(|d| d.island.clips.clear());
                self.island_set_mode(Mode::Expanded);
            }
            IHit::ClipItem(i) => {
                if let Some(t) = self.island.clips.get(i).cloned() {
                    // Todas las islas suben el texto al principio y no avisan de esta copia. Si otra
                    // app tiene ocupado el portapapeles no se copia nada: que siga abierta la lista.
                    if !write_clipboard(self.island.hwnd, &t) {
                        return;
                    }
                    self.island.ignore_clip = true;
                    self.en_todas(|d| {
                        d.island.clips.retain(|c| *c != t);
                        d.island.clips.insert(0, t.clone());
                    });
                    self.island.hovering = false;
                    self.island_rest();
                }
            }
            IHit::Actualizar => return self.settings_action(super::Hit::Actualizar),
            IHit::Capture => {
                self.island.hovering = false;
                self.island_rest();
                apps::hotkey(&[VK_LWIN, VK_LSHIFT, VK_S]);
            }
        }
        self.island_draw();
    }

    /// Un paso de animación (muelle de tamaño y ecualizador).
    pub fn island_anim(&mut self) {
        let now = Instant::now();
        let pasado = (now - self.island.last).as_secs_f32();
        let dt = pasado.min(0.05);
        self.island.last = now;
        self.island_sync_key();
        let mut trans_moving = false;
        if self.island.ctrans < 1.0 {
            self.island.ctrans = (self.island.ctrans + dt / 0.42).min(1.0);
            trans_moving = true;
        }
        let (tw, th) = self.island_target();
        let mut isl_w = self.island.w;
        let mut isl_h = self.island.h;
        if !self.cfg.animaciones {
            // Sin animaciones: tamaño final y contenido nuevo al instante.
            isl_w = Spring { x: tw, v: 0.0 };
            isl_h = Spring { x: th, v: 0.0 };
            self.island.ctrans = 1.0;
            trans_moving = false;
        }
        if self.modo_juego {
            // Con un juego delante la ventana está oculta: tamaño final y sin gastar nada.
            isl_w = Spring { x: tw, v: 0.0 };
            isl_h = Spring { x: th, v: 0.0 };
        }
        let moving = (isl_w.step(tw, dt) | isl_h.step(th, dt) | trans_moving) && !self.modo_juego;
        self.island.w = isl_w;
        self.island.h = isl_h;
        let playing = self.media.as_ref().is_some_and(|m| m.playing);
        let spinning = self.claude_working().is_some()
            && matches!(self.island.mode, Mode::Compact | Mode::Mini | Mode::Expanded);
        let eq = spinning || playing
            && ((matches!(self.island.mode, Mode::Compact | Mode::Mini) )
                || (self.island.mode == Mode::Alert && matches!(self.island.alert, Some(AlertKind::Song))));
        let a_la_vista = self.isla_a_la_vista();
        // Sin animaciones, el tiempo de la sesión que trabaja avanza una vez por segundo.
        let reloj = a_la_vista && !self.cfg.animaciones && spinning && self.island.mode == Mode::Compact;
        let eq = eq && self.cfg.animaciones && a_la_vista;
        if eq {
            self.island.eq_phase += pasado.min(0.25);
        }
        self.island_draw();
        unsafe {
            if moving {
                SetTimer(Some(self.hwnd), TIMER_ISLAND_ANIM, 8, None);
            } else if eq {
                // Ecualizador a ~15 fps: fluido y casi sin coste. Los puntos de Claude, que pueden estar
                // horas girando, saltan de uno en uno (como los de iOS): la mitad de dibujos.
                SetTimer(Some(self.hwnd), TIMER_ISLAND_ANIM, if playing { 66 } else { SALTO }, None);
            } else if reloj {
                SetTimer(Some(self.hwnd), TIMER_ISLAND_ANIM, 1000, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER_ISLAND_ANIM);
            }
        }
    }

    pub fn island_layout(&mut self) {
        if self.modo_juego {
            // Juego a pantalla completa: la isla se oculta del todo (ver `modo_juego`).
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(self.island.hwnd, windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
            }
            return;
        }
        let s = self.scale_dpi;
        let mon = self.monitor_rect();
        let w = (WIN_W * s).round() as i32;
        let h = (WIN_H * s).round() as i32;
        let x = mon.left + ((mon.right - mon.left) - w) / 2;
        unsafe {
            let _ = SetWindowPos(self.island.hwnd, Some(HWND_TOPMOST), x, mon.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        if (w, h) != self.island.win_size {
            self.island.win_size = (w, h);
            let _ = self.island.glass.resize(w, h, 16.0 * s);
            self.island.region = (-1, -1);
        }
        self.island_start_anim();
    }

    // -----------------------------------------------------------------------------------------
    // Dibujo
    // -----------------------------------------------------------------------------------------

    pub(super) fn island_draw(&mut self) {
        let s = self.scale_dpi;
        let (ww, _) = self.island.glass.size();
        if ww <= 1 || self.modo_juego {
            return;
        }
        let pw = self.island.w.x.max(0.0) * s;
        let ph = self.island.h.x.max(0.0) * s;
        // Integrada en el borde de arriba, como un notch: arriba plana (las esquinas de arriba
        // quedan fuera de la ventana), abajo redonda, y "hombros" cóncavos que la funden con el
        // borde de la pantalla.
        let top = 0.0;
        let left = ((ww as f32 - pw) / 2.0).round();
        let radius = if ph > 60.0 * s { 26.0 * s } else { ph / 2.0 };
        // Con "Rayita", la píldora pequeña flota separada del borde (`k` = 0) y, al crecer, sube y se
        // funde con él como un notch (`k` = 1).
        // Flotante (Configuración): siempre separada del borde y redonda.
        let k = if self.cfg.isla_flotante {
            0.0
        } else if self.cfg.isla_max == crate::config::IslaMax::Rayita {
            ((ph - RAYA.1 * s) / (18.0 * s)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let k = k * k * (3.0 - 2.0 * k);
        let gap_top = if self.cfg.isla_flotante { FLOAT_GAP } else { RAYA_GAP };
        let float_y = gap_top * s * (1.0 - k);
        let _ = self.island.glass.set_capsule(left, float_y - radius * k, pw.round(), ph.round() + radius * k, radius);
        let rs = Self::shoulder_r(ph, s);

        // Región: solo la píldora recibe el ratón; el resto deja pasar los clics.
        let reg = (pw.round() as i32, ph.round() as i32);
        if reg != self.island.region {
            self.island.region = reg;
            unsafe {
                // La franja de encima de la píldora también cuenta: el ratón se lanza contra el borde.
                let l = left as i32;
                let rgn = if reg.0 < 2 || reg.1 < 2 {
                    CreateRoundRectRgn(0, 0, 0, 0, 0, 0)
                } else {
                    // Rectángulo desde el borde de arriba: una región redondeada recortaría el
                    // borde suavizado de la composición y se vería pixelado.
                    let r = rs.ceil() as i32 + 1;
                    let extra = (FLOAT_GAP * s).ceil() as i32 + 2;
                    windows::Win32::Graphics::Gdi::CreateRectRgn(l - r, 0, l + reg.0 + r, top as i32 + reg.1 + extra)
                };
                SetWindowRgn(self.island.hwnd, Some(rgn), false);
            }
        }

        let Ok(dc) = self.island.glass.begin() else { return };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        self.island.hits.clear();
        unsafe {
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            let Ok(brush) = rt.CreateSolidColorBrush(&color(1.0, 1.0, 1.0, 1.0), None) else { return };
            if k < 0.99 && ph >= 2.0 {
                // Rayita suelta: un canto de luz tenue para que se vea sobre barras de título oscuras.
                let pill = D2D_RECT_F { left: left + 0.5, top: float_y + 0.5, right: left + pw.round() - 0.5, bottom: float_y + ph - 0.5 };
                brush.SetColor(&color(1.0, 1.0, 1.0, (if ph > 20.0 * s { 0.16 } else { 0.28 }) * (1.0 - k)));
                rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: pill, radiusX: radius, radiusY: radius }, &brush, 1.0, None);
            }
            if ph >= 2.0 && k > 0.01 {
                // Mismo color que la isla (opaca), así no se nota la unión.
                brush.SetColor(&color(ISLA.0, ISLA.1, ISLA.2, k));
                self.shoulder(&rt, &brush, left, rs, true);
                self.shoulder(&rt, &brush, left + pw.round(), rs, false);
            }
            // El contenido aparece cuando la píldora casi ha llegado a su tamaño.
            let (tw, th) = self.island_target();
            // En compacta el ancho cambia con el contenido: de eso se encarga el fundido cruzado.
            let wgap = if matches!(self.island.mode, Mode::Compact | Mode::Mini) { 0.0 } else { (tw - self.island.w.x).abs() };
            let gap = (wgap + (th - self.island.h.x).abs()) / 70.0;
            let alpha = (1.0 - gap).clamp(0.0, 1.0);
            let alpha = alpha * alpha * (3.0 - 2.0 * alpha); // curva suave
            if alpha > 0.02 {
                let area = D2D_RECT_F { left, top: top + float_y, right: left + pw, bottom: top + float_y + ph };
                match self.island.mode {
                    Mode::Compact => self.island_compact_anim(&dc, &rt, &brush, area, alpha),
                    Mode::Alert => self.island_alert_view(&dc, &rt, &brush, area, alpha),
                    Mode::Expanded => self.island_expanded(&dc, &rt, &brush, area, alpha),
                    Mode::Clipboard => self.island_clip_view(&rt, &brush, area, alpha),
                    Mode::Mini if ph > 20.0 * s => self.island_compact_anim(&dc, &rt, &brush, area, alpha),
                    Mode::Mini => {}
                    Mode::Hidden => {}
                }
            }
        }
    }

    fn shoulder_r(ph: f32, s: f32) -> f32 {
        (ph * 0.32).min(9.0 * s).max(1.0)
    }

    /// Esquina cóncava pegada arriba, a la izquierda (`left_side`) o a la derecha de `x`.
    fn shoulder(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, x: f32, r: f32, left_side: bool) {
        use windows::Win32::Graphics::Direct2D::Common::{D2D_SIZE_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED};
        use windows::Win32::Graphics::Direct2D::{D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE};
        // Se solapa medio píxel con la isla para que no quede una línea entre ambas.
        let (outer, edge, sweep) = if left_side {
            (x - r, x + 0.5, D2D1_SWEEP_DIRECTION_CLOCKWISE)
        } else {
            (x + r, x - 0.5, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE)
        };
        unsafe {
            let Ok(geo) = self.d2d.CreatePathGeometry() else { return };
            let Ok(sink) = geo.Open() else { return };
            sink.BeginFigure(Vector2 { X: outer, Y: 0.0 }, D2D1_FIGURE_BEGIN_FILLED);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 { X: x, Y: r },
                size: D2D_SIZE_F { width: r, height: r },
                rotationAngle: 0.0,
                sweepDirection: sweep,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.AddLine(Vector2 { X: edge, Y: r });
            sink.AddLine(Vector2 { X: edge, Y: 0.0 });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            rt.FillGeometry(&geo, brush, None);
        }
    }

    fn i_text(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, t: &str, r: D2D_RECT_F, size: f32, weight: i32, align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT, c: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F) {
        unsafe { brush.SetColor(&c) };
        if let Some(f) = self.text.line(size * self.scale_dpi, weight, align) {
            self.text.draw(rt, &f, t, r, brush);
        }
    }

    fn i_hover(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, h: IHit, r: D2D_RECT_F, radius: f32, base: f32) {
        let a = if self.island.hover_hit == Some(h) { base + 0.10 } else { base };
        if a > 0.0 {
            unsafe {
                brush.SetColor(&color(1.0, 1.0, 1.0, a));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, brush);
            }
        }
    }

    fn eq_bars(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, alpha: f32) {
        let s = self.scale_dpi;
        let t = self.island.eq_phase;
        unsafe {
            brush.SetColor(&hex(0x5FD68A, alpha));
            for j in 0..4 {
                let f = 0.35 + 0.65 * (0.5 + 0.5 * (t * (5.0 + j as f32 * 1.7) + j as f32 * 1.3).sin());
                let h = 14.0 * s * f;
                let x = cx + (j as f32 - 1.5) * 4.0 * s;
                let bar = D2D_RECT_F { left: x - 1.2 * s, top: cy - h / 2.0, right: x + 1.2 * s, bottom: cy + h / 2.0 };
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar, radiusX: 1.2 * s, radiusY: 1.2 * s }, brush);
            }
        }
    }

    /// Contenido compacto con fundido cruzado: lo anterior sube y se apaga, lo nuevo entra desde abajo.
    fn island_compact_anim(&mut self, dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, a: D2D_RECT_F, alpha: f32) {
        let s = self.scale_dpi;
        let t = self.island.ctrans;
        if t >= 1.0 {
            let k = self.island.ckey;
            return self.island_compact(dc, rt, brush, a, alpha, k);
        }
        let e = t * t * (3.0 - 2.0 * t);
        unsafe {
            rt.PushAxisAlignedClip(&a, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let mut base = windows_numerics::Matrix3x2::default();
            rt.GetTransform(&mut base);
            let shift = 9.0 * s;
            let mut m = base;
            m.M32 += -shift * e;
            rt.SetTransform(&m);
            let pk = self.island.prev_ckey;
            self.island_compact(dc, rt, brush, a, alpha * (1.0 - e), pk);
            let mut m = base;
            m.M32 += shift * (1.0 - e);
            rt.SetTransform(&m);
            let k = self.island.ckey;
            self.island_compact(dc, rt, brush, a, alpha * e, k);
            rt.SetTransform(&base);
            rt.PopAxisAlignedClip();
        }
    }

    fn island_compact(&mut self, dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, a: D2D_RECT_F, alpha: f32, key: CKey) {
        if alpha < 0.01 {
            return;
        }
        let s = self.scale_dpi;
        let cy = (a.top + a.bottom) / 2.0;
        let fg = color(1.0, 1.0, 1.0, 0.95 * alpha);
        let muted = color(1.0, 1.0, 1.0, 0.55 * alpha);
        let mut a = a;
        if self.privacy_active() {
            self.privacy_dots(rt, brush, a.right - 10.0 * s, cy, alpha);
            a.right -= 20.0 * s;
        }
        let claude = if matches!(key, CKey::Claude | CKey::ClaudeMusic) { self.island.last_claude.clone() } else { None };
        if let Some(w) = claude {
            // Si además suena música: carátula y ecualizador a la derecha.
            if key == CKey::ClaudeMusic {
                self.eq_bars(rt, brush, a.right - 18.0 * s, cy, alpha);
                let art = 18.0 * s;
                let r = D2D_RECT_F { left: a.right - 40.0 * s - art, top: cy - art / 2.0, right: a.right - 40.0 * s, bottom: cy + art / 2.0 };
                match self.media_bitmap(rt) {
                    Some(b) => fill_image(dc, &b, r, 5.0 * s, alpha),
                    None => unsafe {
                        brush.SetColor(&hex(0xE8825A, alpha));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 5.0 * s, radiusY: 5.0 * s }, brush);
                    },
                }
                unsafe {
                    brush.SetColor(&color(1.0, 1.0, 1.0, 0.12 * alpha));
                    rt.FillRectangle(&D2D_RECT_F { left: r.left - 10.0 * s, top: cy - 8.0 * s, right: r.left - 9.0 * s, bottom: cy + 8.0 * s }, brush);
                }
                a.right = r.left - 14.0 * s;
            }
            self.spinner(rt, brush, a.left + 18.0 * s, cy, 5.5 * s, alpha);
            // Varias sesiones trabajando a la vez: la más reciente y cuántas más hay ("+2").
            let otras = self.activity.sessions.iter().filter(|s| s.working).count().saturating_sub(1);
            let mut name = if w.project.is_empty() { quien(&w).to_string() } else { format!("{} · {}", quien(&w), w.project) };
            if otras > 0 {
                name = format!("{name}  +{otras}");
            }
            self.i_text(rt, brush, &name, D2D_RECT_F { left: a.left + 32.0 * s, right: a.right - 56.0 * s, ..a }, 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            let secs = self.island.working_since.get(&w.id).map(|t| t.elapsed()).unwrap_or_default();
            self.i_text(rt, brush, &fmt_left(secs), D2D_RECT_F { left: a.right - 60.0 * s, right: a.right - 14.0 * s, ..a }, 12.5, 700, DWRITE_TEXT_ALIGNMENT_TRAILING, hex(0xE8825A, alpha));
            return;
        }
        if let Some(m) = self.media.clone().filter(|_| key == CKey::Music) {
            let art = 20.0 * s;
            let r = D2D_RECT_F { left: a.left + 8.0 * s, top: cy - art / 2.0, right: a.left + 8.0 * s + art, bottom: cy + art / 2.0 };
            match self.media_bitmap(rt) {
                Some(b) => fill_image(dc, &b, r, 6.0 * s, alpha),
                None => unsafe {
                    brush.SetColor(&hex(0xE8825A, alpha));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 6.0 * s, radiusY: 6.0 * s }, brush);
                },
            }
            let title = if m.artist.is_empty() { m.title.clone() } else { format!("{} · {}", m.title, m.artist) };
            self.i_text(rt, brush, &title, D2D_RECT_F { left: r.right + 8.0 * s, right: a.right - 34.0 * s, ..a }, 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            self.eq_bars(rt, brush, a.right - 20.0 * s, cy, alpha);
            return;
        }
        // En reposo: uso de Claude (sesión y semana).
        let (sess, week) = match &self.claude {
            Some(u) => (u.session.as_ref().map(|l| l.pct), u.week.as_ref().map(|l| l.pct)),
            None => (None, None),
        };
        unsafe {
            brush.SetColor(&hex(0xE8825A, alpha));
            rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: a.left + 16.0 * s, Y: cy }, radiusX: 3.5 * s, radiusY: 3.5 * s }, brush);
        }
        let txt = |p: Option<u32>| p.map(|p| format!("{p} %")).unwrap_or_else(|| "--".into());
        let half = (a.right - a.left) / 2.0;
        let c1 = sess.map(|p| level_color(p as f32)).unwrap_or(muted);
        let c1 = windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F { a: alpha, ..c1 };
        self.i_text(rt, brush, &txt(sess), D2D_RECT_F { left: a.left + 26.0 * s, right: a.left + half + 6.0 * s, ..a }, 12.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, c1);
        self.i_text(rt, brush, &format!("sem. {}", txt(week)), D2D_RECT_F { left: a.left + half - 6.0 * s, right: a.right - 14.0 * s, ..a }, 11.5, 600, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
    }

    fn island_alert_view(&mut self, dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, a: D2D_RECT_F, alpha: f32) {
        let s = self.scale_dpi;
        let fg = color(1.0, 1.0, 1.0, 0.96 * alpha);
        let muted = color(1.0, 1.0, 1.0, 0.58 * alpha);
        let cy = (a.top + a.bottom) / 2.0;
        let Some(kind) = self.island.alert.clone() else { return };
        let icon_box = |sz: f32| D2D_RECT_F { left: a.left + 12.0 * s, top: cy - sz / 2.0, right: a.left + 12.0 * s + sz, bottom: cy + sz / 2.0 };
        match kind {
            AlertKind::Copied(t) => {
                unsafe { brush.SetColor(&hex(0x5FD68A, alpha)) };
                self.glyph(rt, brush, '\u{E73E}', icon_box(18.0 * s), 13.0 * s);
                self.i_text(rt, brush, "Copiado", D2D_RECT_F { left: a.left + 36.0 * s, right: a.left + 100.0 * s, ..a }, 12.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.i_text(rt, brush, &t, D2D_RECT_F { left: a.left + 100.0 * s, right: a.right - 16.0 * s, ..a }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            }
            AlertKind::Volumen(v) => {
                unsafe { brush.SetColor(&fg) };
                self.glyph(rt, brush, if v == 0 { '\u{E74F}' } else { '\u{E767}' }, icon_box(18.0 * s), 14.0 * s);
                let pista = D2D_RECT_F { left: a.left + 42.0 * s, top: cy - 3.0 * s, right: a.right - 66.0 * s, bottom: cy + 3.0 * s };
                let barra = |r| D2D1_ROUNDED_RECT { rect: r, radiusX: 3.0 * s, radiusY: 3.0 * s };
                unsafe {
                    brush.SetColor(&color(1.0, 1.0, 1.0, 0.16 * alpha));
                    rt.FillRoundedRectangle(&barra(pista), brush);
                    if v > 0 {
                        brush.SetColor(&fg);
                        rt.FillRoundedRectangle(&barra(D2D_RECT_F { right: pista.left + (pista.right - pista.left) * v as f32 / 100.0, ..pista }), brush);
                    }
                }
                self.i_text(rt, brush, &format!("{v} %"), D2D_RECT_F { left: a.right - 60.0 * s, right: a.right - 16.0 * s, ..a }, 12.5, 700, DWRITE_TEXT_ALIGNMENT_TRAILING, fg);
            }
            AlertKind::Song => {
                let m = self.media.clone().unwrap_or_default();
                let r = icon_box(44.0 * s);
                match self.media_bitmap(rt) {
                    Some(b) => fill_image(dc, &b, r, 10.0 * s, alpha),
                    None => unsafe {
                        brush.SetColor(&hex(0xE8825A, alpha));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 10.0 * s, radiusY: 10.0 * s }, brush);
                    },
                }
                let tx = r.right + 12.0 * s;
                self.i_text(rt, brush, &m.title, D2D_RECT_F { left: tx, top: cy - 20.0 * s, right: a.right - 40.0 * s, bottom: cy }, 14.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.i_text(rt, brush, &m.artist, D2D_RECT_F { left: tx, top: cy, right: a.right - 40.0 * s, bottom: cy + 18.0 * s }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                self.eq_bars(rt, brush, a.right - 24.0 * s, cy, alpha);
            }
            AlertKind::ClaudeDone(title, project, quien) => {
                unsafe { brush.SetColor(&hex(0x5FD68A, alpha)) };
                self.glyph(rt, brush, '\u{E930}', icon_box(28.0 * s), 18.0 * s);
                let head = if project.is_empty() { format!("{quien} ha terminado") } else { format!("{quien} ha terminado en {project}") };
                self.i_text(rt, brush, &head, D2D_RECT_F { left: a.left + 50.0 * s, top: cy - 19.0 * s, right: a.right - 16.0 * s, bottom: cy + 1.0 * s }, 14.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.i_text(rt, brush, &title, D2D_RECT_F { left: a.left + 50.0 * s, top: cy, right: a.right - 16.0 * s, bottom: cy + 18.0 * s }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            }
            AlertKind::ClaudeWaiting(title, project, quien) => {
                unsafe { brush.SetColor(&hex(0xFF6B6B, alpha)) };
                self.glyph(rt, brush, '\u{E72E}', icon_box(28.0 * s), 18.0 * s);
                let head = if project.is_empty() { format!("{quien} espera tu permiso") } else { format!("{quien} espera tu permiso en {project}") };
                self.i_text(rt, brush, &head, D2D_RECT_F { left: a.left + 50.0 * s, top: cy - 19.0 * s, right: a.right - 16.0 * s, bottom: cy + 1.0 * s }, 14.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.i_text(rt, brush, &title, D2D_RECT_F { left: a.left + 50.0 * s, top: cy, right: a.right - 16.0 * s, bottom: cy + 18.0 * s }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            }
            AlertKind::Privacy(app, cam) => {
                let c = if cam { 0x34C759 } else { 0xFF9F0A };
                unsafe { brush.SetColor(&hex(c, alpha)) };
                self.glyph(rt, brush, if cam { '\u{E714}' } else { '\u{E720}' }, icon_box(18.0 * s), 13.0 * s);
                let what = if cam { "Cámara en uso" } else { "Micrófono en uso" };
                self.i_text(rt, brush, what, D2D_RECT_F { left: a.left + 36.0 * s, right: a.left + 170.0 * s, ..a }, 12.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.i_text(rt, brush, &app, D2D_RECT_F { left: a.left + 170.0 * s, right: a.right - 16.0 * s, ..a }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
            }
            AlertKind::Cuenta(name, p, resets) => {
                let c = level_color(p as f32);
                unsafe { brush.SetColor(&windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F { a: alpha, ..c }) };
                self.glyph(rt, brush, '\u{E7BA}', icon_box(28.0 * s), 18.0 * s);
                let title = if p >= 100 { format!("{name}: sesión agotada") } else { format!("{name}: sesión al {p} %") };
                let sub = if resets.is_empty() { String::new() } else { format!("Se reinicia {resets}") };
                self.i_text(rt, brush, &title, D2D_RECT_F { left: a.left + 50.0 * s, top: cy - 19.0 * s, right: a.right - 16.0 * s, bottom: cy + 1.0 * s }, 14.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.i_text(rt, brush, &sub, D2D_RECT_F { left: a.left + 50.0 * s, top: cy, right: a.right - 16.0 * s, bottom: cy + 18.0 * s }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            }
            AlertKind::Version(v, nota) => {
                // Losa del color de acento con la flecha (como el botón del dock), título, novedad y botón.
                let r = icon_box(40.0 * s);
                unsafe {
                    brush.SetColor(&crate::gfx::acento(alpha));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 11.0 * s, radiusY: 11.0 * s }, brush);
                    brush.SetColor(&crate::gfx::sobre_acento(alpha));
                }
                self.glyph(rt, brush, '\u{E896}', r, 18.0 * s);
                let btn = D2D_RECT_F { left: a.right - 108.0 * s, top: cy - 15.0 * s, right: a.right - 14.0 * s, bottom: cy + 15.0 * s };
                self.island.hits.push((btn, IHit::Actualizar));
                let hover = self.island.hover_hit == Some(IHit::Actualizar);
                unsafe {
                    brush.SetColor(&crate::gfx::acento(if hover { 1.0 } else { 0.85 } * alpha));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: btn, radiusX: 15.0 * s, radiusY: 15.0 * s }, brush);
                }
                self.i_text(rt, brush, "Actualizar", btn, 12.5, 700, DWRITE_TEXT_ALIGNMENT_CENTER, crate::gfx::sobre_acento(alpha));
                let tx = r.right + 12.0 * s;
                self.i_text(rt, brush, &format!("liquid-shell {v}"), D2D_RECT_F { left: tx, top: cy - 19.0 * s, right: btn.left - 10.0 * s, bottom: cy + 1.0 * s }, 14.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.i_text(rt, brush, &nota, D2D_RECT_F { left: tx, top: cy, right: btn.left - 10.0 * s, bottom: cy + 18.0 * s }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            }
            AlertKind::Claude(p) => {
                let c = level_color(p as f32);
                unsafe { brush.SetColor(&windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F { a: alpha, ..c }) };
                self.glyph(rt, brush, '\u{E7BA}', icon_box(28.0 * s), 18.0 * s);
                let title = if p >= 100 { "Sesión de Claude agotada".to_string() } else { format!("Claude: sesión al {p} %") };
                let sub = self
                    .claude
                    .as_ref()
                    .and_then(|u| u.session.as_ref())
                    .map(|l| format!("Se reinicia {}", l.resets))
                    .unwrap_or_default();
                self.i_text(rt, brush, &title, D2D_RECT_F { left: a.left + 50.0 * s, top: cy - 19.0 * s, right: a.right - 16.0 * s, bottom: cy + 1.0 * s }, 14.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.i_text(rt, brush, &sub, D2D_RECT_F { left: a.left + 50.0 * s, top: cy, right: a.right - 16.0 * s, bottom: cy + 18.0 * s }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            }
        }
    }

    fn island_expanded(&mut self, dc: &windows::Win32::Graphics::Direct2D::ID2D1DeviceContext, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, a: D2D_RECT_F, alpha: f32) {
        let s = self.scale_dpi;
        let fg = color(1.0, 1.0, 1.0, 0.96 * alpha);
        let muted = color(1.0, 1.0, 1.0, 0.55 * alpha);
        let (l, t, r) = (a.left + PAD * s, a.top + PAD * s, a.right - PAD * s);
        let mid = l + 262.0 * s;

        // --- Música ---
        let art = 56.0 * s;
        let art_r = D2D_RECT_F { left: l, top: t, right: l + art, bottom: t + art };
        let m = self.media.clone();
        match (&m, self.media_bitmap(rt)) {
            (Some(_), Some(b)) => fill_image(dc, &b, art_r, 12.0 * s, alpha),
            _ => unsafe {
                brush.SetColor(&color(1.0, 1.0, 1.0, 0.10 * alpha));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: art_r, radiusX: 12.0 * s, radiusY: 12.0 * s }, brush);
                brush.SetColor(&muted);
                self.glyph(rt, brush, '\u{EC4F}', art_r, 20.0 * s);
            },
        }
        let tx = l + art + 12.0 * s;
        match &m {
            Some(m) => {
                self.island.hits.push((art_r, IHit::OpenMedia));
                self.i_text(rt, brush, &m.title, D2D_RECT_F { left: tx, top: t, right: mid - 12.0 * s, bottom: t + 18.0 * s }, 13.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.i_text(rt, brush, &m.artist, D2D_RECT_F { left: tx, top: t + 18.0 * s, right: mid - 12.0 * s, bottom: t + 34.0 * s }, 11.5, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                // Progreso
                if m.duration > 0.0 {
                    let frac = (m.position_now() / m.duration).clamp(0.0, 1.0) as f32;
                    let pr = D2D_RECT_F { left: tx, top: t + 38.0 * s, right: mid - 16.0 * s, bottom: t + 41.0 * s };
                    unsafe {
                        brush.SetColor(&color(1.0, 1.0, 1.0, 0.14 * alpha));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: pr, radiusX: 1.5 * s, radiusY: 1.5 * s }, brush);
                        brush.SetColor(&fg);
                        let w = (pr.right - pr.left) * frac;
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { right: pr.left + w.max(3.0 * s), ..pr }, radiusX: 1.5 * s, radiusY: 1.5 * s }, brush);
                    }
                    let tr = D2D_RECT_F { left: mid - 96.0 * s, top: t + 46.0 * s, right: mid - 16.0 * s, bottom: t + 62.0 * s };
                    let left = format!("-{}", media::fmt_time(m.duration - m.position_now()));
                    self.i_text(rt, brush, &left, tr, 10.5, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
                }
                // Controles
                let cy = t + 55.0 * s;
                let mut x = tx + 12.0 * s;
                for h in [IHit::Prev, IHit::Play, IHit::Next] {
                    let rad = 13.0 * s;
                    let br = D2D_RECT_F { left: x - rad, top: cy - rad, right: x + rad, bottom: cy + rad };
                    self.island.hits.push((br, h));
                    self.i_hover(rt, brush, h, br, rad, 0.0);
                    unsafe { brush.SetColor(&fg) };
                    let g = match h {
                        IHit::Prev => '\u{E892}',
                        IHit::Next => '\u{E893}',
                        _ if m.playing => '\u{E769}',
                        _ => '\u{E768}',
                    };
                    self.glyph(rt, brush, g, br, if h == IHit::Play { 15.0 * s } else { 12.0 * s });
                    x += 34.0 * s;
                }
            }
            None => {
                self.i_text(rt, brush, "Nada sonando", D2D_RECT_F { left: tx, top: t + 6.0 * s, right: mid - 12.0 * s, bottom: t + 26.0 * s }, 13.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.i_text(rt, brush, "Pon música en Spotify o el navegador", D2D_RECT_F { left: tx, top: t + 26.0 * s, right: mid - 8.0 * s, bottom: t + 44.0 * s }, 11.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            }
        }

        // --- Claude ---
        if self.cfg.claude {
            let claude_r = D2D_RECT_F { left: mid - 6.0 * s, top: t - 6.0 * s, right: r + 6.0 * s, bottom: t + art + 4.0 * s };
            self.island.hits.push((claude_r, IHit::Claude));
            self.i_hover(rt, brush, IHit::Claude, claude_r, 12.0 * s, 0.0);
            let u = self.claude.clone();
            let rows = [("Sesión", u.as_ref().and_then(|u| u.session.clone())), ("Semana", u.as_ref().and_then(|u| u.week.clone()))];
            for (n, (name, lim)) in rows.iter().enumerate() {
                let y = t + n as f32 * 28.0 * s;
                let row = D2D_RECT_F { left: mid, top: y, right: r, bottom: y + 16.0 * s };
                self.i_text(rt, brush, name, row, 11.5, 600, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                let (pct, c) = match lim {
                    Some(l) => (l.pct, level_color(l.pct as f32)),
                    None => (0, muted),
                };
                let c = windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F { a: alpha, ..c };
                let label = lim.as_ref().map(|l| format!("{} %", l.pct)).unwrap_or_else(|| "--".into());
                self.i_text(rt, brush, &label, row, 12.0, 700, DWRITE_TEXT_ALIGNMENT_TRAILING, c);
                let track = D2D_RECT_F { left: mid, top: y + 19.0 * s, right: r, bottom: y + 23.0 * s };
                unsafe {
                    brush.SetColor(&color(1.0, 1.0, 1.0, 0.12 * alpha));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: 2.0 * s, radiusY: 2.0 * s }, brush);
                    brush.SetColor(&c);
                    let w = (track.right - track.left) * (pct.min(100) as f32 / 100.0);
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { right: track.left + w.max(4.0 * s), ..track }, radiusX: 2.0 * s, radiusY: 2.0 * s }, brush);
                }
            }
        }

        // --- Actividad: sesiones de Claude Code y Codex, y micrófono/cámara ---
        let mut y = t + 80.0 * s;
        if self.activity_rows() > 0 {
            unsafe {
                brush.SetColor(&color(1.0, 1.0, 1.0, 0.08 * alpha));
                rt.FillRectangle(&D2D_RECT_F { left: l, top: y - 8.0 * s, right: r, bottom: y - 7.0 * s }, brush);
            }
            let sessions: Vec<crate::activity::Session> = self.activity.sessions.iter().take(3).cloned().collect();
            for ses in &sessions {
                let row = D2D_RECT_F { left: l, top: y, right: r, bottom: y + 22.0 * s };
                let cy = y + 11.0 * s;
                if ses.waiting {
                    unsafe { brush.SetColor(&hex(0xFF6B6B, alpha)) };
                    self.glyph(rt, brush, '\u{E72E}', D2D_RECT_F { left: l - 2.0 * s, right: l + 16.0 * s, ..row }, 11.0 * s);
                } else if ses.working {
                    self.spinner(rt, brush, l + 7.0 * s, cy, 4.5 * s, alpha);
                } else {
                    unsafe { brush.SetColor(&hex(0x5FD68A, alpha)) };
                    self.glyph(rt, brush, '\u{E73E}', D2D_RECT_F { left: l - 2.0 * s, right: l + 16.0 * s, ..row }, 11.0 * s);
                }
                let title = if ses.title.is_empty() { ses.project.clone() } else { ses.title.clone() };
                self.i_text(rt, brush, &title, D2D_RECT_F { left: l + 22.0 * s, right: r - 150.0 * s, ..row }, 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                // Sin título, el proyecto ya está a la izquierda: aquí, quién trabaja.
                let donde = if ses.title.is_empty() { quien(ses).to_string() } else { ses.project.clone() };
                let state = if ses.working {
                    let secs = self.island.working_since.get(&ses.id).map(|t| t.elapsed()).unwrap_or_default();
                    format!("{donde} · trabajando {}", fmt_left(secs))
                } else if ses.waiting {
                    format!("{donde} · espera tu permiso")
                } else {
                    let mins = ses.modified.elapsed().unwrap_or_default().as_secs() / 60;
                    let when = if mins == 0 { "ahora".to_string() } else { format!("hace {mins} min") };
                    format!("{donde} · terminó {when}")
                };
                self.i_text(rt, brush, &state, D2D_RECT_F { left: r - 150.0 * s, ..row }, 11.0, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, if ses.waiting { hex(0xFF6B6B, alpha) } else if ses.working { hex(0xE8825A, alpha) } else { muted });
                y += 24.0 * s;
            }
            if self.privacy_active() {
                let row = D2D_RECT_F { left: l, top: y, right: r, bottom: y + 22.0 * s };
                self.privacy_dots(rt, brush, l + 10.0 * s, y + 11.0 * s, alpha);
                let mut parts = Vec::new();
                if !self.activity.mic.is_empty() {
                    parts.push(format!("Micrófono: {}", self.activity.mic.join(", ")));
                }
                if !self.activity.cam.is_empty() {
                    parts.push(format!("Cámara: {}", self.activity.cam.join(", ")));
                }
                self.i_text(rt, brush, &parts.join("   ·   "), D2D_RECT_F { left: l + 22.0 * s, ..row }, 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                y += 24.0 * s;
            }
            y += 8.0 * s;
        }
        // --- Fila inferior: portapapeles, captura ---
        unsafe {
            brush.SetColor(&color(1.0, 1.0, 1.0, 0.08 * alpha));
            rt.FillRectangle(&D2D_RECT_F { left: l, top: y - 8.0 * s, right: r, bottom: y - 7.0 * s }, brush);
        }
        let chip_h = 30.0 * s;
        let mut x = l;
        let chip = |this: &mut Dock, x: f32, h: IHit, g: Option<char>, label: &str, w: f32, accent: bool| -> f32 {
            let br = D2D_RECT_F { left: x, top: y + 6.0 * s, right: x + w * s, bottom: y + 6.0 * s + chip_h };
            this.island.hits.push((br, h));
            this.i_hover(rt, brush, h, br, chip_h / 2.0, 0.08 * alpha);
            let c = if accent { hex(0xFFB347, alpha) } else { color(1.0, 1.0, 1.0, 0.95 * alpha) };
            let mut tl = br.left + 10.0 * s;
            if let Some(g) = g {
                unsafe { brush.SetColor(&c) };
                this.glyph(rt, brush, g, D2D_RECT_F { left: br.left + 6.0 * s, right: br.left + 28.0 * s, ..br }, 12.0 * s);
                tl = br.left + 28.0 * s;
            }
            this.i_text(rt, brush, label, D2D_RECT_F { left: tl, right: br.right - 8.0 * s, ..br }, 12.0, 600, if g.is_some() { DWRITE_TEXT_ALIGNMENT_LEADING } else { DWRITE_TEXT_ALIGNMENT_CENTER }, c);
            br.right + 6.0 * s
        };
        let n = self.island.clips.len();
        x = chip(self, x, IHit::Clipboard, Some('\u{E77F}'), &format!("Copiados · {n}"), 122.0, false);
        let _ = chip(self, x, IHit::Capture, Some('\u{E722}'), "Captura", 86.0, false);
    }

    fn island_clip_view(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, a: D2D_RECT_F, alpha: f32) {
        let s = self.scale_dpi;
        let fg = color(1.0, 1.0, 1.0, 0.96 * alpha);
        let muted = color(1.0, 1.0, 1.0, 0.55 * alpha);
        let (l, t, r) = (a.left + PAD * s, a.top + 12.0 * s, a.right - PAD * s);
        let back = D2D_RECT_F { left: l - 6.0 * s, top: t, right: l + 150.0 * s, bottom: t + 28.0 * s };
        self.island.hits.push((back, IHit::ClipBack));
        self.i_hover(rt, brush, IHit::ClipBack, back, 14.0 * s, 0.0);
        unsafe { brush.SetColor(&fg) };
        self.glyph(rt, brush, '\u{E76B}', D2D_RECT_F { left: l - 4.0 * s, right: l + 18.0 * s, ..back }, 12.0 * s);
        self.i_text(rt, brush, "Portapapeles", D2D_RECT_F { left: l + 20.0 * s, ..back }, 13.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
        if !self.island.clips.is_empty() {
            let clear = D2D_RECT_F { left: r - 74.0 * s, top: t, right: r + 6.0 * s, bottom: t + 28.0 * s };
            self.island.hits.push((clear, IHit::ClipClear));
            self.i_hover(rt, brush, IHit::ClipClear, clear, 14.0 * s, 0.0);
            self.i_text(rt, brush, "Borrar", clear, 12.0, 600, DWRITE_TEXT_ALIGNMENT_CENTER, muted);
        }
        let mut y = t + 36.0 * s;
        if self.island.clips.is_empty() {
            self.i_text(rt, brush, "Lo que copies aparecerá aquí (solo en memoria)", D2D_RECT_F { left: l, top: y, right: r, bottom: y + 28.0 * s }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
        }
        let clips: Vec<String> = self.island.clips.iter().map(|c| one_line(c)).collect();
        for (i, c) in clips.iter().enumerate() {
            let row = D2D_RECT_F { left: l - 6.0 * s, top: y, right: r + 6.0 * s, bottom: y + 30.0 * s };
            self.island.hits.push((row, IHit::ClipItem(i)));
            self.i_hover(rt, brush, IHit::ClipItem(i), row, 10.0 * s, 0.05 * alpha);
            self.i_text(rt, brush, c, D2D_RECT_F { left: l + 4.0 * s, right: r - 4.0 * s, ..row }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            y += 32.0 * s;
        }
    }
}
