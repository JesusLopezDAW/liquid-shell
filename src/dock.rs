//! Ventana del dock: disposición, dibujo con Direct2D, ratón y animaciones.
//!
//! La ventana es algo mayor que la cápsula de cristal: deja sitio arriba y a los lados para la
//! magnificación (los iconos crecen hacia arriba y la cápsula se ensancha, como en macOS).
//! En reposo la ventana se recorta a la cápsula con una región, así que los clics alrededor
//! llegan a lo que haya debajo.
//!
//! Consumo: sin animaciones activas no hay temporizadores de 60 fps; solo se redibuja cuando
//! algo cambia (ventanas, foco, ratón encima, datos de los widgets).

mod ajustes;
mod buscador;
mod calendario;
mod inicio;
mod island;
mod widgets;

use std::collections::HashMap;
use std::time::Instant;

use windows::UI::Color;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_ROUNDED_RECT, ID2D1Bitmap, ID2D1DeviceContext, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateRectRgn, EndPaint, GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow,
    PAINTSTRUCT, SetWindowRgn,
};
use windows::Win32::Graphics::Imaging::IWICBitmapSource;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_A, VK_LWIN, VK_N, VK_X};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetCursorPos, GetForegroundWindow, GetWindowLongW, GetWindowRect, HWND_TOPMOST, IsIconic, KillTimer,
    SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetTimer, SetWindowPos, WS_THICKFRAME,
};
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use crate::apps::{self, AppKey, AppWindow, Pinned};
use crate::claude::{self, Shared as ClaudeShared, Usage};
use crate::gfx::{self, Text, color, hex, ink, level_color, paper};
use crate::glasswin::{Comp, GlassWindow};
use crate::media::{self, Media};
use crate::tray::{self, TrayIcon};
use crate::icons::IconCache;
use crate::menu::{self, Entry};
use crate::panel::Panel;
use crate::sysinfo::{self, Clock, Cpu, Ram};
use crate::tooltip::Tooltip;

pub const TIMER_ANIM: usize = 1;
pub const TIMER_EDGE: usize = 2;
pub const TIMER_SYS: usize = 3;
pub const TIMER_TIP: usize = 4;
pub const TIMER_MEDIA: usize = 5;
pub const TIMER_PANEL_ANIM: usize = 10;
/// Comprobación agrupada de ventanas encima (ráfagas de eventos de juegos, parpadeos).
pub const TIMER_OVERLAP: usize = 12;
pub const TIMER_CASCADA: usize = 14;
/// Atajo de teclado del menú de inicio (`WM_HOTKEY`).
const ATAJO_INICIO: i32 = 1;
/// La tecla Windows sola (ver `tecla_win`).
const ATAJO_WIN: i32 = 2;
/// Win + 1; hasta Win + 9 van seguidos.
const ATAJO_APP: i32 = 11;
pub use ajustes::TIMER_METER;
pub use inicio::{TIMER_CURSOR, WM_INICIO};
pub use widgets::WM_WIDGET;
pub use island::{TIMER_ISLAND_ALERT, TIMER_ISLAND_ANIM, TIMER_ISLAND_HOVER, TIMER_ISLAND_TICK, WM_ISLAND};

// Medidas en píxeles lógicos. Rejilla de 4: icono 32, márgenes 12, cápsula 56.
const ICON: f32 = 32.0;
const GAP: f32 = 12.0;
const SEP: f32 = 12.0; // hueco extra donde va el separador apps | widgets
const PAD_X: f32 = 14.0;
const PAD_Y: f32 = 12.0;
const CAP_H: f32 = PAD_Y * 2.0 + ICON;
const RADIUS: f32 = 18.0;
const MARGIN_BOTTOM: f32 = 8.0;
// Magnificación
const MAG_MAX: f32 = 1.55; // escala del icono bajo el ratón
const MAG_RANGE: f32 = 2.4 * (ICON + GAP); // distancia a la que deja de notarse
const HEAD: f32 = (MAG_MAX - 1.0) * ICON + 6.0; // sitio libre encima de la cápsula
const EXTRA_W: f32 = 72.0; // sitio libre a los lados (se reparte entre los dos)
// Rebote al abrir una app (hasta que sale su ventana o pasa este tiempo)
const BOUNCE_SECS: f32 = 3.0;
const BOUNCE_H: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)] // Media: la música vive ahora en la isla
pub enum Kind {
    /// Botón de inicio: a la izquierda del todo, antes de una raya. Abre nuestro menú (o el de Windows).
    Inicio,
    App,
    Claude,
    System,
    Clock,
    /// Hay una versión nueva: a la derecha del todo, tras una raya; al pulsarlo se actualiza.
    Actualizar,
    Media,
    Tray,
    /// Escritorios virtuales, si hay más de uno: pulsar pasa al siguiente.
    Escritorios,
}

/// Qué muestra el panel emergente.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PanelKind {
    Claude,
    Prod,
    Media,
    Tray,
    Settings,
    Inicio,
    Calendario,
}

/// Zonas pulsables dentro del panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
enum Hit {
    /// Color de acento (Configuración › Apariencia).
    Acento(usize),
    /// Los widgets del escritorio, a su columna.
    OrdenarWidgets,
    MediaPrev,
    MediaPlay,
    MediaNext,
    MediaOpen,
    Tray(usize),
    VolMute,
    VolBar,
    QuickSettings,
    Notifications,
    Device(usize),
    Session(usize),
    Wifi,
    Bluetooth,
    Network,
    Settings,
    DarkMode,
    CaptureShot,
    BrightBar,
    Day(usize),
    ProdDetail,
    ProdOpenClaude,
    // Configuración
    Opt(ajustes::Opt),
    Seg(ajustes::Seg, usize),
    AccLogin,
    AccLogout,
    /// Cambiar el color de la cuenta n.
    AcctColor(usize),
    /// Iniciar sesión de nuevo / cambiar el nombre de la cuenta n.
    AcctLogin(usize),
    AcctRename(usize),
    AddClaude,
    AddCodex,
    OpenSettings,
    /// Descargar e instalar la versión nueva (o reintentar).
    Actualizar,
    /// Algo del menú de inicio.
    Ini(inicio::Zona),
    /// Algo del calendario.
    Cal(calendario::Zona),
}

/// Icono que se está arrastrando para reordenar.
struct Drag {
    key: String,
    start_x: i32,
    active: bool,
    /// X lógica del ratón y distancia entre el ratón y el centro del icono al empezar.
    x: f32,
    grab: f32,
}

/// Identificador estable de un elemento del dock (para guardar el orden).
fn item_key(it: &Item) -> String {
    if let Some(p) = &it.pinned {
        return format!("pin:{}", p.launch);
    }
    match &it.key {
        Some(AppKey::Aumid(a)) => format!("aumid:{a}"),
        Some(AppKey::Exe(e)) => format!("exe:{}", apps::sin_version(e)),
        None => it.icon_source.clone(),
    }
}

/// ¿La cuenta es de Codex? (`codex` o `codex:.codex-2`…)
fn es_codex(cuenta: Option<&str>) -> bool {
    cuenta.is_some_and(|c| c == "codex" || c.starts_with("codex:"))
}

/// Página de uso de una cuenta (`None` = la principal de Claude).
fn url_uso(cuenta: Option<&str>) -> &'static str {
    if es_codex(cuenta) { "https://chatgpt.com/codex/settings/usage" } else { "https://claude.ai/settings/usage" }
}

pub struct Item {
    pub kind: Kind,
    pub pinned: Option<Pinned>,
    pub key: Option<AppKey>,
    pub windows: Vec<HWND>,
    pub icon_source: String,
    pub name: String,
    /// Widget de uso de otra cuenta (id de `cuentas`); `None` = la cuenta principal de Claude.
    pub acct: Option<String>,
}

impl Item {
    fn widget(kind: Kind) -> Self {
        Self {
            kind,
            pinned: None,
            key: None,
            windows: Vec::new(),
            icon_source: format!("widget:{kind:?}"),
            name: String::new(),
            acct: None,
        }
    }
}

/// Disposición de un instante: centro y escala de cada elemento y la cápsula, en lógicos
/// relativos a la ventana.
struct Frame {
    centers: Vec<f32>,
    scales: Vec<f32>,
    cap_left: f32,
    cap_w: f32,
}

/// Lo propio de cada pantalla: su ventana del dock, su isla y el estado de ratón y animación.
///
/// El `Dock` guarda en sus campos la pantalla "en uso" y las demás aquí; `usar` las intercambia.
/// Así todo el código del dock sigue hablando de `self.hwnd`, `self.island`... y los datos
/// (apps, Claude, música, paneles) existen una sola vez para todas las pantallas.
pub struct Pantalla {
    hwnd: HWND,
    glass: GlassWindow,
    island: island::Island,
    mon: RECT,
    con_dock: bool,
    con_isla: bool,
    cursor_x: f32,
    inside: bool,
    mag: f32,
    full_region: bool,
    hidden: bool,
    visible_frac: f32,
    last_tick: Instant,
    scale_dpi: f32,
    win_size: (i32, i32),
    hover: Option<usize>,
    pressed: Option<usize>,
    drag: Option<Drag>,
    slide: HashMap<String, f32>,
    island_ctx: (bool, bool),
    gen_visto: u64,
    fs_visto: Option<Instant>,
}

/// Pantallas conectadas (zona entera), la principal primero.
fn monitores() -> Vec<RECT> {
    use windows::Win32::Foundation::{LPARAM, TRUE};
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
    use windows::core::BOOL;
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        unsafe {
            let v = &mut *(lp.0 as *mut Vec<RECT>);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(m, &mut mi).as_bool() {
                // MONITORINFOF_PRIMARY = 1
                if mi.dwFlags & 1 != 0 { v.insert(0, mi.rcMonitor) } else { v.push(mi.rcMonitor) }
            }
        }
        TRUE
    }
    let mut v: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    if v.is_empty() {
        v.push(RECT { left: 0, top: 0, right: 1920, bottom: 1080 });
    }
    v
}

pub struct Dock {
    pub hwnd: HWND,
    /// Ventana del dock de la pantalla principal: dueña de paneles, menús y temporizadores comunes.
    main_hwnd: HWND,
    mon: RECT,
    /// Esta pantalla enseña el dock / la isla (Configuración › Pantallas).
    con_dock: bool,
    con_isla: bool,
    /// Pantallas: la que está en uso vive en los campos del dock (su hueco es `None`).
    pantallas: Vec<Option<Pantalla>>,
    cur: usize,
    /// Pantalla donde se abrió el panel y el menú (sus clics y temporizadores van a ella).
    panel_pant: usize,
    menu_pant: usize,
    /// Cambia cada vez que se rehacen los elementos; cada pantalla recoloca su dock al verlo.
    items_gen: u64,
    gen_visto: u64,
    /// Giro de la rueda sobre el dock que aún no llega a un paso.
    giro: i32,
    /// Algo común cambió (datos, tema, orden): repintar también las demás pantallas.
    repintar: bool,
    /// Pantallas conectadas (para la Configuración).
    n_monitores: usize,
    /// Última vez que esta pantalla vio un juego a pantalla completa (para no parpadear).
    fs_visto: Option<Instant>,
    /// Respuesta de Windows sobre pantalla completa (se pregunta como mucho cada segundo).
    fs_cache: (Instant, bool),
    /// Hay una comprobación de ventanas programada (agrupa ráfagas de eventos).
    pub overlap_pendiente: bool,
    /// Última comprobación completa y si el ratón andaba junto a un borde (ver `vigilar_borde`).
    overlap_at: Instant,
    borde_cerca: bool,
    /// Dónde estaba el ratón y desde cuándo (ver `cada_borde`).
    raton_en: (POINT, Instant),
    /// Última vez que el ratón estuvo en el dock o en el borde que lo saca (ver `GRACIA`).
    raton_visto: Option<Instant>,
    /// Hay un juego (o vídeo) a pantalla completa: todas las ventanas de liquid-shell se ocultan
    /// del todo. Una ventana de cristal, aunque esté fuera de la pantalla, obliga a Windows a
    /// componer esa pantalla y con juegos en "ventana sin bordes" el ratón va a tirones.
    modo_juego: bool,
    /// App sobre la que está parado un archivo arrastrado, desde cuándo y si ya se ha sacado.
    arrastre_app: Option<(String, Instant, bool)>,
    /// Alt+Espacio está pedido, pero ya lo tiene otro programa.
    atajo_ocupado: bool,
    win_ocupada: bool,
    /// Volver a mirar el aviso de versión nueva al salir de un juego.
    repetir_aviso: bool,
    pub own_pid: u32,
    pinned: Vec<Pinned>,
    windows: Vec<AppWindow>,
    pub items: Vec<Item>,
    icons: IconCache,
    d2d: ID2D1Factory,
    text: Text,
    stroke: Option<ID2D1StrokeStyle>,
    comp: Comp,
    /// Widgets del escritorio (vacío si están apagados).
    widgets: Vec<widgets::Widget>,
    /// Lo guardado de cada uno (`widgets.txt`) y el del último clic derecho.
    wid_guardado: widgets::Guardados,
    wid_menu: usize,
    /// Apartado abierto de la Configuración.
    aj_pagina: usize,
    glass: GlassWindow,
    bitmaps: HashMap<String, Option<ID2D1Bitmap>>,
    tip: Tooltip,
    panel: Panel,
    names: HashMap<String, String>,
    /// Elemento del menú abierto, por su clave: los índices cambian si se abre o cierra una app.
    menu_target: Option<String>,
    menu_windows: Vec<HWND>,
    hover: Option<usize>,
    pressed: Option<usize>,
    pub foreground: HWND,
    // Magnificación
    cursor_x: f32, // última X del ratón (lógica, relativa a la ventana)
    inside: bool,  // el ratón está sobre el dock
    mag: f32,      // 0 = en reposo, 1 = magnificación completa
    full_region: bool,
    // Mostrar / ocultar
    pub hidden: bool,
    visible_frac: f32, // 1 = totalmente visible, 0 = escondido bajo el borde
    last_tick: Instant,
    scale_dpi: f32,
    win_size: (i32, i32),
    // Datos de los widgets
    cpu: Cpu,
    cpu_pct: f32,
    /// CPU y RAM que se ven dibujadas.
    anillos: (f32, f32),
    ram: Ram,
    clock: Clock,
    claude_shared: ClaudeShared,
    claude: Option<Usage>,
    media_shared: media::Shared,
    media: Option<Media>,
    media_bmp: Option<(u64, Option<ID2D1Bitmap>)>,
    tray: Vec<TrayIcon>,
    tray_bmps: HashMap<u64, Option<ID2D1Bitmap>>,
    // Panel
    panel_kind: Option<PanelKind>,
    hits: Vec<(D2D_RECT_F, Hit)>,
    panel_hover: Option<Hit>,
    volume: Option<(f32, bool)>,
    vol_drag: bool,
    devices: Vec<crate::audio::Device>,
    control_shared: crate::control::Shared,
    control: crate::control::State,
    bright_drag: bool,
    bright_sent: Instant,
    // Panel de Claude: animación al abrir y día elegido en la gráfica
    panel_anim: f32,
    /// El próximo panel se abre desde la isla (se coloca debajo de ella).
    pub panel_from_island: bool,
    detail_anim: f32,
    sel_day: usize,
    anim_last: Instant,
    pub island: island::Island,
    activity_shared: crate::activity::Shared,
    activity: crate::activity::Activity,
    /// Sesiones terminadas que ya viste en el panel (id, hora de escritura): sin insignia.
    seen: Vec<(String, std::time::SystemTime)>,
    // Orden y arrastre
    order: Vec<String>,
    drag: Option<Drag>,
    slide: HashMap<String, f32>,
    // Configuración
    cfg: crate::config::Ajustes,
    theme_applied: bool,
    medidor: crate::medidor::Medidor,
    lectura: crate::medidor::Lectura,
    cuenta: crate::cuenta::Cuenta,
    logout_confirm: bool,
    /// Posición animada de cada interruptor (0 = apagado, 1 = encendido).
    /// Interruptores: posición del pomo y "lente" al pulsar (muelles).
    sw: HashMap<ajustes::Opt, (gfx::Muelle, gfx::Muelle)>,
    /// Selectores: posición de la burbuja (en número de opción).
    segs: HashMap<ajustes::Seg, gfx::Muelle>,
    /// Última situación de la ventana de delante para la isla: (pantalla completa, maximizada).
    island_ctx: (bool, bool),
    /// Apartado de Productividad: (primer elemento, uno más allá del último).
    prod: Option<(usize, usize)>,
    /// Cuentas detectadas (Claude y Codex) y el uso de las que no son la principal.
    cuentas: Vec<crate::cuentas::Cuenta>,
    usos: Vec<(String, crate::cuentas::Uso)>,
    /// Menú contextual: lista de accesos mostrada, app a la que pertenece y X donde se abrió.
    menu_jumps: Vec<crate::jumplist::JItem>,
    menu_app: String,
    menu_x: i32,
    /// Menú de inicio.
    ini: inicio::Inicio,
    /// Actualizaciones: estado que comparte el hilo de GitHub, copia local y última versión avisada.
    pub act_shared: crate::actualizar::Shared,
    pub esc_shared: crate::escritorios::Shared,
    escritorios: crate::escritorios::Escritorios,
    cal: calendario::Calendario,
    act: crate::actualizar::Estado,
    act_avisada: String,
    /// Bandeja: iconos que se están yendo (dueño, uid, avance) y la lista que queda al acabar.
    tray_saliendo: Vec<(isize, u32, f32)>,
    tray_pendiente: Option<Vec<TrayIcon>>,
    /// Animaciones de Mac: iconos que rebotan al abrir su app y los que acaban de aparecer.
    bounce: HashMap<String, Instant>,
    appear: HashMap<String, f32>,
}

impl Dock {
    pub fn new(
        hwnd: HWND,
        own_pid: u32,
        claude_shared: ClaudeShared,
        media_shared: media::Shared,
        activity_shared: crate::activity::Shared,
    ) -> windows::core::Result<Self> {
        // El tema se decide antes de crear el cristal, que toma su velo de él.
        let cfg = crate::config::load_ajustes();
        gfx::set_light(match cfg.tema {
            crate::config::Tema::Oscuro => false,
            crate::config::Tema::Claro => true,
            crate::config::Tema::Auto => crate::config::windows_light(),
        });
        gfx::set_acento(gfx::ACENTOS[cfg.acento]);
        crate::idioma::elegir(crate::config::IDIOMAS[cfg.idioma]);
        crate::claude::set_enabled(cfg.claude);
        let comp = Comp::new()?;
        let glass = GlassWindow::new(&comp, hwnd, Color { A: 150, R: 22, G: 22, B: 26 })?;
        let d2d: ID2D1Factory = comp.factory.cast()?;
        let tip = Tooltip::new(hwnd, &comp)?;
        let panel = Panel::new(&comp, hwnd)?;
        menu::init(&comp, hwnd)?;
        crate::preview::init(&comp)?;
        let stroke = gfx::round_stroke(&d2d);
        let mut cpu = Cpu::default();
        cpu.sample();
        let comp_ref = &comp;
        let island_init = island::Island::new(comp_ref, hwnd, true)?;
        let mon = unsafe {
            let m = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(m, &mut mi);
            mi.rcMonitor
        };
        let mut dock = Self {
            hwnd,
            main_hwnd: hwnd,
            mon,
            con_dock: true,
            con_isla: true,
            pantallas: vec![None],
            cur: 0,
            panel_pant: 0,
            menu_pant: 0,
            items_gen: 0,
            gen_visto: 0,
            repintar: false,
            giro: 0,
            n_monitores: 1,
            fs_visto: None,
            fs_cache: (Instant::now() - std::time::Duration::from_secs(10), false),
            overlap_pendiente: false,
            modo_juego: false,
            atajo_ocupado: false,
            win_ocupada: false,
            arrastre_app: None,
            repetir_aviso: false,
            own_pid,
            pinned: crate::config::load_pins(),
            windows: Vec::new(),
            items: Vec::new(),
            icons: IconCache::new()?,
            d2d,
            text: Text::new()?,
            stroke,
            comp,
            glass,
            widgets: Vec::new(),
            wid_guardado: widgets::cargar(),
            wid_menu: 0,
            aj_pagina: 0,
            bitmaps: HashMap::new(),
            tip,
            panel,
            names: HashMap::new(),
            menu_target: None,
            overlap_at: Instant::now(),
            borde_cerca: false,
            raton_en: (POINT::default(), Instant::now()),
            raton_visto: None,
            ini: Default::default(),
            menu_windows: Vec::new(),
            hover: None,
            pressed: None,
            foreground: HWND::default(),
            cursor_x: 0.0,
            inside: false,
            mag: 0.0,
            full_region: true,
            hidden: false,
            visible_frac: 1.0,
            last_tick: Instant::now(),
            scale_dpi: 1.0,
            win_size: (0, 0),
            cpu,
            cpu_pct: 0.0,
            anillos: (0.0, 0.0),
            ram: sysinfo::ram(),
            clock: sysinfo::clock(),
            claude_shared,
            claude: None,
            media_shared,
            media: None,
            media_bmp: None,
            tray: Vec::new(),
            tray_bmps: HashMap::new(),
            panel_kind: None,
            hits: Vec::new(),
            panel_hover: None,
            volume: None,
            vol_drag: false,
            devices: Vec::new(),
            control_shared: Default::default(),
            control: Default::default(),
            bright_drag: false,
            bright_sent: Instant::now(),
            panel_anim: 1.0,
            panel_from_island: false,
            detail_anim: 1.0,
            sel_day: 6,
            anim_last: Instant::now(),
            island: island_init,
            activity_shared,
            activity: Default::default(),
            seen: Vec::new(),
            order: crate::config::load_order(),
            drag: None,
            slide: HashMap::new(),
            cfg,
            theme_applied: true,
            medidor: crate::medidor::Medidor::new(),
            lectura: Default::default(),
            cuenta: Default::default(),
            logout_confirm: false,
            sw: HashMap::new(),
            segs: HashMap::new(),
            island_ctx: (false, false),
            prod: None,
            cuentas: crate::cuentas::buscar(),
            usos: Vec::new(),
            menu_jumps: Vec::new(),
            menu_app: String::new(),
            menu_x: 0,
            act_shared: Default::default(),
            esc_shared: Default::default(),
            escritorios: Default::default(),
            cal: Default::default(),
            act: Default::default(),
            act_avisada: String::new(),
            tray_saliendo: Vec::new(),
            tray_pendiente: None,
            bounce: HashMap::new(),
            appear: HashMap::new(),
        };
        dock.refresh_windows();
        unsafe {
            SetTimer(Some(hwnd), TIMER_SYS, dock.cfg.refresco * 1000, None);
        }
        Ok(dock)
    }

    // -----------------------------------------------------------------------------------------
    // Varias pantallas
    // -----------------------------------------------------------------------------------------

    /// Intercambia lo propio de la pantalla en uso con `p`.
    fn cambiar(&mut self, p: &mut Pantalla) {
        use std::mem::swap;
        swap(&mut self.hwnd, &mut p.hwnd);
        swap(&mut self.glass, &mut p.glass);
        swap(&mut self.island, &mut p.island);
        swap(&mut self.mon, &mut p.mon);
        swap(&mut self.con_dock, &mut p.con_dock);
        swap(&mut self.con_isla, &mut p.con_isla);
        swap(&mut self.cursor_x, &mut p.cursor_x);
        swap(&mut self.inside, &mut p.inside);
        swap(&mut self.mag, &mut p.mag);
        swap(&mut self.full_region, &mut p.full_region);
        swap(&mut self.hidden, &mut p.hidden);
        swap(&mut self.visible_frac, &mut p.visible_frac);
        swap(&mut self.last_tick, &mut p.last_tick);
        swap(&mut self.scale_dpi, &mut p.scale_dpi);
        swap(&mut self.win_size, &mut p.win_size);
        swap(&mut self.hover, &mut p.hover);
        swap(&mut self.pressed, &mut p.pressed);
        swap(&mut self.drag, &mut p.drag);
        swap(&mut self.slide, &mut p.slide);
        swap(&mut self.island_ctx, &mut p.island_ctx);
        swap(&mut self.gen_visto, &mut p.gen_visto);
        swap(&mut self.fs_visto, &mut p.fs_visto);
    }

    /// Pone en uso la pantalla `j`.
    pub fn usar(&mut self, j: usize) {
        if j == self.cur || j >= self.pantallas.len() {
            return;
        }
        let Some(mut p) = self.pantallas[j].take() else { return };
        self.cambiar(&mut p);
        self.pantallas[self.cur] = Some(p);
        self.cur = j;
    }

    /// Pone en uso la pantalla dueña de `hwnd` (su dock o su isla). `false` si no es nuestra.
    pub fn usar_ventana(&mut self, hwnd: HWND) -> bool {
        if hwnd == self.hwnd || hwnd == self.island.hwnd {
            return true;
        }
        let j = self.pantallas.iter().position(|p| p.as_ref().is_some_and(|p| p.hwnd == hwnd || p.island.hwnd == hwnd));
        match j {
            Some(j) => {
                self.usar(j);
                true
            }
            None => false,
        }
    }

    pub fn usar_panel(&mut self) {
        self.usar(self.panel_pant);
    }

    pub fn usar_menu(&mut self) {
        self.usar(self.menu_pant);
    }

    /// Ejecuta `f` en cada pantalla y deja en uso la que lo estaba.
    pub fn en_todas(&mut self, mut f: impl FnMut(&mut Self)) {
        let base = self.cur;
        for j in 0..self.pantallas.len() {
            self.usar(j);
            f(self);
        }
        self.usar(base);
    }

    /// Ejecuta `f` en las pantallas que no están en uso.
    fn en_otras(&mut self, mut f: impl FnMut(&mut Self)) {
        let base = self.cur;
        for j in (0..self.pantallas.len()).filter(|&j| j != base) {
            self.usar(j);
            f(self);
        }
        self.usar(base);
    }

    /// Tras cada mensaje: las demás pantallas recolocan su dock si cambiaron los elementos y se
    /// repintan si cambió algo común. Sin cambios no toca nada.
    pub fn sincronizar(&mut self) {
        let repintar = std::mem::take(&mut self.repintar);
        let base = self.cur;
        let generacion = self.items_gen;
        for j in 0..self.pantallas.len() {
            let visto = if j == self.cur { self.gen_visto } else { self.pantallas[j].as_ref().map_or(generacion, |p| p.gen_visto) };
            if visto != generacion {
                self.usar(j);
                self.layout();
            } else if repintar && j != base {
                self.usar(j);
                self.sync_region(); // un icono que rebota sobresale de la cápsula
                self.invalidate();
            }
        }
        self.usar(base);
    }

    /// Datos comunes que llegan de otros hilos: se procesan una vez (en la pantalla del panel,
    /// por si hay que redibujarlo) y las islas de las demás pantallas sacan sus avisos.
    pub fn claude_updated_todas(&mut self) {
        self.usar_panel();
        self.claude_updated();
        self.en_otras(|d| d.island_data_changed());
    }

    /// Cambió el escritorio virtual, o hay uno más o uno menos.
    pub fn escritorios_cambiaron(&mut self) {
        let antes = self.escritorios.nombres.len();
        self.escritorios = self.esc_shared.lock().map(|g| g.clone()).unwrap_or_default();
        if (antes > 1) != (self.escritorios.nombres.len() > 1) {
            self.rebuild_items();
        }
        self.invalidate_todas();
    }

    pub fn media_updated_todas(&mut self) {
        self.usar_panel();
        if self.media_updated() {
            self.en_otras(|d| d.island_data_changed());
        }
    }

    pub fn activity_changed_todas(&mut self) {
        self.usar_panel();
        let old = self.activity.clone();
        self.activity_changed();
        self.en_otras(|d| d.activity_updated(old.clone()));
    }

    pub fn update_overlap_todas(&mut self) {
        self.update_overlap();
    }

    /// Comprueba las ventanas dentro de `ms` (una sola vez aunque lleguen muchos eventos: los
    /// juegos mandan ráfagas de cambios de posición y no hay que recalcularlo todo cada vez).
    pub fn programar_overlap(&mut self, ms: u32) {
        if !self.overlap_pendiente {
            self.overlap_pendiente = true;
            unsafe {
                SetTimer(Some(self.main_hwnd), TIMER_OVERLAP, ms, None);
            }
        }
    }

    pub fn overlap_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.main_hwnd), TIMER_OVERLAP);
        }
        self.overlap_pendiente = false;
        self.update_overlap();
    }

    /// Copia nueva en el portapapeles (solo la escucha la isla principal): a todas las islas.
    pub fn portapapeles_todas(&mut self) {
        // Lo copiado desde la propia isla ya está en su sitio.
        let mut propia = false;
        self.en_todas(|d| propia |= d.island_ignora_copia());
        if propia {
            return;
        }
        // Se lee una sola vez y se reparte.
        let Some(t) = island::read_clipboard(self.main_hwnd) else { return };
        self.en_todas(|d| d.island_clipboard(&t));
    }

    pub fn en_juego(&self) -> bool {
        self.modo_juego
    }

    /// Mientras se arrastra un archivo: parado un momento sobre una app abierta, sale su ventana para
    /// soltarlo en ella, como en la barra de Windows. En el dock no se puede soltar: no recibe
    /// arrastres de programas con menos permisos, así que solo se mira dónde está el ratón.
    pub fn arrastre_encima(&mut self, sigue: bool) {
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        let mut sobre = None;
        if sigue {
            self.en_todas(|d| {
                let mut r = RECT::default();
                let dentro = d.con_dock
                    && !d.hidden
                    && unsafe { GetWindowRect(d.hwnd, &mut r) }.is_ok()
                    && p.x >= r.left && p.x < r.right
                    && p.y >= r.top + (HEAD * d.scale_dpi) as i32 && p.y < r.bottom;
                if dentro && sobre.is_none() {
                    sobre = d.hit_test(p.x - r.left).filter(|&i| !d.items[i].windows.is_empty()).map(|i| item_key(&d.items[i]));
                }
            });
        }
        let Some(clave) = sobre else {
            self.arrastre_app = None;
            return;
        };
        match &mut self.arrastre_app {
            Some((k, desde, hecho)) if *k == clave => {
                if !*hecho && desde.elapsed() >= std::time::Duration::from_millis(500) {
                    *hecho = true;
                    let v = self.items.iter().find(|it| item_key(it) == clave).map(|it| it.windows.clone()).unwrap_or_default();
                    if let Some(h) = apps::mas_reciente(&v) {
                        apps::focus(h);
                    }
                }
            }
            _ => self.arrastre_app = Some((clave, Instant::now(), false)),
        }
    }

    /// Carpetas en cascada al arrastrar: si están activadas y no hay un juego delante.
    pub fn cascada_activa(&self) -> bool {
        self.cfg.cascada && !self.modo_juego
    }

    /// ¿Se conectó, quitó o movió alguna pantalla, o cambió su tamaño, desde la última vez?
    pub fn pantallas_cambiaron(&mut self) -> bool {
        let mons = monitores();
        let mut iguales = mons.len() == self.n_monitores;
        self.en_todas(|d| {
            let escala = d.scale_dpi;
            iguales &= mons.contains(&d.mon) && d.dpi() == escala;
        });
        !iguales
    }

    /// Pide a Windows los atajos del menú de inicio, Alt+Espacio y la tecla Windows (o los suelta:
    /// apagados, o con un juego delante).
    pub fn registrar_atajo(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_NOREPEAT, MOD_WIN, RegisterHotKey, UnregisterHotKey, VK_SPACE};
        let h = Some(self.main_hwnd);
        unsafe {
            let _ = UnregisterHotKey(h, ATAJO_INICIO);
            let quiere = self.cfg.atajo && self.cfg.inicio_propio && !self.modo_juego;
            self.atajo_ocupado = quiere && RegisterHotKey(h, ATAJO_INICIO, MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32).is_err();
            let _ = UnregisterHotKey(h, ATAJO_WIN);
            let quiere = self.cfg.tecla_win && self.cfg.inicio && self.cfg.inicio_propio && !self.modo_juego;
            self.win_ocupada = quiere && RegisterHotKey(h, ATAJO_WIN, MOD_WIN | MOD_NOREPEAT, crate::tecla_win::TECLA.0 as u32).is_err();
            let mut numeros = quiere;
            for (id, vk) in (ATAJO_APP..).zip(crate::tecla_win::NUMEROS) {
                let _ = UnregisterHotKey(h, id);
                numeros = numeros && RegisterHotKey(h, id, MOD_WIN | MOD_NOREPEAT, vk as u32).is_ok();
            }
            crate::tecla_win::poner(quiere && !self.win_ocupada, numeros);
        }
    }

    /// Ha llegado uno de los atajos de `registrar_atajo`.
    pub fn atajo(&mut self, id: i32) {
        if id < ATAJO_APP {
            return self.atajo_inicio();
        }
        // Win + número: abre, trae o minimiza esa app, como en la barra de Windows.
        let n = (id - ATAJO_APP) as usize;
        if let Some(i) = self.items.iter().enumerate().filter(|(_, it)| it.kind == Kind::App).map(|(i, _)| i).nth(n) {
            self.usar(0);
            self.activate(i);
        }
    }

    /// Alt+Espacio o la tecla Windows: menú de inicio en la pantalla donde está el ratón (si tiene dock).
    fn atajo_inicio(&mut self) {
        if !self.panel.visible() {
            let mut p = POINT::default();
            let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) };
            self.usar(0);
            for j in 1..self.pantallas.len() {
                if self.pantallas[j].as_ref().is_some_and(|q| q.con_dock && p.x >= q.mon.left && p.x < q.mon.right && p.y >= q.mon.top && p.y < q.mon.bottom) {
                    self.usar(j);
                    break;
                }
            }
        } else {
            self.usar_panel();
        }
        self.abrir_inicio();
    }

    /// Crea o quita pantallas según las conectadas y la Configuración, y las recoloca.
    /// Una ventana del dock y una isla por pantalla; la principal es siempre la primera.
    pub fn rehacer_pantallas(&mut self) {
        let mons = monitores();
        self.n_monitores = mons.len();
        crate::linea::colocar(&mons, !self.modo_juego);
        // Pantalla elegida (0 = todas); si ya no está conectada, la principal.
        let elegida = |p: u8| if p as usize > mons.len() { 1 } else { p as usize };
        let (dp, ip) = (elegida(self.cfg.dock_pantalla), elegida(self.cfg.isla_pantalla));
        // La principal siempre tiene su pantalla (su ventana es la dueña de paneles y menús),
        // aunque su dock o su isla queden escondidos.
        let quiere: Vec<(RECT, bool, bool)> = mons
            .iter()
            .enumerate()
            .filter_map(|(i, m)| {
                let d = dp == 0 || dp == i + 1;
                let isl = ip == 0 || ip == i + 1;
                (i == 0 || d || isl).then_some((*m, d, isl))
            })
            .collect();
        self.usar(0);
        while self.pantallas.len() > quiere.len().max(1) {
            if let Some(Some(p)) = self.pantallas.pop() {
                let (h, ih) = (p.hwnd, p.island.hwnd);
                drop(p);
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(ih);
                    let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(h);
                }
            }
        }
        for &(m, _, _) in quiere.iter().skip(self.pantallas.len()) {
            let Some(hwnd) = crate::ventana_pantalla(m.left, m.top) else { break };
            let (Ok(glass), Ok(island)) = (
                GlassWindow::new(&self.comp, hwnd, Color { A: 150, R: 22, G: 22, B: 26 }),
                island::Island::new(&self.comp, hwnd, false),
            ) else {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
                }
                break;
            };
            self.pantallas.push(Some(Pantalla {
                hwnd,
                glass,
                island,
                mon: m,
                con_dock: true,
                con_isla: true,
                cursor_x: 0.0,
                inside: false,
                mag: 0.0,
                full_region: true,
                hidden: false,
                visible_frac: 1.0,
                last_tick: Instant::now(),
                scale_dpi: 1.0,
                win_size: (0, 0),
                hover: None,
                pressed: None,
                drag: None,
                slide: HashMap::new(),
                island_ctx: (false, false),
                gen_visto: u64::MAX,
                fs_visto: None,
            }));
        }
        let n = self.pantallas.len();
        if self.panel_pant >= n {
            self.panel.hide();
            self.panel_pant = 0;
        }
        if self.menu_pant >= n {
            self.menu_pant = 0;
        }
        for (j, &(m, d, isl)) in quiere.iter().enumerate().take(n) {
            self.usar(j);
            self.mon = m;
            self.con_dock = d;
            self.con_isla = isl;
            self.layout();
            self.island_layout();
            self.island_settings_changed();
        }
        self.usar(0);
        self.update_overlap();
    }

    // -----------------------------------------------------------------------------------------
    // Datos
    // -----------------------------------------------------------------------------------------

    pub fn refresh_windows(&mut self) {
        self.windows = apps::enum_app_windows(self.own_pid);
        self.foreground = unsafe { GetForegroundWindow() };
        self.rebuild_items();
    }

    pub fn window_changed(&mut self, hwnd: HWND, alive: bool) {
        let pos = self.windows.iter().position(|w| w.hwnd == hwnd);
        let valid = alive && apps::is_app_window(hwnd, self.own_pid);
        match (pos, valid) {
            (Some(i), false) => {
                self.windows.remove(i);
            }
            (None, true) => {
                if let Some(w) = apps::describe_window(hwnd) {
                    self.windows.push(w);
                }
            }
            (Some(i), true) => {
                // El AUMID puede llegar tarde (PWAs, Electron): re-describir.
                match apps::describe_window(hwnd) {
                    Some(w) if w.key != self.windows[i].key => self.windows[i] = w,
                    _ => return,
                }
            }
            (None, false) => return,
        }
        self.rebuild_items();
    }

    /// Una ventana cambió de título. Pasa muchas veces por segundo (pestañas, reproductores): solo se
    /// vuelve a mirar si aún puede cambiar de app, es decir, sin AUMID y recién abierta.
    pub fn titulo_cambiado(&mut self, hwnd: HWND) {
        let conocida = self.windows.iter().find(|w| w.hwnd == hwnd);
        if conocida.is_some_and(|w| matches!(w.key, AppKey::Aumid(_)) || w.vista.elapsed().as_secs() >= 10) {
            return;
        }
        self.window_changed(hwnd, true);
    }

    /// La tarjeta gráfica se reinició (controlador nuevo, cuelgue, cambio de GPU): se crea otra vez
    /// todo lo que vivía en ella. Antes el dock se quedaba congelado o en blanco hasta reiniciarlo.
    fn recuperar_gpu(&mut self) {
        if !self.comp.gpu_perdida() || self.comp.recuperar().is_err() {
            return; // si aún no hay GPU disponible, se reintenta en la próxima vuelta
        }
        self.bitmaps.clear();
        self.tray_bmps.clear();
        self.ini.soltar_iconos();
        self.media_bmp = None;
        self.en_todas(|d| {
            d.invalidate();
            d.island_draw();
        });
        self.widgets_repintar();
        if self.panel.visible() {
            self.draw_panel();
        }
    }

    /// Cada 2 s (o lo elegido en Configuración): CPU, RAM y reloj. Solo redibuja si algo
    /// visible cambia. Sin el elemento de CPU y RAM no se leen.
    pub fn sys_tick(&mut self) {
        let (cpu, ram) = if self.cfg.sistema || self.hay_widget(widgets::Tipo::Sistema) { (self.cpu.sample(), sysinfo::ram()) } else { (self.cpu_pct, sysinfo::Ram { pct: self.ram.pct, used_gb: 0.0, total_gb: 0.0 }) };
        let clock = sysinfo::clock();
        // En unos anillos de 32 px no se ve menos de 2 puntos: redibujar por cada uno era pintar el
        // dock entero casi cada 2 segundos.
        let changed = (cpu - self.anillos.0).abs() >= 2.0 || (ram.pct - self.anillos.1).abs() >= 1.0 || clock.minute_key != self.clock.minute_key;
        self.cpu_pct = cpu;
        self.ram = ram;
        self.clock = clock;
        self.recuperar_gpu();
        // Un panel cerrado no guarda su dibujo (varios MB): al abrirlo se pinta de nuevo entero.
        if !self.panel.visible() && self.panel.glass.soltar() {
            self.comp.soltar_memoria();
        }
        // Por si se perdió el aviso de cierre de alguna ventana: que no quede un icono fantasma.
        let antes = self.windows.len();
        self.windows.retain(|w| unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(w.hwnd)).as_bool() });
        if self.windows.len() != antes {
            self.rebuild_items();
        }
        tray::keep_on_top();
        if tray::prune() {
            self.tray_updated();
        }
        // Con todos los docks escondidos no hay nada que ver: al salir se pintan con lo último.
        let mut a_la_vista = false;
        self.en_todas(|d| a_la_vista |= d.con_dock && (!d.hidden || d.visible_frac > 0.0));
        if changed && a_la_vista && !self.modo_juego {
            self.anillos = (cpu, self.ram.pct);
            self.invalidate_todas();
        }
        self.widgets_debajo();
        self.widgets_al_dia(false);
    }

    pub fn claude_updated(&mut self) {
        if !self.cfg.claude {
            return;
        }
        // Cuentas: alguna nueva o quitada cambia los widgets del dock.
        let cuentas = crate::cuentas::conocidas();
        let ids = |v: &[crate::cuentas::Cuenta]| v.iter().filter(|c| c.visible).map(|c| c.id.clone()).collect::<Vec<_>>();
        let changed = ids(&cuentas) != ids(&self.cuentas);
        self.cuentas = cuentas;
        self.usos = crate::cuentas::USOS.lock().map(|g| g.clone()).unwrap_or_default();
        if changed {
            self.rebuild_items();
        }
        self.claude = self.claude_shared.lock().ok().and_then(|g| g.clone());
        self.widgets_al_dia(false);
        self.invalidate_todas();
        self.island_data_changed();
        if self.panel.visible() && matches!(self.panel_kind, Some(PanelKind::Claude | PanelKind::Prod)) {
            self.draw_panel();
        }
    }

    /// Devuelve `false` si solo ha cambiado por dónde va la canción: los navegadores lo avisan a
    /// cada momento y fuera del panel de música no se ve.
    fn media_updated(&mut self) -> bool {
        let m = self.media_shared.lock().ok().and_then(|g| g.clone());
        let changed_presence = m.is_some() != self.media.is_some();
        let que = |m: &Option<media::Media>| m.as_ref().map(|m| (m.title.clone(), m.artist.clone(), m.source.clone(), m.playing, m.thumb_id));
        let igual = que(&m) == que(&self.media);
        self.media = m;
        if igual {
            if self.panel.visible() && self.panel_kind == Some(PanelKind::Media) {
                self.draw_panel();
            }
            return false;
        }
        if changed_presence {
            self.rebuild_items();
        }
        self.invalidate_todas();
        self.island_data_changed();
        if self.panel.visible() && self.panel_kind == Some(PanelKind::Media) {
            self.draw_panel();
        }
        true
    }

    /// Cada segundo, con el panel de música abierto: avanza la barra de progreso.
    pub fn media_tick(&mut self) {
        if self.panel.visible() && self.panel_kind == Some(PanelKind::Media) {
            self.draw_panel();
        } else {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_MEDIA);
            }
        }
    }

    pub fn activity_changed(&mut self) {
        let mut new = self.activity_shared.lock().map(|g| g.clone()).unwrap_or_default();
        if !self.cfg.claude {
            new.sessions.clear(); // sin Claude: solo micrófono y cámara
        }
        let old = std::mem::replace(&mut self.activity, new);
        self.activity_updated(old);
        self.invalidate_todas(); // insignia del elemento de Claude
        if self.panel.visible() && self.panel_kind == Some(PanelKind::Prod) {
            self.resize_panel();
            self.draw_panel();
        }
    }

    pub fn tray_updated(&mut self) {
        let icons = tray::icons();
        // Con el panel de la bandeja a la vista, la app que se cierra no desaparece de golpe:
        // su icono se encoge y se desvanece (0,3 s) y luego se recoloca el resto.
        let anim = self.cfg.animaciones && self.panel.visible() && self.panel_kind == Some(PanelKind::Tray);
        if anim {
            let fuera: Vec<(isize, u32)> = self
                .tray
                .iter()
                .filter(|o| !icons.iter().any(|n| n.owner == o.owner && n.uid == o.uid))
                .map(|o| (o.owner.0 as isize, o.uid))
                .collect();
            for (o, u) in fuera {
                if !self.tray_saliendo.iter().any(|s| s.0 == o && s.1 == u) {
                    self.tray_saliendo.push((o, u, 0.0));
                }
            }
            if !self.tray_saliendo.is_empty() {
                self.tray_pendiente = Some(icons);
                self.anim_last = Instant::now();
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_PANEL_ANIM, 8, None);
                }
                return;
            }
        }
        self.aplicar_bandeja(icons);
    }

    fn aplicar_bandeja(&mut self, icons: Vec<TrayIcon>) {
        self.tray_saliendo.clear();
        let changed_presence = icons.is_empty() != self.tray.is_empty();
        let gens: Vec<u64> = icons.iter().map(|i| i.icon_gen).collect();
        self.tray_bmps.retain(|g, _| gens.contains(g));
        self.tray = icons;
        if changed_presence {
            self.rebuild_items();
        }
        self.invalidate_todas();
        if self.panel.visible() && self.panel_kind == Some(PanelKind::Tray) {
            self.resize_panel();
            self.draw_panel();
        }
    }

    fn rebuild_items(&mut self) {
        let mut items: Vec<Item> = self
            .pinned
            .iter()
            .map(|p| Item {
                kind: Kind::App,
                pinned: Some(p.clone()),
                key: None,
                windows: Vec::new(),
                icon_source: p.icon_source.clone(),
                name: p.name.clone(),
                acct: None,
            })
            .collect();
        for w in &self.windows {
            if let Some(item) = items.iter_mut().find(|i| {
                i.key.as_ref() == Some(&w.key) || i.pinned.as_ref().is_some_and(|p| p.matches(&w.key))
            }) {
                item.windows.push(w.hwnd);
                if item.key.is_none() {
                    item.key = Some(w.key.clone());
                }
                continue;
            }
            let icon_source = match &w.key {
                AppKey::Aumid(a) => format!("shell:AppsFolder\\{a}"),
                // Apps de la Store sin AUMID en la ventana (WhatsApp): su .exe está en una carpeta
                // protegida; el icono y el nombre buenos salen de su AUMID.
                AppKey::Exe(_) => {
                    let exe = w.exe.clone().unwrap_or_default();
                    match apps::store_aumid(&exe) {
                        Some(a) => format!("shell:AppsFolder\\{a}"),
                        None => exe,
                    }
                }
            };
            let fallback = w
                .exe
                .as_deref()
                .and_then(|e| std::path::Path::new(e).file_stem())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let name = self
                .names
                .entry(icon_source.clone())
                .or_insert_with(|| apps::display_name(&icon_source).unwrap_or(fallback))
                .clone();
            items.push(Item {
                kind: Kind::App,
                pinned: None,
                key: Some(w.key.clone()),
                windows: vec![w.hwnd],
                icon_source,
                name,
                acct: None,
            });
        }
        // Orden elegido arrastrando; lo que no tiene sitio guardado va al final.
        let order = &self.order;
        items.sort_by_key(|it| order.iter().position(|k| *k == item_key(it)).unwrap_or(usize::MAX));
        // Apartado de Productividad (Configuración): la app de Claude y su uso, juntos y separados
        // del resto por rayas.
        let prod = self.cfg.claude && self.cfg.productividad;
        let mut prod_start = None;
        if prod {
            let is_claude = |it: &Item| {
                let exe_claude = match &it.key {
                    Some(AppKey::Exe(e)) => std::path::Path::new(e).file_stem().is_some_and(|f| f.eq_ignore_ascii_case("claude")),
                    Some(AppKey::Aumid(a)) => a.to_lowercase().starts_with("claude"),
                    None => false,
                };
                exe_claude || it.name.eq_ignore_ascii_case("claude")
            };
            let (claude_apps, rest): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|it| is_claude(it));
            items = rest;
            prod_start = Some(items.len());
            items.extend(claude_apps);
        }
        // La música vive en la Dynamic Island.
        // Un widget de uso por cuenta visible (Configuración › Cuentas).
        if self.cfg.claude {
            for c in self.cuentas.iter().filter(|c| c.visible) {
                let mut w = Item::widget(Kind::Claude);
                if !c.principal {
                    w.acct = Some(c.id.clone());
                    w.icon_source = format!("widget:cuenta:{}", c.id);
                }
                items.push(w);
            }
        }
        if self.cfg.inicio {
            items.insert(0, Item::widget(Kind::Inicio));
            prod_start = prod_start.map(|s| s + 1);
        }
        self.prod = prod_start.map(|s| (s, items.len()));
        if self.cfg.escritorios && self.escritorios.nombres.len() > 1 {
            items.push(Item::widget(Kind::Escritorios));
        }
        if self.cfg.sistema {
            items.push(Item::widget(Kind::System));
        }
        if !self.tray.is_empty() {
            items.push(Item::widget(Kind::Tray));
        }
        items.push(Item::widget(Kind::Clock));
        if !matches!(self.act, crate::actualizar::Estado::AlDia) {
            items.push(Item::widget(Kind::Actualizar));
        }
        // Animaciones de Mac: los iconos que siguen se deslizan a su nuevo sitio y los nuevos crecen.
        let anim = self.cfg.animaciones && !self.items.is_empty();
        let s = self.scale_dpi.max(0.1);
        let old: Vec<(String, f32)> = if anim {
            let cap = self.capsule_rect().left as f32 / s;
            (0..self.items.len()).filter(|&i| self.items[i].kind == Kind::App).map(|i| (item_key(&self.items[i]), cap + self.base_center(i))).collect()
        } else {
            Vec::new()
        };
        // Deja de rebotar el icono cuya app ya tiene ventana.
        for it in items.iter().filter(|it| !it.windows.is_empty()) {
            self.bounce.remove(&item_key(it));
        }
        self.items = items;
        self.items_gen = self.items_gen.wrapping_add(1);
        self.layout();
        if anim {
            let cap = self.capsule_rect().left as f32 / s;
            let mut moved = false;
            for i in self.primera_app()..self.fin_apps() {
                let key = item_key(&self.items[i]);
                match old.iter().find(|(k, _)| *k == key) {
                    Some((_, x)) => {
                        let d = x - (cap + self.base_center(i));
                        if d.abs() > 0.5 {
                            *self.slide.entry(key).or_insert(0.0) += d;
                            moved = true;
                        }
                    }
                    None => {
                        self.appear.insert(key, 0.0);
                        moved = true;
                    }
                }
            }
            if moved {
                self.start_anim();
            }
        }
    }

    /// Cuánto sube ahora el icono que rebota al abrir su app (lógicos), como en macOS.
    fn bounce_offset(&self, key: &str) -> f32 {
        let Some(t0) = self.bounce.get(key) else { return 0.0 };
        let t = t0.elapsed().as_secs_f32();
        if t > BOUNCE_SECS {
            return 0.0;
        }
        // Saltos de 0,6 s: subida rápida y caída con gravedad; el último, algo más bajo.
        let phase = (t % 0.6) / 0.6;
        let h = 4.0 * phase * (1.0 - phase); // parábola 0 → 1 → 0
        let fade = if t > BOUNCE_SECS - 0.6 { 0.6 } else { 1.0 };
        BOUNCE_H * h * fade
    }

    /// Apps del grupo principal (las de Productividad van aparte).
    /// Primera app del dock: detrás del botón de inicio, si está.
    fn primera_app(&self) -> usize {
        usize::from(self.items.first().is_some_and(|i| i.kind == Kind::Inicio))
    }

    /// Uno más allá de la última app de la zona de apps (que empieza en `primera_app`).
    fn fin_apps(&self) -> usize {
        match self.prod {
            Some((s, _)) => s,
            None => self.primera_app() + self.items.iter().filter(|i| i.kind == Kind::App).count(),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Geometría (unidades lógicas salvo que se diga)
    // -----------------------------------------------------------------------------------------

    fn dpi(&mut self) -> f32 {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        self.scale_dpi = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        self.scale_dpi
    }

    /// Centro X del elemento `i` en reposo, relativo a la cápsula en reposo.
    fn base_center(&self, i: usize) -> f32 {
        let (ini, fin) = (self.primera_app(), self.fin_apps());
        let mut sep = if i >= fin && fin > ini { SEP } else { 0.0 };
        if ini > 0 && i >= ini {
            sep += SEP; // raya tras el botón de inicio
        }
        // Raya antes del botón de actualizar (siempre el último).
        if self.items.get(i).is_some_and(|it| it.kind == Kind::Actualizar) {
            sep += SEP;
        }
        if let Some((_, e)) = self.prod {
            if i >= e && e < self.items.len() {
                sep += SEP;
            }
        }
        PAD_X + ICON / 2.0 + i as f32 * (ICON + GAP) + sep
    }

    fn base_width(&self) -> f32 {
        let n = self.items.len().max(1);
        self.base_center(n - 1) + ICON / 2.0 + PAD_X
    }

    /// Disposición actual teniendo en cuenta la magnificación.
    fn frame(&self) -> Frame {
        let x0 = EXTRA_W / 2.0;
        let n = self.items.len();
        let mut scales = vec![1.0f32; n];
        if self.mag > 0.001 {
            for (i, sc) in scales.iter_mut().enumerate() {
                let d = (self.cursor_x - (x0 + self.base_center(i))).abs();
                let f = (1.0 - d / MAG_RANGE).max(0.0);
                // Caída suave tipo campana (seno al cuadrado).
                let bell = (f * std::f32::consts::FRAC_PI_2).sin().powi(2);
                *sc = 1.0 + (MAG_MAX - 1.0) * self.mag * bell;
            }
        }
        let extras: Vec<f32> = scales.iter().map(|s| ICON * (s - 1.0)).collect();
        let total: f32 = extras.iter().sum::<f32>().min(EXTRA_W);
        let mut acc = 0.0;
        let mut centers: Vec<f32> = (0..n)
            .map(|i| {
                let c = x0 + self.base_center(i) - total / 2.0 + acc + extras[i] / 2.0;
                acc += extras[i];
                c
            })
            .collect();
        // Reordenar: el icono arrastrado sigue al ratón y los demás se deslizan a su hueco.
        if !self.slide.is_empty() || self.drag.as_ref().is_some_and(|d| d.active) {
            let (ini, apps) = (self.primera_app(), self.fin_apps());
            for (i, c) in centers.iter_mut().enumerate().take(apps).skip(ini) {
                let key = item_key(&self.items[i]);
                match &self.drag {
                    Some(d) if d.active && d.key == key => {
                        let lo = x0 + self.base_center(ini);
                        let hi = x0 + self.base_center(apps.saturating_sub(1));
                        *c = (d.x - d.grab).clamp(lo - 8.0, hi + 8.0);
                    }
                    _ => *c += self.slide.get(&key).copied().unwrap_or(0.0),
                }
            }
        }
        Frame { centers, scales, cap_left: x0 - total / 2.0, cap_w: self.base_width() + total }
    }

    /// Pantalla de este dock (cada pantalla tiene el suyo).
    fn monitor_rect(&self) -> RECT {
        self.mon
    }

    /// Cápsula en reposo y totalmente visible, en coordenadas de pantalla.
    pub fn capsule_rect(&mut self) -> RECT {
        let s = self.dpi();
        let w = (self.base_width() * s).round() as i32;
        let h = (CAP_H * s).round() as i32;
        let m = self.monitor_rect();
        let x = m.left + ((m.right - m.left) - w) / 2;
        let y = m.bottom - h - (MARGIN_BOTTOM * s).round() as i32;
        RECT { left: x, top: y, right: x + w, bottom: y + h }
    }

    pub fn layout(&mut self) {
        self.gen_visto = self.items_gen;
        if self.hover.is_some_and(|h| h >= self.items.len()) {
            self.hover = None;
        }
        if self.pressed.is_some_and(|h| h >= self.items.len()) {
            self.pressed = None;
        }
        if !self.con_dock || self.modo_juego {
            // Pantalla solo con isla, o un juego delante: su ventana del dock queda escondida.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(self.hwnd, windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
            }
            let _ = self.dpi();
            if self.island.win_size_dirty(self.scale_dpi) {
                self.island_layout();
            }
            return;
        }
        let cap = self.capsule_rect();
        let s = self.scale_dpi;
        let side = (EXTRA_W / 2.0 * s).round() as i32;
        let head = (HEAD * s).round() as i32;
        let w = cap.right - cap.left + side * 2;
        let h = cap.bottom - cap.top + head;
        let hidden_offset = h + (MARGIN_BOTTOM * s).round() as i32 + 2;
        let y = cap.top - head + ((1.0 - self.visible_frac) * hidden_offset as f32).round() as i32;
        // Escondido del todo, la ventana se oculta: con otro monitor debajo, el dock "bajo el borde"
        // aparecía en lo alto de esa pantalla.
        let fuera = self.hidden && self.visible_frac <= 0.0;
        if fuera && (self.inside || self.hover.is_some()) {
            self.inside = false;
            self.hover = None;
            crate::olvidar_raton(self.hwnd);
        }
        let ver = if fuera { SWP_HIDEWINDOW } else { SWP_SHOWWINDOW };
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), cap.left - side, y, w, h, SWP_NOACTIVATE | ver);
        }
        if (w, h) != self.win_size {
            self.win_size = (w, h);
            let _ = self.glass.resize(w, h, RADIUS * s);
            self.full_region = true; // fuerza a recalcular la región
        }
        self.sync_region();
        self.invalidate();
        if self.island.win_size_dirty(self.scale_dpi) {
            self.island_layout();
        }
    }

    /// En reposo la ventana se recorta a la cápsula; con el ratón encima ocupa todo su hueco.
    fn sync_region(&mut self) {
        let want_full = self.mag > 0.001 || self.inside || !self.bounce.is_empty();
        if want_full == self.full_region && want_full {
            return;
        }
        if !want_full && !self.full_region {
            return;
        }
        self.full_region = want_full;
        unsafe {
            if want_full {
                SetWindowRgn(self.hwnd, None, false);
            } else {
                let s = self.scale_dpi;
                let l = (EXTRA_W / 2.0 * s).round() as i32;
                let t = (HEAD * s).round() as i32;
                let rgn = CreateRectRgn(l, t, self.win_size.0 - l, self.win_size.1);
                SetWindowRgn(self.hwnd, Some(rgn), false);
            }
        }
    }

    /// Elemento bajo una X de ventana (píxeles), según las posiciones en reposo.
    pub fn hit_test(&self, x: i32) -> Option<usize> {
        let fx = x as f32 / self.scale_dpi - EXTRA_W / 2.0;
        (0..self.items.len()).find(|&i| (fx - self.base_center(i)).abs() <= (ICON + GAP) / 2.0)
    }

    // -----------------------------------------------------------------------------------------
    // Ratón y textos emergentes
    // -----------------------------------------------------------------------------------------

    pub fn mouse_move(&mut self, x: i32, y: i32, lbutton: bool) {
        let s = self.scale_dpi;
        let (lx, ly) = (x as f32 / s, y as f32 / s);
        if self.drag_move(x, lx, lbutton) {
            return;
        }
        let fr = self.frame();
        // Dentro si está sobre la cápsula o sobre la parte de los iconos que sobresale.
        let inside = lx >= fr.cap_left && lx <= fr.cap_left + fr.cap_w && ly >= HEAD * (1.0 - self.mag);
        if inside {
            self.cursor_x = lx;
        }
        if inside != self.inside {
            self.inside = inside;
            self.sync_region();
            self.start_anim();
        }
        let h = if inside { self.hit_test(x) } else { None };
        if h != self.hover {
            self.hover = h;
            self.tip.hide();
            // Al pasar a otro icono se cierra la vista previa; al salir hacia ella, no (se vigila sola).
            if h.is_some() {
                crate::preview::hide();
            }
            unsafe {
                if h.is_some() {
                    SetTimer(Some(self.hwnd), TIMER_TIP, 350, None);
                } else {
                    let _ = KillTimer(Some(self.hwnd), TIMER_TIP);
                }
            }
        }
        self.invalidate();
    }

    pub fn mouse_leave(&mut self) {
        self.tip.hide();
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_TIP);
        }
        if self.drag.as_ref().is_some_and(|d| d.active) {
            return;
        }
        self.hover = None;
        self.pressed = None;
        self.drag = None;
        if self.inside {
            self.inside = false;
            self.start_anim();
        }
    }

    pub fn mouse_down(&mut self, x: i32) {
        self.tip.hide();
        crate::preview::hide();
        self.pressed = if self.inside { self.hit_test(x) } else { None };
        if let Some(i) = self.pressed.filter(|&i| self.items[i].kind == Kind::App) {
            let lx = x as f32 / self.scale_dpi;
            let center = self.frame().centers[i];
            self.drag = Some(Drag { key: item_key(&self.items[i]), start_x: x, active: false, x: lx, grab: lx - center });
        }
        self.invalidate();
    }

    /// Arrastre para reordenar. Devuelve `true` si el movimiento era parte de un arrastre.
    fn drag_move(&mut self, x: i32, lx: f32, lbutton: bool) -> bool {
        let Some(d) = self.drag.as_mut() else { return false };
        if !lbutton {
            if d.active {
                self.drag_end();
            } else {
                self.drag = None;
            }
            return false;
        }
        if !d.active {
            if (x - d.start_x).abs() < (6.0 * self.scale_dpi) as i32 {
                return false;
            }
            d.active = true;
            self.pressed = None;
            self.tip.hide();
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_TIP);
                SetCapture(self.hwnd);
            }
        }
        d.x = lx;
        let (key, grab) = (d.key.clone(), d.grab);
        self.cursor_x = lx;
        self.inside = true;
        let (ini, apps) = (self.primera_app(), self.fin_apps());
        let Some(from) = self.items.iter().take(apps).position(|it| item_key(it) == key) else {
            self.drag = None;
            return true;
        };
        // Hueco más cercano al centro del icono arrastrado.
        let x0 = EXTRA_W / 2.0;
        let want = lx - grab;
        let to = (ini..apps)
            .min_by(|&a, &b| {
                let da = (x0 + self.base_center(a) - want).abs();
                let db = (x0 + self.base_center(b) - want).abs();
                da.total_cmp(&db)
            })
            .unwrap_or(from);
        if to != from {
            let step = ICON + GAP;
            let it = self.items.remove(from);
            self.items.insert(to, it);
            // Los que se apartan arrancan desde donde estaban y se deslizan a su sitio nuevo.
            let (a, b, dir) = if to > from { (from, to, step) } else { (to + 1, from + 1, -step) };
            for i in a..b {
                let k = item_key(&self.items[i]);
                *self.slide.entry(k).or_insert(0.0) += dir;
            }
            self.order = self.items[ini..apps].iter().map(item_key).collect();
            self.hover = Some(to);
        }
        self.start_anim();
        self.invalidate_todas();
        true
    }

    fn drag_end(&mut self) {
        if let Some(d) = self.drag.take() {
            if d.active {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let (ini, apps) = (self.primera_app(), self.fin_apps());
                self.order = self.items[ini..apps].iter().map(item_key).collect();
                crate::config::save_order(&self.order);
                // El icono soltado vuelve suavemente a su hueco.
                if let Some(i) = self.items.iter().position(|it| item_key(it) == d.key) {
                    let x0 = EXTRA_W / 2.0;
                    let off = (d.x - d.grab) - (x0 + self.base_center(i));
                    self.slide.insert(d.key, off);
                }
                self.start_anim();
            }
        }
        self.invalidate_todas();
    }

    /// Windows quitó la captura del ratón (Esc, cambio de ventana...): soltar donde esté.
    pub fn capture_lost(&mut self) {
        if self.drag.as_ref().is_some_and(|d| d.active) {
            self.drag_end();
        }
    }

    pub fn mouse_up(&mut self, x: i32) {
        if self.drag.as_ref().is_some_and(|d| d.active) {
            self.pressed = None;
            self.drag_end();
            return;
        }
        self.drag = None;
        let was = self.pressed.take();
        self.invalidate();
        let Some(i) = self.hit_test(x).filter(|i| Some(*i) == was) else { return };
        self.activate(i);
    }

    /// Botón central sobre una app: otra ventana, como en la barra de Windows.
    pub fn mouse_medio(&mut self, x: i32) {
        let Some(i) = self.hit_test(x).filter(|i| self.items[*i].kind == Kind::App) else { return };
        self.otra_ventana(i);
        self.bounce.insert(item_key(&self.items[i]), Instant::now());
        if self.cfg.animaciones {
            self.start_anim();
        }
    }

    fn otra_ventana(&self, i: usize) {
        let it = &self.items[i];
        apps::launch(&it.pinned.as_ref().map(|p| p.launch.clone()).unwrap_or(it.icon_source.clone()));
    }

    /// Rueda sobre el dock o la isla: volumen, de 2 en 2 como las teclas del teclado.
    pub fn rueda(&mut self, delta: i32) {
        if !self.cfg.rueda {
            return;
        }
        self.giro += delta;
        let pasos = self.giro / 120;
        if pasos == 0 {
            return;
        }
        self.giro -= pasos * 120;
        let Some((v, _)) = crate::audio::get() else { return };
        let v = (v * 100.0).round() as i32 + pasos * 2;
        let v = v.clamp(0, 100);
        crate::audio::set(v as f32 / 100.0);
        self.tip.hide();
        self.island_volumen(v as u32);
    }

    fn tooltip_text(&self, i: usize) -> String {
        let it = &self.items[i];
        match it.kind {
            Kind::Inicio => "Inicio".into(),
            Kind::App => {
                let n = it.windows.len();
                if n > 1 { format!("{} · {n} ventanas", it.name) } else { it.name.clone() }
            }
            Kind::Actualizar => {
                use crate::actualizar::Estado;
                match &self.act {
                    Estado::Disponible(n) => {
                        let notas: Vec<&str> = n.notas.lines().take(4).collect();
                        format!("Actualizar a liquid-shell {}\n{}", n.version, notas.join("\n"))
                    }
                    Estado::Descargando(_) => "Descargando la versión nueva…".into(),
                    Estado::Error(e) => format!("No se pudo actualizar\n{e}\nPulsa para reintentar"),
                    Estado::AlDia => String::new(),
                }
            }
            Kind::Clock => {
                let mut d = self.clock.long_date.clone();
                if let Some(c) = d.get_mut(0..1) {
                    c.make_ascii_uppercase();
                }
                format!("{d}\n{}", self.clock.hm)
            }
            Kind::Media => match &self.media {
                Some(m) => {
                    let state = if m.playing { "Sonando" } else { "En pausa" };
                    let who = if m.artist.is_empty() { m.source_name() } else { m.artist.clone() };
                    format!("{}\n{who}  ·  {state}", m.title)
                }
                None => String::new(),
            },
            Kind::Escritorios => {
                let e = &self.escritorios;
                format!("{} · {} de {}\nPulsa para ir a {}", e.nombre(e.actual), e.actual + 1, e.nombres.len(), e.nombre(e.siguiente()))
            }
            Kind::Tray => {
                let n = self.tray.len();
                format!("Centro de control · {n} {} en segundo plano", if n == 1 { "app" } else { "apps" })
            }
            Kind::System => format!(
                "CPU: {:.0} %\nRAM: {:.1} GB de {:.0} GB ({:.0} %)",
                self.cpu_pct, self.ram.used_gb, self.ram.total_gb, self.ram.pct
            ),
            Kind::Claude => match &self.claude {
                None => "Claude: cargando…".into(),
                Some(u) => {
                    let mut l = Vec::new();
                    if let Some(s) = &u.session {
                        l.push(format!("Sesión  {} %  ·  reinicia {}", s.pct, s.resets));
                        if let Some(t) = &s.eta {
                            l.push(format!("   llegas al 100 % a las {t}"));
                        }
                    }
                    if let Some(w) = &u.week {
                        l.push(format!("Semana  {} %  ·  reinicia {}", w.pct, w.resets));
                        if let Some(t) = &w.eta {
                            l.push(format!("   llegas al 100 % el {t}"));
                        }
                    }
                    if l.is_empty() {
                        l.push(format!("Límites no disponibles: {}", u.error.clone().unwrap_or_default()));
                    }
                    l.join("\n")
                }
            },
        }
    }

    pub fn show_tip(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_TIP);
        }
        let Some(i) = self.hover else { return };
        if self.panel.visible() || menu::visible() {
            return; // con el panel o el menú abiertos el texto emergente estorba
        }
        let text = self.tooltip_text(i);
        if text.is_empty() {
            return;
        }
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        let s = self.scale_dpi;
        let fr = self.frame();
        let cx = wr.left + (fr.centers[i] * s).round() as i32;
        let icon_top = HEAD + PAD_Y - (fr.scales[i] - 1.0) * ICON;
        let bottom = wr.top + ((icon_top - 8.0) * s).round() as i32;
        // Varias ventanas: vista previa de cada una en vez del nombre.
        // (o una sola, si está en un grupo de ajuste de Windows: se enseña el grupo).
        if self.items[i].kind == Kind::App
            && (self.items[i].windows.len() >= 2 || (self.items[i].windows.len() == 1 && crate::preview::any_grouped(&self.items[i].windows)))
        {
            let half = (ICON * fr.scales[i] * s / 2.0).round() as i32;
            let anchor = RECT { left: cx - half, top: wr.top + (icon_top * s).round() as i32, right: cx + half, bottom: wr.bottom };
            let mon = self.monitor_rect();
            let wins = self.items[i].windows.clone();
            crate::preview::show(&wins, cx, bottom, anchor, s, mon.left, mon.right);
            return;
        }
        if let Some(id) = self.items[i].acct.clone() {
            // Otra cuenta: su nombre y sus barras (o el aviso con la solución).
            let name = self.cuentas.iter().find(|c| c.id == id).map(|c| c.nombre.clone()).unwrap_or_default();
            let uso = self.usos.iter().find(|(i, _)| *i == id).map(|(_, u)| u.clone());
            let mut rows = Vec::new();
            if let Some(u) = &uso {
                if let Some(l) = &u.session {
                    rows.push((format!("{name} · sesión"), l.pct, format!("reinicia {}", l.resets)));
                }
                if let Some(l) = &u.week {
                    rows.push((format!("{name} · semana"), l.pct, format!("reinicia {}", l.resets)));
                }
            }
            if !rows.is_empty() {
                self.tip.show_bars(&mut self.text, &rows, cx, bottom, s);
            } else {
                let aviso = uso.and_then(|u| u.aviso).unwrap_or_else(|| "cargando…".into());
                self.tip.show(&self.comp, &mut self.text, &format!("{name}\n{aviso}"), cx, bottom, s);
            }
            return;
        }
        if self.items[i].kind == Kind::Claude {
            // Barras de color en vez de texto: más visual.
            if let Some(u) = &self.claude {
                let mut rows = Vec::new();
                if let Some(l) = &u.session {
                    rows.push(("Sesión 5 h".to_string(), l.pct, format!("reinicia {}", l.resets)));
                }
                if let Some(l) = &u.week {
                    rows.push(("Semana".to_string(), l.pct, format!("reinicia {}", l.resets)));
                }
                if !rows.is_empty() {
                    self.tip.show_bars(&mut self.text, &rows, cx, bottom, s);
                    return;
                }
            }
        }
        self.tip.show(&self.comp, &mut self.text, &text, cx, bottom, s);
    }

    fn activate(&mut self, i: usize) {
        match self.items[i].kind {
            Kind::Claude if self.items[i].acct.is_some() => {
                // Otra cuenta: su página de uso.
                return apps::launch(url_uso(self.items[i].acct.as_deref()));
            }
            Kind::Claude => return self.open_panel(PanelKind::Prod, i),
            Kind::Media => return self.open_panel(PanelKind::Media, i),
            Kind::Tray => return self.open_panel(PanelKind::Tray, i),
            Kind::Inicio if self.cfg.inicio_propio => return self.abrir_inicio(),
            // La tecla Windows abre y cierra el menú Inicio.
            Kind::Inicio => return apps::hotkey(&[VK_LWIN]),
            Kind::System => return apps::launch("taskmgr.exe"),
            Kind::Escritorios => return crate::escritorios::ir(self.escritorios.actual, self.escritorios.siguiente()),
            Kind::Clock if self.cfg.calendario => return self.abrir_calendario(i),
            // Win+N abre y cierra el calendario y las notificaciones: pulsar otra vez el reloj lo cierra.
            Kind::Clock => return apps::hotkey(&[VK_LWIN, VK_N]),
            Kind::Actualizar => return self.settings_action(Hit::Actualizar),
            Kind::App => {}
        }
        let item = &self.items[i];
        let live: Vec<HWND> = item.windows.clone();
        if live.is_empty() {
            let target = match &item.pinned {
                Some(p) => p.launch.clone(),
                None => item.icon_source.clone(),
            };
            apps::launch(&target);
            if self.cfg.animaciones {
                let key = item_key(&self.items[i]);
                self.bounce.insert(key, Instant::now());
                self.start_anim();
            }
            return;
        }
        let fg = self.foreground;
        if live.contains(&fg) && !unsafe { IsIconic(fg).as_bool() } {
            if live.len() == 1 {
                apps::minimize(fg);
            } else {
                // Varias ventanas: pasar a la siguiente.
                let idx = live.iter().position(|h| *h == fg).unwrap_or(0);
                apps::focus(live[(idx + 1) % live.len()]);
            }
        } else {
            // La que usaste la última vez, como la barra de Windows.
            if let Some(h) = apps::mas_reciente(&live) {
                apps::focus(h);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Mostrar / ocultar (cuando una ventana tapa el dock)
    // -----------------------------------------------------------------------------------------

    /// ¿La ventana `h` está en la pantalla de este dock? (por su centro)
    fn en_mi_pantalla(&self, h: HWND) -> bool {
        let mut r = RECT::default();
        if unsafe { GetWindowRect(h, &mut r).is_err() } {
            return false;
        }
        let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        cx >= self.mon.left && cx < self.mon.right && cy >= self.mon.top && cy < self.mon.bottom
    }

    /// ¿`h` ocupa esta pantalla a pantalla completa? Vale para juegos en pantalla completa de
    /// verdad (Direct3D, lo dice Windows) y en "ventana sin bordes" (Fortnite y casi todos los
    /// juegos de ahora): una ventana que cubre el monitor entero sin ser una ventana maximizada
    /// normal. No hace falta que sea una de las apps del dock: muchos juegos no lo son.
    fn pantalla_completa(&mut self, h: HWND) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsZoomed};
        if h.is_invalid() {
            return false;
        }
        let cls = apps::class_name(h);
        if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return false; // el escritorio también "cubre" la pantalla
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid == self.own_pid {
            return false;
        }
        // QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE
        // Preguntar a Windows cuesta algo: como mucho una vez por segundo.
        if self.fs_cache.0.elapsed() > std::time::Duration::from_secs(1) {
            let dice = unsafe { windows::Win32::UI::Shell::SHQueryUserNotificationState().map(|q| matches!(q.0, 2..=4)).unwrap_or(false) };
            self.fs_cache = (Instant::now(), dice);
        }
        let windows_dice = self.fs_cache.1;
        let mon = self.mon;
        let mut r = RECT::default();
        let cubre = unsafe { GetWindowRect(h, &mut r).is_ok() } && r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom;
        let resizable = unsafe { GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 };
        let zoomed = unsafe { IsZoomed(h).as_bool() };
        (windows_dice && cubre) || (cubre && (!resizable || !zoomed))
    }

    /// ¿Hay un juego (o vídeo) a pantalla completa abierto y sin minimizar en alguna pantalla,
    /// aunque no sea la ventana activa? Una app que cubre una pantalla entera sin ser una
    /// ventana maximizada normal.
    fn juego_abierto(&self) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::IsZoomed;
        let mut mons = vec![self.mon];
        mons.extend(self.pantallas.iter().flatten().map(|p| p.mon));
        self.windows.iter().any(|w| unsafe {
            let h = w.hwnd;
            let mut r = RECT::default();
            if IsIconic(h).as_bool() || GetWindowRect(h, &mut r).is_err() {
                return false;
            }
            let resizable = GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0;
            let completa = !resizable || !IsZoomed(h).as_bool();
            completa && mons.iter().any(|m| r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom)
        })
    }

    /// La app que está más arriba en esta pantalla (sin minimizar), recorriendo el orden Z.
    fn ventana_arriba(&self) -> HWND {
        use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDNEXT, GetTopWindow, GetWindow};
        unsafe {
            let mut h = GetTopWindow(None).unwrap_or_default();
            for _ in 0..4000 {
                if h.is_invalid() {
                    break;
                }
                if self.windows.iter().any(|w| w.hwnd == h) && !IsIconic(h).as_bool() && self.en_mi_pantalla(h) {
                    return h;
                }
                h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
            }
        }
        HWND::default()
    }

    /// Cada cuánto se mira el borde: `ms`, o más despacio si el ratón lleva un rato quieto (viendo
    /// un vídeo, escribiendo): nadie va a sacar el dock y son menos veces despertando al procesador.
    fn cada_borde(&self, ms: u32) -> u32 {
        if self.raton_en.1.elapsed() < RATON_QUIETO { ms } else { 300 }
    }

    /// Temporizador del borde (cada 100-150 ms con una ventana encima). Recorrer todas las ventanas
    /// cada vez costaba CPU sin necesidad: se hace si el ratón anda junto a un borde, si cambió la
    /// ventana activa y, por si acaso, una vez por segundo.
    pub fn vigilar_borde(&mut self) {
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let mut movido = false;
        if p != self.raton_en.0 {
            // Al volver a moverse, el temporizador recupera su ritmo (lo pone `update_overlap`).
            movido = self.raton_en.1.elapsed() >= RATON_QUIETO;
            self.raton_en = (p, Instant::now());
        }
        let mut cerca = false;
        self.en_todas(|d| {
            let m = d.mon;
            let zona = ((CAP_H + MARGIN_BOTTOM + HEAD + 20.0) * d.scale_dpi) as i32;
            cerca |= p.x >= m.left && p.x < m.right && ((p.y >= m.top && p.y <= m.top + 4) || (p.y >= m.bottom - zona && p.y < m.bottom));
        });
        let antes = std::mem::replace(&mut self.borde_cerca, cerca);
        let otra = unsafe { GetForegroundWindow() } != self.foreground;
        if cerca || antes || otra || movido || self.overlap_at.elapsed().as_millis() >= 1000 {
            self.update_overlap();
        }
    }

    /// Mostrar o esconder el dock. Si se esconde en una pantalla, se esconde en todas; acercar
    /// el ratón al borde de abajo de cualquiera lo saca en todas.
    pub fn update_overlap(&mut self) {
        self.overlap_at = Instant::now();
        let mut estados = Vec::with_capacity(self.pantallas.len());
        let mut vigia = None;
        let mut isla_escondida = false;
        self.en_todas(|d| {
            if d.con_dock && vigia.is_none() {
                vigia = Some(d.cur);
            }
            estados.push(d.overlap_calc());
            // Isla escondida arriba (ventana maximizada): solo sale vigilando el borde de arriba.
            isla_escondida |= d.isla_espera_borde();
        });
        let vigia = vigia.or(Some(0));
        let fullscreen = estados.iter().any(|e| e.3);
        let quiere = estados.iter().any(|e| e.0);
        let cerca = estados.iter().any(|e| e.1) || !fullscreen && crate::preview::visible();
        if cerca {
            self.raton_visto = Some(Instant::now());
        }
        // Recién salido de él, el dock espera un momento: el ratón suele ir de camino a un icono.
        let espera = quiere && !cerca && !fullscreen && !self.hidden && self.raton_visto.is_some_and(|t| t.elapsed() < GRACIA);
        if espera {
            self.programar_overlap(200);
        }
        let ocultar = quiere && !cerca && !espera;
        let tapado = estados.iter().any(|e| e.2) || isla_escondida;
        // Un juego abierto detrás de otra ventana sigue usando la GPU a tope: con las ventanas de
        // cristal encima, el ratón va a tirones en las otras pantallas. Mientras esté abierto (sin
        // minimizar), liquid-shell se aparta del todo.
        let juego = fullscreen || self.juego_abierto();
        if juego != self.modo_juego {
            self.modo_juego = juego;
            self.registrar_atajo();
            crate::linea::mostrar(!juego);
            self.widgets_mostrar(!juego);
            if !juego {
                // Al salir del juego: el aviso de versión nueva que se guardó.
                self.repetir_aviso = true;
            }
            self.tip.hide();
            crate::preview::hide();
            // Al ocultar o volver, cada pantalla recoloca (o esconde) su dock y su isla.
            self.en_todas(|d| {
                d.layout();
                d.island_layout();
            });
        }
        if std::mem::take(&mut self.repetir_aviso) {
            self.actualizacion();
        }
        // Un solo temporizador vigila el borde: el del primer dock visible.
        self.en_todas(|d| {
            let vigila = vigia == Some(d.cur);
            d.overlap_apply(ocultar, fullscreen, tapado, vigila)
        });
    }

    /// Lo que ve esta pantalla: (quiere esconder el dock, ratón cerca, ventana encima, pantalla
    /// completa). De paso, la isla de esta pantalla se adapta a lo que tiene delante.
    fn overlap_calc(&mut self) -> (bool, bool, bool, bool) {
        let active = unsafe { GetForegroundWindow() };
        if active != self.foreground {
            self.foreground = active;
            self.invalidate_todas();
        }
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        let mon = self.monitor_rect();
        let tracked = |h: HWND| self.windows.iter().any(|w| w.hwnd == h) && unsafe { !IsIconic(h).as_bool() };
        // (pantalla completa, maximizada) de una ventana respecto a esta pantalla.
        let forma = |h: HWND| -> (bool, bool, RECT) {
            let mut r = RECT::default();
            if !tracked(h) || unsafe { GetWindowRect(h, &mut r).is_err() } {
                return (false, false, r);
            }
            // Una ventana maximizada normal tiene borde redimensionable; un juego o vídeo a
            // pantalla completa no, y además cubre el monitor entero.
            let resizable = unsafe { GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 };
            let full = !resizable && r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom;
            let max = !full && r.top <= mon.top && r.left <= mon.left && r.right >= mon.right;
            (full, max, r)
        };
        // La isla mira la ventana que tiene delante en su pantalla: la activa si está en ella o,
        // si no, la app de más arriba allí (un Chrome maximizado en la otra, por ejemplo).
        let isla_fg = if self.pantallas.len() == 1 || self.en_mi_pantalla(active) { active } else { self.ventana_arriba() };
        let (f_isla, m_isla, _) = forma(isla_fg);
        let (_, _, r) = forma(active);
        let activa_app = tracked(active);
        // Juegos y vídeos a pantalla completa: la activa, si está en esta pantalla.
        let mut fullscreen = self.en_mi_pantalla(active) && self.pantalla_completa(active);
        // Al salir de un juego (Alt+Tab, una app que se abre encima) el foco salta varias veces
        // entre el juego y la app: se espera un momento antes de volver a enseñar nada.
        if fullscreen {
            self.fs_visto = Some(Instant::now());
        } else if self.fs_visto.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(1200)) {
            fullscreen = true;
            self.programar_overlap(400);
        } else {
            self.fs_visto = None;
        }
        let f_isla = if isla_fg == active { fullscreen } else { f_isla };
        self.island_context(f_isla, m_isla);
        self.island_poll(cursor);
        if !self.con_dock {
            return (false, false, false, false);
        }
        // El dock solo se esconde por la ventana activa (como con una sola pantalla).
        let dock = self.capsule_rect();
        let cursor_near = raton_en_dock(cursor, dock, mon, self.hidden, self.scale_dpi);
        let overlapped = activa_app && r.left < dock.right && r.right > dock.left && r.top < dock.bottom && r.bottom > dock.top;
        (fullscreen || overlapped, cursor_near && !fullscreen, overlapped && !fullscreen, fullscreen)
    }

    fn overlap_apply(&mut self, ocultar: bool, fullscreen: bool, tapado: bool, vigila: bool) {
        if !self.con_dock {
            // Sin dock aquí: el temporizador del borde puede hacer falta igual (isla escondida).
            unsafe {
                if vigila && tapado {
                    SetTimer(Some(self.hwnd), TIMER_EDGE, self.cada_borde(120), None);
                } else {
                    let _ = KillTimer(Some(self.hwnd), TIMER_EDGE);
                }
            }
            return;
        }
        if ocultar != self.hidden {
            self.hidden = ocultar;
            if ocultar {
                self.tip.hide();
            }
            self.start_anim();
        }
        // Mientras está escondido vigilamos el borde inferior con un temporizador barato (10 Hz).
        // Un solo temporizador basta: mira todas las pantallas.
        unsafe {
            if vigila && self.hidden && !fullscreen {
                SetTimer(Some(self.hwnd), TIMER_EDGE, self.cada_borde(100), None);
            } else if vigila && tapado && !fullscreen {
                SetTimer(Some(self.hwnd), TIMER_EDGE, self.cada_borde(150), None);
            } else {
                let _ = KillTimer(Some(self.hwnd), TIMER_EDGE);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Animación (aproximación exponencial, solo mientras hace falta)
    // -----------------------------------------------------------------------------------------

    pub fn start_anim(&mut self) {
        self.last_tick = Instant::now();
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_ANIM, 8, None);
        }
    }

    /// Avanza un paso. Devuelve `true` si sigue animando.
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        // Sin animaciones, un paso largo lleva cada valor a su destino de golpe.
        let dt = if self.cfg.animaciones { (now - self.last_tick).as_secs_f32().min(0.05) } else { 10.0 };
        self.last_tick = now;
        let mut moving = false;

        // Rebote e iconos nuevos son comunes: las demás pantallas los pintan en cada paso
        // (también el último, para que no se queden a medias).
        if !self.bounce.is_empty() || !self.appear.is_empty() {
            self.repintar = true;
        }
        if !self.bounce.is_empty() {
            self.bounce.retain(|_, t0| t0.elapsed().as_secs_f32() < BOUNCE_SECS);
            moving |= !self.bounce.is_empty();
        }
        if !self.appear.is_empty() {
            for v in self.appear.values_mut() {
                *v = (*v + dt / 0.35).min(1.0);
            }
            self.appear.retain(|_, v| *v < 1.0);
            moving = true;
        }
        if !self.slide.is_empty() {
            let k = (-dt * 12.0).exp();
            for v in self.slide.values_mut() {
                *v *= k;
            }
            self.slide.retain(|_, v| v.abs() > 0.25);
            moving = true;
        }

        let target_mag = if self.inside && self.cfg.lupa { 1.0 } else { 0.0 };
        self.mag += (target_mag - self.mag) * (1.0 - (-dt * 18.0).exp());
        if (target_mag - self.mag).abs() < 0.004 {
            self.mag = target_mag;
        } else {
            moving = true;
        }

        let target_vis = if self.hidden { 0.0 } else { 1.0 };
        let before = self.visible_frac;
        self.visible_frac += (target_vis - self.visible_frac) * (1.0 - (-dt * 14.0).exp());
        if (target_vis - self.visible_frac).abs() < 0.003 {
            self.visible_frac = target_vis;
        } else {
            moving = true;
        }
        if (before - self.visible_frac).abs() > f32::EPSILON {
            self.layout();
        }
        self.sync_region();
        self.invalidate();
        if !moving {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_ANIM);
            }
        }
        moving
    }

    // -----------------------------------------------------------------------------------------
    // Dibujo
    // -----------------------------------------------------------------------------------------

    pub fn invalidate(&self) {
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// Repinta este dock y, al acabar el mensaje, los de las demás pantallas.
    pub fn invalidate_todas(&mut self) {
        self.invalidate();
        self.repintar = true;
    }

    fn bitmap(&mut self, rt: &ID2D1RenderTarget, source: &str, px: i32) -> Option<ID2D1Bitmap> {
        if let Some(b) = self.bitmaps.get(source) {
            return b.clone();
        }
        let wic: Option<IWICBitmapSource> = self.icons.get(source, px);
        let b = wic.and_then(|w| unsafe { rt.CreateBitmapFromWicBitmap(&w, None).ok() });
        self.bitmaps.insert(source.to_string(), b.clone());
        b
    }

    pub fn paint(&mut self) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(self.hwnd, &mut ps);
            let _ = self.draw();
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    fn draw(&mut self) -> windows::core::Result<()> {
        let (sw, sh) = self.glass.size();
        if sw <= 1 || sh <= 1 {
            return Ok(());
        }
        let s = self.scale_dpi;
        let fr = self.frame();
        let cap_x = (fr.cap_left * s).round();
        let cap_y = (HEAD * s).round();
        let cap_w = (fr.cap_w * s).round();
        let cap_h = sh as f32 - cap_y;
        self.glass.set_capsule(cap_x, cap_y, cap_w, cap_h, RADIUS * s)?;

        let dc = self.glass.begin()?;
        let rt: ID2D1RenderTarget = dc.cast()?;
        // Se pide el icono a 128 px y Direct2D lo reduce con filtro cúbico: nítido a cualquier escala.
        let bitmaps: Vec<Option<ID2D1Bitmap>> = (0..self.items.len())
            .map(|i| {
                if self.items[i].kind == Kind::App {
                    let src = self.items[i].icon_source.clone();
                    self.bitmap(&rt, &src, 128)
                } else {
                    None
                }
            })
            .collect();
        unsafe {
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            let brush: ID2D1SolidColorBrush = rt.CreateSolidColorBrush(&ink(0.10), None)?;

            // Cuerpo de cristal, desplazado a la posición de la cápsula.
            let mut base = Matrix3x2::default();
            rt.GetTransform(&mut base);
            let mut shifted = base;
            shifted.M31 += cap_x;
            shifted.M32 += cap_y;
            rt.SetTransform(&shifted);
            gfx::liquid_glass(&rt, cap_w, cap_h, RADIUS * s, s);
            rt.SetTransform(&base);

            let icon_bottom = (HEAD + PAD_Y + ICON) * s;
            let (ini, apps_n) = (self.primera_app(), self.fin_apps());

            // Rayas divisorias: inicio | apps | (Productividad |) widgets, centradas en el hueco entre grupos.
            let mut cuts: Vec<usize> = vec![ini];
            match self.prod {
                Some((ps, pe)) => {
                    cuts.push(ps);
                    cuts.push(pe);
                }
                None => cuts.push(apps_n),
            }
            if self.items.last().is_some_and(|it| it.kind == Kind::Actualizar) {
                cuts.push(self.items.len() - 1);
            }
            cuts.dedup();
            for b in cuts {
                if b == 0 || b >= self.items.len() {
                    continue;
                }
                let right_of = fr.centers[b - 1] + ICON * fr.scales[b - 1] / 2.0;
                let left_of = fr.centers[b] - ICON * fr.scales[b] / 2.0;
                let x = ((right_of + left_of) / 2.0 * s).round() + 0.5;
                brush.SetColor(&ink(0.20));
                rt.DrawLine(
                    Vector2 { X: x, Y: (HEAD + PAD_Y + 4.0) * s },
                    Vector2 { X: x, Y: (HEAD + PAD_Y + ICON - 4.0) * s },
                    &brush,
                    1.0,
                    None,
                );
            }

            // El icono arrastrado se dibuja el último, por encima de los demás.
            let dragged = self
                .drag
                .as_ref()
                .filter(|d| d.active)
                .and_then(|d| self.items.iter().position(|it| it.kind == Kind::App && item_key(it) == d.key));
            let mut seq: Vec<usize> = (0..self.items.len()).filter(|i| Some(*i) != dragged).collect();
            seq.extend(dragged);
            for i in seq {
                let kind = self.items[i].kind;
                let pressed = if self.pressed == Some(i) { 0.92 } else { 1.0 };
                let key = item_key(&self.items[i]);
                // Icono nuevo: crece desde nada con una curva suave.
                let grow = self.appear.get(&key).map(|v| ease_out(*v)).unwrap_or(1.0);
                let k = fr.scales[i] * pressed * grow;
                let cx = fr.centers[i] * s;
                let px = ICON * s * k;
                // Los elementos crecen hacia arriba desde su base, como en macOS (y rebotan al abrirse).
                let lift = self.bounce_offset(&key) * s;
                let bottom = icon_bottom - ICON * s * fr.scales[i] * (1.0 - pressed) / 2.0 - lift;
                let rect = D2D_RECT_F { left: cx - px / 2.0, top: bottom - px, right: cx + px / 2.0, bottom };
                match kind {
                    Kind::App => {
                        let r = if self.mag < 0.001 { snap(rect) } else { rect };
                        if let Some(b) = &bitmaps[i] {
                            dc.DrawBitmap(b, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                        } else {
                            brush.SetColor(&ink(0.25));
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 8.0 * s, radiusY: 8.0 * s }, &brush);
                        }
                        self.draw_indicator(&rt, &brush, i, cx, sh as f32);
                    }
                    Kind::Claude => {
                        let acct = self.items[i].acct.clone();
                        self.draw_claude(&rt, &brush, rect, k, acct.as_deref())
                    }
                    Kind::Inicio => self.draw_inicio(&rt, &brush, rect, k),
                    Kind::System => self.draw_system(&rt, &brush, rect, k),
                    Kind::Escritorios => self.draw_escritorios(&rt, &brush, rect, k),
                    Kind::Clock => self.draw_clock(&rt, &brush, rect, k),
                    Kind::Actualizar => self.draw_actualizar(&rt, &brush, rect, k),
                    Kind::Media => self.draw_media_tile(&dc, &brush, rect, k),
                    Kind::Tray => self.draw_tray_tile(&dc, &brush, rect, k),
                }
            }
        }
        Ok(())
    }

    /// Punto bajo las apps abiertas y pastilla bajo la activa, centrados en el margen inferior.
    fn draw_indicator(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, i: usize, cx: f32, h: f32) {
        let it = &self.items[i];
        if it.windows.is_empty() {
            return;
        }
        let s = self.scale_dpi;
        let y = h - (PAD_Y / 2.0) * s;
        unsafe {
            if it.windows.contains(&self.foreground) {
                brush.SetColor(&ink(0.95));
                let w = 5.0 * s;
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: cx - w, top: y - 1.5 * s, right: cx + w, bottom: y + 1.5 * s },
                        radiusX: 1.5 * s,
                        radiusY: 1.5 * s,
                    },
                    brush,
                );
            } else {
                brush.SetColor(&ink(0.60));
                rt.FillEllipse(
                    &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: y }, radiusX: 1.75 * s, radiusY: 1.75 * s },
                    brush,
                );
            }
        }
    }

    fn text_in(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, txt: &str, rect: D2D_RECT_F, size: f32, weight: i32) {
        if let Some(fmt) = self.text.format(size, weight, DWRITE_TEXT_ALIGNMENT_CENTER) {
            self.text.draw(rt, &fmt, txt, rect, brush);
        }
    }

    /// Sesiones de Claude Code que te necesitan (permiso o tu respuesta) y aún no has visto.
    pub fn attention_count(&self) -> usize {
        self.activity
            .sessions
            .iter()
            .filter(|s| s.waiting || (s.done && !self.seen.iter().any(|(id, t)| *id == s.id && *t == s.modified)))
            .count()
    }

    /// Límites de Claude: sesión (5 h) arriba y semana abajo, con color según lo usado.
    fn draw_claude(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32, acct: Option<&str>) {
        let n = if acct.is_none() { self.attention_count() } else { 0 };
        if n > 0 {
            let s = self.scale_dpi * k;
            let c = Vector2 { X: r.right + 3.0 * s, Y: r.top - 1.0 * s };
            let waiting = self.activity.sessions.iter().any(|x| x.waiting);
            unsafe {
                brush.SetColor(&hex(if waiting { 0xFF6B6B } else { 0xFF9F0A }, 1.0));
                rt.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: 7.0 * s, radiusY: 7.0 * s }, brush);
                brush.SetColor(&color(1.0, 1.0, 1.0, 1.0));
            }
            let br = D2D_RECT_F { left: c.X - 7.0 * s, top: c.Y - 7.0 * s, right: c.X + 7.0 * s, bottom: c.Y + 7.0 * s };
            self.text_in(rt, brush, &n.to_string(), br, 9.5 * s, 700);
        }
        let s = self.scale_dpi * k;
        let h = r.bottom - r.top;
        let wide = D2D_RECT_F { left: r.left - 5.0 * s, right: r.right + 5.0 * s, ..r };
        let half_top = D2D_RECT_F { bottom: r.top + h * 0.53, ..wide };
        let half_bot = D2D_RECT_F { top: r.top + h * 0.47, ..wide };
        let (sess, week) = match acct {
            None => match &self.claude {
                Some(u) => (u.session.as_ref().map(|l| l.pct), u.week.as_ref().map(|l| l.pct)),
                None => (None, None),
            },
            Some(id) => match self.usos.iter().find(|(i, _)| i == id) {
                Some((_, u)) => (u.session.as_ref().map(|l| l.pct), u.week.as_ref().map(|l| l.pct)),
                None => (None, None),
            },
        };
        // Con varias cuentas, una rayita de su color debajo para distinguirlas.
        if self.items.iter().filter(|it| it.kind == Kind::Claude).count() > 1 {
            let col = match acct {
                None => self.cuentas.iter().find(|c| c.principal).map(|c| c.color),
                Some(id) => self.cuentas.iter().find(|c| c.id == id).map(|c| c.color),
            }
            .unwrap_or(0xD97757);
            let cx = (r.left + r.right) / 2.0;
            let y = r.bottom + 4.5 * s;
            unsafe {
                brush.SetColor(&hex(col, 1.0));
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: cx - 6.0 * s, top: y - 1.5 * s, right: cx + 6.0 * s, bottom: y + 1.5 * s }, radiusX: 1.5 * s, radiusY: 1.5 * s },
                    brush,
                );
            }
        }
        for (val, rect) in [(sess, half_top), (week, half_bot)] {
            unsafe {
                match val {
                    Some(p) => brush.SetColor(&level_color(p as f32)),
                    None => brush.SetColor(&ink(0.45)),
                }
            }
            let t = val.map(|p| format!("{p}%")).unwrap_or_else(|| "--".into());
            self.text_in(rt, brush, &t, rect, 12.5 * s, 700);
        }
    }

    /// CPU (anillo exterior) y RAM (anillo interior).
    fn draw_system(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32) {
        let s = self.scale_dpi * k;
        let c = Vector2 { X: (r.left + r.right) / 2.0, Y: (r.top + r.bottom) / 2.0 };
        let w = 3.0 * s;
        let outer = (r.right - r.left) / 2.0 - w / 2.0 - 1.0 * s;
        let inner = outer - w * 1.8;
        let track = ink(0.14);
        let fill = |p: f32| if p >= 85.0 { hex(0xFF6B6B, 1.0) } else { ink(0.95) };
        gfx::ring(&self.d2d, rt, brush, self.stroke.as_ref(), c, outer, w, self.cpu_pct, track, fill(self.cpu_pct));
        gfx::ring(&self.d2d, rt, brush, self.stroke.as_ref(), c, inner, w, self.ram.pct, track, fill(self.ram.pct));
    }

    /// Escritorios virtuales: el número del que está en uso y, debajo, un punto por cada uno.
    fn draw_escritorios(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32) {
        let s = self.scale_dpi * k;
        let (n, actual) = (self.escritorios.nombres.len(), self.escritorios.actual);
        unsafe {
            brush.SetColor(&ink(0.12));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 9.0 * s, radiusY: 9.0 * s }, brush);
        }
        // Con más de cinco no caben los puntos: solo el número, centrado.
        let puntos = n <= 5;
        let tr = D2D_RECT_F { bottom: r.bottom - if puntos { 9.0 * s } else { 0.0 }, ..r };
        self.label(rt, brush, &(actual + 1).to_string(), tr, 15.0 * k, 700, DWRITE_TEXT_ALIGNMENT_CENTER, ink(1.0));
        if puntos {
            let paso = 6.0 * s;
            let x0 = (r.left + r.right) / 2.0 - paso * (n as f32 - 1.0) / 2.0;
            for i in 0..n {
                let p = Vector2 { X: x0 + i as f32 * paso, Y: r.bottom - 7.0 * s };
                unsafe {
                    brush.SetColor(&ink(if i == actual { 1.0 } else { 0.35 }));
                    rt.FillEllipse(&D2D1_ELLIPSE { point: p, radiusX: 1.75 * s, radiusY: 1.75 * s }, brush);
                }
            }
        }
    }

    /// Botón de actualizar: una losa de cristal como la de la bandeja, con la flecha de descarga
    /// en azul y un punto que avisa de "nuevo" (rojo con un aviso si falló, tenue mientras descarga).
    fn draw_actualizar(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32) {
        use crate::actualizar::Estado;
        let s = self.scale_dpi * k;
        let (c, g) = match &self.act {
            Estado::Error(_) => (hex(0xFF453A, 1.0), '\u{E7BA}'),
            Estado::Descargando(_) => (gfx::acento(0.45), '\u{E896}'),
            _ => (gfx::acento(1.0), '\u{E896}'),
        };
        unsafe {
            brush.SetColor(&ink(0.12));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 9.0 * s, radiusY: 9.0 * s }, brush);
            brush.SetColor(&c);
        }
        self.glyph(rt, brush, g, r, 15.0 * s);
        if !matches!(self.act, Estado::Descargando(_)) {
            let p = Vector2 { X: r.right - 4.0 * s, Y: r.top + 4.0 * s };
            unsafe {
                brush.SetColor(&c);
                rt.FillEllipse(&D2D1_ELLIPSE { point: p, radiusX: 3.5 * s, radiusY: 3.5 * s }, brush);
            }
        }
    }

    /// Botón de inicio: losa azul de cristal, como el icono de una app, con cuatro cristales blancos.
    fn draw_inicio(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32) {
        let s = self.scale_dpi * k;
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        let (lado, medio) = (7.0 * s, 1.25 * s);
        let (arriba, abajo) = gfx::losa_acento();
        gfx::losa(rt, r, 9.0 * s, s, arriba, abajo);
        // Los cristales pierden un poco de luz hacia abajo a la derecha.
        for (x, y, luz) in [
            (cx - medio - lado, cy - medio - lado, 1.0),
            (cx + medio, cy - medio - lado, 0.88),
            (cx - medio - lado, cy + medio, 0.88),
            (cx + medio, cy + medio, 0.74),
        ] {
            let losa = D2D_RECT_F { left: x, top: y, right: x + lado, bottom: y + lado };
            unsafe {
                brush.SetColor(&color(1.0, 1.0, 1.0, luz));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: losa, radiusX: 2.0 * s, radiusY: 2.0 * s }, brush);
            }
        }
    }

    fn draw_clock(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32) {
        let s = self.scale_dpi * k;
        let h = r.bottom - r.top;
        let hm = self.clock.hm.clone();
        let date = self.clock.short_date.clone();
        let wide = D2D_RECT_F { left: r.left - 8.0 * s, right: r.right + 8.0 * s, ..r };
        unsafe { brush.SetColor(&ink(1.0)) };
        self.text_in(rt, brush, &hm, D2D_RECT_F { bottom: r.top + h * 0.60, ..wide }, 13.0 * s, 700);
        unsafe { brush.SetColor(&ink(0.62)) };
        self.text_in(rt, brush, &date, D2D_RECT_F { top: r.top + h * 0.56, ..wide }, 9.5 * s, 600);
    }
}

// ---------------------------------------------------------------------------------------------
// Panel de uso de Claude
// ---------------------------------------------------------------------------------------------

const PANEL_W: f32 = 312.0;
const DETAIL_W: f32 = 268.0;
/// Alto de la isla abierta (para colocar paneles debajo).
const EXP_ISLAND_H: f32 = 200.0;

/// Curva de salida suave para las animaciones del panel.
fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}
const PANEL_PAD: f32 = 18.0;
const PANEL_RADIUS: f32 = 20.0;

impl Dock {
    fn panel_height(&self) -> f32 {
        // Izquierda: cabecera + 2 límites + semana + cifras + gráfica + pie
        let u = self.claude.as_ref();
        let week_rows = u.map(|u| u.scoped.len() + u.breakdown.len()).unwrap_or(0) as f32;
        let resets = u.map(|u| u.resets.len()).unwrap_or(0) as f32;
        let resets_h = if resets > 0.0 { 20.0 + resets * 20.0 + 8.0 } else { 0.0 };
        let left = PANEL_PAD + 30.0 + 2.0 * 80.0 + 6.0 + 20.0 + week_rows * 20.0 + 14.0 + 54.0 + 16.0 + 86.0 + 14.0 + resets_h + 18.0 + 16.0 + PANEL_PAD;
        // Derecha: el día con más filas, para que el panel no cambie de alto al cambiar de día.
        let rows = |l: usize| l.max(1) as f32 * 32.0 + 20.0 + 10.0;
        let right = u
            .map(|u| {
                u.day_detail
                    .iter()
                    .chain(u.plan_days.iter())
                    .chain(std::iter::once(&u.plan_total))
                    .map(|d| rows(d.projects.len()) + rows(d.models.len()))
                    .fold(0.0f32, f32::max)
            })
            .unwrap_or(0.0);
        left.max(PANEL_PAD + 32.0 + 66.0 + 8.0 + right + PANEL_PAD)
    }

    fn panel_size(&mut self, kind: PanelKind) -> (f32, f32) {
        match kind {
            PanelKind::Claude => (PANEL_W + DETAIL_W, self.panel_height()),
            PanelKind::Prod => (PROD_W, self.prod_height()),
            PanelKind::Media => (MEDIA_W, MEDIA_H),
            PanelKind::Settings => (ajustes::SETTINGS_W, ajustes::settings_h(self.cuentas.len(), self.lineas_novedades())),
            PanelKind::Tray => (TRAY_W, self.control_height()),
            PanelKind::Inicio => self.inicio_tam(),
            PanelKind::Calendario => (calendario::CAL_W, calendario::CAL_H),
        }
    }

    fn open_panel(&mut self, kind: PanelKind, i: usize) {
        if self.panel.visible() && self.panel_kind == Some(kind) {
            self.panel.hide();
            return;
        }
        // El clic que cierra el panel (al quitarle el foco) no debe volver a abrirlo.
        if crate::panel::just_hidden() && self.panel_kind == Some(kind) {
            return;
        }
        self.tip.hide();
        self.panel_pant = self.cur;
        self.panel_kind = Some(kind);
        self.panel_hover = None;
        self.vol_drag = false;
        if kind == PanelKind::Tray {
            self.volume = crate::audio::get();
            self.devices = crate::audio::outputs();
            crate::control::refresh(self.hwnd, self.control_shared.clone());
        }
        let s = self.scale_dpi;
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        let fr = self.frame();
        let (pw, ph) = self.panel_size(kind);
        let w = (pw * s).round() as i32;
        let h = (ph * s).round() as i32;
        let mon = self.monitor_rect();
        let (x, y) = if self.panel_from_island {
            // Abierto desde la isla: debajo de ella, centrado arriba.
            self.panel_from_island = false;
            let cx = (mon.left + mon.right) / 2;
            let float = if self.cfg.isla_flotante { 8.0 } else { 0.0 };
            let top = mon.top + ((EXP_ISLAND_H + 14.0 + float) * s) as i32;
            (gfx::acotar(cx - w / 2, mon.left + 8, mon.right - w - 8), top)
        } else {
            // Encima del dock en su sitio de reposo (aunque ahora esté escondido o subiendo).
            let cap = self.capsule_rect();
            let cx = match fr.centers.get(i) {
                Some(c) => wr.left + (c * s).round() as i32,
                None => (cap.left + cap.right) / 2,
            };
            (gfx::acotar(cx - w / 2, mon.left + 8, mon.right - w - 8), cap.top - h - (10.0 * s) as i32)
        };
        let y = gfx::acotar(y, mon.top + 8, mon.bottom - h - 8);
        crate::glasswin::animar(self.cfg.animaciones);
        self.panel.show(x, y, w, h, PANEL_RADIUS * s);
        if kind == PanelKind::Claude {
            // Por defecto, el tramo en curso de la semana del plan (o hoy).
            self.sel_day = self.dia_actual();
            self.panel_anim = 0.0;
            self.detail_anim = 0.0;
            self.panel_anim_start();
        }
        self.draw_panel();
        if kind == PanelKind::Media {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_MEDIA, 1000, None);
            }
        }
    }

    /// El tramo en curso de la semana del plan (o hoy).
    fn dia_actual(&self) -> usize {
        self.claude.as_ref().and_then(|u| u.plan_days.iter().position(|d| d.current)).unwrap_or(6)
    }

    fn panel_anim_start(&mut self) {
        if !self.cfg.animaciones {
            self.panel_anim = 1.0;
            self.detail_anim = 1.0;
            self.switches_step(0.0);
            return;
        }
        self.anim_last = Instant::now();
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_PANEL_ANIM, 8, None);
        }
    }

    /// Un paso de la animación de las barras del panel (~0,6 s).
    pub fn panel_anim_tick(&mut self) {
        let dt = self.anim_last.elapsed().as_secs_f32().min(0.05);
        self.anim_last = Instant::now();
        self.panel_anim = (self.panel_anim + dt / 0.6).min(1.0);
        // Iconos de la bandeja que se van: al terminar, se pone la lista nueva.
        if !self.tray_saliendo.is_empty() {
            for s in self.tray_saliendo.iter_mut() {
                s.2 = (s.2 + dt / 0.3).min(1.0);
            }
            if self.tray_saliendo.iter().all(|s| s.2 >= 1.0) || !self.panel.visible() {
                let nuevos = self.tray_pendiente.take().unwrap_or_else(tray::icons);
                self.aplicar_bandeja(nuevos);
            } else if self.panel_kind == Some(PanelKind::Tray) {
                self.draw_panel();
            }
        }
        self.detail_anim = (self.detail_anim + dt / 0.45).min(1.0);
        let switching = self.switches_step(dt);
        if self.panel.visible() && matches!(self.panel_kind, Some(PanelKind::Claude | PanelKind::Settings)) {
            self.draw_panel();
        }
        if (self.panel_anim >= 1.0 && self.detail_anim >= 1.0 && !switching && self.tray_saliendo.is_empty()) || !self.panel.visible() {
            self.panel_anim = 1.0;
            self.detail_anim = 1.0;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_PANEL_ANIM);
            }
        }
    }

    /// Ajusta el alto del panel abierto (p. ej. si cambia el número de iconos de la bandeja).
    fn resize_panel(&mut self) {
        let Some(kind) = self.panel_kind else { return };
        let s = self.scale_dpi;
        let (pw, ph) = self.panel_size(kind);
        let (w, h) = ((pw * s).round() as i32, (ph * s).round() as i32);
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.panel.hwnd, &mut r);
        }
        if r.bottom - r.top != h {
            self.panel.show(r.left, r.bottom - h, w, h, PANEL_RADIUS * s);
        }
    }

    fn draw_panel(&mut self) {
        self.hits.clear();
        crate::panel::escape_propio(self.panel_kind == Some(PanelKind::Inicio) && self.inicio_escribiendo());
        if self.panel_kind != Some(PanelKind::Inicio) {
            crate::panel::sobre_texto(false);
        }
        match self.panel_kind {
            Some(PanelKind::Claude) => self.draw_claude_panel(),
            Some(PanelKind::Prod) => self.draw_prod_panel(),
            Some(PanelKind::Media) => self.draw_media_panel(),
            Some(PanelKind::Tray) => self.draw_tray_panel(),
            Some(PanelKind::Settings) => self.draw_settings_panel(),
            Some(PanelKind::Inicio) => self.draw_inicio_panel(),
            Some(PanelKind::Calendario) => self.draw_calendario(),
            None => {}
        }
    }

    fn label(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, t: &str, r: D2D_RECT_F, size: f32, weight: i32, align: DWRITE_TEXT_ALIGNMENT, c: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F) {
        unsafe { brush.SetColor(&c) };
        if let Some(fmt) = self.text.format(size * self.scale_dpi, weight, align) {
            self.text.draw(rt, &fmt, t, r, brush);
        }
    }

    fn draw_claude_panel(&mut self) {
        let (pw, ph) = self.panel.glass.size();
        let Ok(dc) = self.panel.glass.begin() else { return };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let s = self.scale_dpi;
        let usage = self.claude.clone().unwrap_or_default();
        let fg = ink(1.0);
        let muted = ink(0.55);
        let faint = ink(0.10);
        // Columna izquierda: límites, cifras y gráfica. Derecha: detalle del día elegido.
        let (l, r) = (PANEL_PAD * s, (PANEL_W - PANEL_PAD) * s);
        let (dl, dr) = ((PANEL_W + 6.0) * s, pw as f32 - PANEL_PAD * s);
        let row = |y: f32, h: f32| D2D_RECT_F { left: l, top: y * s, right: r, bottom: (y + h) * s };
        let grow = ease_out(self.panel_anim);
        let grow_d = ease_out(self.detail_anim);
        unsafe {
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            gfx::liquid_glass(&rt, pw as f32, ph as f32, PANEL_RADIUS * s, s);
            let Ok(brush) = rt.CreateSolidColorBrush(&fg, None) else { return };
            let mut y = PANEL_PAD;

            // Cabecera
            self.label(&rt, &brush, "Claude", row(y, 22.0), 16.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            let when = match &usage.stale_at {
                Some(t) => format!("límites de las {t}"),
                None => usage.updated.clone(),
            };
            let head_right = match &usage.plan {
                Some(p) => format!("Plan {p}  ·  {when}"),
                None => when,
            };
            self.label(&rt, &brush, &head_right, row(y, 22.0), 11.5, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
            y += 30.0;

            // Límites (las barras crecen al abrir)
            for (name, lim) in [("Sesión · 5 h", &usage.session), ("Semana", &usage.week)] {
                self.label(&rt, &brush, name, row(y, 16.0), 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                match lim {
                    Some(v) => {
                        let c = level_color(v.pct as f32);
                        self.label(&rt, &brush, &format!("reinicia {}", v.resets), row(y, 16.0), 11.5, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
                        let shown = (v.pct as f32 * grow).round() as u32;
                        self.label(&rt, &brush, &format!("{shown} %"), row(y + 16.0, 28.0), 22.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, c);
                        self.label(&rt, &brush, &format!("queda {} %", 100u32.saturating_sub(v.pct)), row(y + 22.0, 20.0), 12.0, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, fg);
                        let track = D2D_RECT_F { left: l, top: (y + 48.0) * s, right: r, bottom: (y + 54.0) * s };
                        brush.SetColor(&faint);
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: 3.0 * s, radiusY: 3.0 * s }, &brush);
                        let w = (r - l) * (v.pct.min(100) as f32 / 100.0) * grow;
                        brush.SetColor(&c);
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT { rect: D2D_RECT_F { right: l + w.max(6.0 * s), ..track }, radiusX: 3.0 * s, radiusY: 3.0 * s },
                            &brush,
                        );
                        let (txt, col) = match (&v.eta, v.projected) {
                            (Some(t), _) => (format!("Al ritmo actual llegas al 100 % el {t}"), hex(0xFF8A80, 1.0)),
                            (None, Some(p)) => (format!("Al ritmo actual acabarás en torno al {p} %"), muted),
                            _ => ("Aún sin datos para estimar el ritmo".to_string(), muted),
                        };
                        self.label(&rt, &brush, &txt, row(y + 58.0, 16.0), 11.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, col);
                    }
                    None => {
                        let why = usage.error.clone().unwrap_or_else(|| "cargando…".into());
                        self.label(&rt, &brush, &format!("No disponible: {why}"), row(y + 18.0, 20.0), 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                    }
                }
                y += 80.0;
            }
            y += 6.0;

            // Detalle de la semana: por modelo y por producto.
            self.label(&rt, &brush, "Esta semana", row(y, 16.0), 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            y += 20.0;
            let mut week_rows: Vec<(String, u32)> = usage.scoped.iter().map(|(n, p)| (format!("Límite de {n}"), *p)).collect();
            week_rows.extend(usage.breakdown.iter().cloned());
            for (name, p) in &week_rows {
                self.label(&rt, &brush, name, row(y, 18.0), 12.5, 500, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                self.label(&rt, &brush, &format!("{p} %"), row(y, 18.0), 12.5, 600, DWRITE_TEXT_ALIGNMENT_TRAILING, fg);
                y += 20.0;
            }
            y += 14.0;

            // Cifras
            let gap = 8.0 * s;
            let col_w = (r - l - gap * 2.0) / 3.0;
            let stats = [
                (claude::fmt_tokens(usage.today_tokens), "tokens hoy"),
                (usage.today_msgs.to_string(), "respuestas hoy"),
                if usage.plan_days.len() == 7 {
                    (claude::fmt_tokens(usage.plan_total.tokens), "tokens semana")
                } else {
                    (claude::fmt_tokens(usage.week_tokens), "tokens 7 días")
                },
            ];
            for (i, (val, name)) in stats.iter().enumerate() {
                let x0 = l + (col_w + gap) * i as f32;
                let cell = D2D_RECT_F { left: x0, top: y * s, right: x0 + col_w, bottom: (y + 54.0) * s };
                brush.SetColor(&ink(0.06));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: cell, radiusX: 10.0 * s, radiusY: 10.0 * s }, &brush);
                self.label(&rt, &brush, val, D2D_RECT_F { top: (y + 6.0) * s, bottom: (y + 32.0) * s, ..cell }, 17.0, 700, DWRITE_TEXT_ALIGNMENT_CENTER, fg);
                self.label(&rt, &brush, name, D2D_RECT_F { top: (y + 30.0) * s, bottom: (y + 48.0) * s, ..cell }, 10.5, 500, DWRITE_TEXT_ALIGNMENT_CENTER, muted);
            }
            y += 54.0 + 16.0;

            // Gráfica de la semana del plan (del último reinicio semanal al siguiente).
            // Cada barra se puede pulsar; "Toda la semana" junta los 7 tramos.
            let plan = usage.plan_days.len() == 7;
            let bars: Vec<claude::Day> = if plan { usage.plan_days.clone() } else { usage.day_detail.clone() };
            let title = if plan { "Semana del plan" } else { "Últimos 7 días" };
            self.label(&rt, &brush, title, row(y, 16.0), 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            let chip = D2D_RECT_F { left: r - 108.0 * s, top: (y - 3.0) * s, right: r, bottom: (y + 17.0) * s };
            self.hits.push((chip, Hit::Day(7)));
            let week_sel = self.sel_day == 7;
            brush.SetColor(&if week_sel { hex(0xE8825A, 1.0) } else { ink(if self.panel_hover == Some(Hit::Day(7)) { 0.18 } else { 0.10 }) });
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: chip, radiusX: 10.0 * s, radiusY: 10.0 * s }, &brush);
            self.label(&rt, &brush, "Toda la semana", chip, 10.5, 600, DWRITE_TEXT_ALIGNMENT_CENTER, fg);
            let chart_top = y + 22.0;
            let chart_h = 46.0;
            let max = bars.iter().map(|d| d.tokens).max().unwrap_or(0).max(1) as f32;
            let letters = crate::idioma::INICIALES[usize::from(crate::idioma::ingles())];
            let slot = (r - l) / 7.0;
            for (i, d) in bars.iter().enumerate().take(7) {
                let x0 = l + slot * i as f32 + 5.0 * s;
                let x1 = l + slot * (i as f32 + 1.0) - 5.0 * s;
                // Las barras crecen escalonadas, de izquierda a derecha.
                let k = ease_out(((self.panel_anim * 1.4) - i as f32 * 0.06).clamp(0.0, 1.0));
                let bh = ((d.tokens as f32 / max) * chart_h * k).max(3.0);
                let bar = D2D_RECT_F { left: x0, top: (chart_top + chart_h - bh) * s, right: x1, bottom: (chart_top + chart_h) * s };
                let selected = self.sel_day == i || week_sel;
                let hover = self.panel_hover == Some(Hit::Day(i));
                if d.future {
                    // Lo que queda de semana: hueco discontinuo, sin pulsar.
                    let ghost = D2D_RECT_F { top: (chart_top + chart_h - 10.0) * s, ..bar };
                    brush.SetColor(&ink(0.18));
                    rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ghost, radiusX: 4.0 * s, radiusY: 4.0 * s }, &brush, 1.0 * s, None);
                } else {
                    let hit = D2D_RECT_F { left: x0 - 4.0 * s, top: chart_top * s, right: x1 + 4.0 * s, bottom: (chart_top + chart_h + 17.0) * s };
                    self.hits.push((hit, Hit::Day(i)));
                    brush.SetColor(&if selected {
                        hex(0xE8825A, 1.0)
                    } else if hover {
                        ink(0.40)
                    } else {
                        ink(0.22)
                    });
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar, radiusX: 4.0 * s, radiusY: 4.0 * s }, &brush);
                }
                let letter = if plan { d.dow.clone() } else { letters[(self.clock.dow as usize + 7 - (6 - i)) % 7].to_string() };
                let lr = D2D_RECT_F { left: x0 - 4.0 * s, top: (chart_top + chart_h + 3.0) * s, right: x1 + 4.0 * s, bottom: (chart_top + chart_h + 17.0) * s };
                let lc = if d.future { ink(0.30) } else if self.sel_day == i { fg } else { muted };
                self.label(&rt, &brush, &letter, lr, 10.0, if self.sel_day == i || d.current { 700 } else { 500 }, DWRITE_TEXT_ALIGNMENT_CENTER, lc);
                if d.current {
                    brush.SetColor(&hex(0xE8825A, 1.0));
                    rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: (x0 + x1) / 2.0, Y: (chart_top + chart_h + 20.0) * s }, radiusX: 1.6 * s, radiusY: 1.6 * s }, &brush);
                }
            }
            y += 86.0 + 14.0;
            // Restablecimientos gratis
            if !usage.resets.is_empty() {
                let total: u32 = usage.resets.iter().map(|r| r.1).sum();
                self.label(&rt, &brush, "Restablecimientos gratis", row(y, 16.0), 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                self.label(&rt, &brush, &format!("{total} disponibles"), row(y, 16.0), 11.5, 600, DWRITE_TEXT_ALIGNMENT_TRAILING, hex(0x5FD68A, 1.0));
                y += 20.0;
                for (name, n, exp) in &usage.resets {
                    let txt = format!("{name} · {n}");
                    self.label(&rt, &brush, &txt, row(y, 18.0), 12.5, 600, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                    if !exp.is_empty() {
                        self.label(&rt, &brush, &format!("caduca {exp}"), row(y, 18.0), 11.0, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
                    }
                    y += 20.0;
                }
                y += 8.0;
            }
            let credits = usage.credits.clone().unwrap_or_else(|| "Créditos extra: sin datos".into());
            self.label(&rt, &brush, &credits, row(y, 16.0), 11.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            y += 18.0;
            self.label(&rt, &brush, "Se actualiza cada minuto · consultar no gasta uso", row(y, 16.0), 10.5, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);

            // --- Columna derecha: detalle del día elegido ---
            brush.SetColor(&ink(0.08));
            rt.FillRectangle(&D2D_RECT_F { left: (PANEL_W - 3.0) * s, top: PANEL_PAD * s, right: (PANEL_W - 2.0) * s, bottom: ph as f32 - PANEL_PAD * s }, &brush);
            let drow = |y: f32, h: f32| D2D_RECT_F { left: dl, top: y * s, right: dr, bottom: (y + h) * s };
            let mut y = PANEL_PAD;
            let plan = usage.plan_days.len() == 7;
            let names = ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"];
            let months = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
            let fmt_date = |date: &str| -> (String, usize) {
                let p: Vec<&str> = date.split('-').collect();
                let y = p.first().and_then(|v| v.parse::<i32>().ok()).unwrap_or(2000);
                let m = p.get(1).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 12);
                let d = p.get(2).and_then(|v| v.parse::<u32>().ok()).unwrap_or(1);
                // Día de la semana (Zeller simplificado; 0 = domingo).
                let (yy, mm) = if m < 3 { (y - 1, m as i32 + 12) } else { (y, m as i32) };
                let k = yy % 100;
                let j = yy / 100;
                let h = (d as i32 + (13 * (mm + 1)) / 5 + k + k / 4 + j / 4 + 5 * j) % 7;
                let dow = ((h + 6) % 7) as usize;
                (format!("{d} {}", months[m - 1]), dow)
            };
            let hour = usage.week.as_ref().and_then(|w| w.resets.split(' ').nth(1).map(String::from)).unwrap_or_default();
            let (day, title, date_txt) = if self.sel_day == 7 && plan {
                let first = fmt_date(&usage.plan_days[0].date).0;
                let until = usage.week.as_ref().map(|w| w.resets.clone()).unwrap_or_default();
                (usage.plan_total.clone(), "Toda la semana".to_string(), format!("{first} → {until}"))
            } else if plan {
                let d = usage.plan_days.get(self.sel_day.min(6)).cloned().unwrap_or_default();
                let (dt, dow) = fmt_date(&d.date);
                let t = if d.current { "Tramo en curso".to_string() } else {
                    let n = names[dow];
                    n[..1].to_uppercase() + &n[1..]
                };
                let sub = if hour.is_empty() { dt } else { format!("{dt} · desde {hour}") };
                (d, t, sub)
            } else {
                let d = usage.day_detail.get(self.sel_day.min(6)).cloned().unwrap_or_default();
                let (dt, dow) = fmt_date(&d.date);
                let t = if self.sel_day == 6 { "Hoy".to_string() } else if self.sel_day == 5 { "Ayer".to_string() } else { "Detalle del día".to_string() };
                (d, t, format!("{} {dt}", names[dow]))
            };
            self.label(&rt, &brush, &title, drow(y, 22.0), 16.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            self.label(&rt, &brush, &date_txt, drow(y, 22.0), 11.5, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
            y += 32.0;
            // Cifras del día
            let half = (dr - dl - 8.0 * s) / 2.0;
            for (n, (val, name)) in [(claude::fmt_tokens(day.tokens), "tokens"), (day.msgs.to_string(), "respuestas")].iter().enumerate() {
                let x0 = dl + n as f32 * (half + 8.0 * s);
                let cell = D2D_RECT_F { left: x0, top: y * s, right: x0 + half, bottom: (y + 50.0) * s };
                brush.SetColor(&ink(0.06));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: cell, radiusX: 10.0 * s, radiusY: 10.0 * s }, &brush);
                self.label(&rt, &brush, val, D2D_RECT_F { top: (y + 5.0) * s, bottom: (y + 30.0) * s, ..cell }, 17.0, 700, DWRITE_TEXT_ALIGNMENT_CENTER, fg);
                self.label(&rt, &brush, name, D2D_RECT_F { top: (y + 28.0) * s, bottom: (y + 45.0) * s, ..cell }, 10.5, 500, DWRITE_TEXT_ALIGNMENT_CENTER, muted);
            }
            y += 50.0 + 16.0;
            let palette = [0xE8825A, 0x7AA2F7, 0x5FD68A, 0xC792EA, 0xFFB347];
            self.label(&rt, &brush, "Solo Claude Code de este PC", drow(y - 10.0, 14.0), 10.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            y += 8.0;
            for (head, list) in [("En qué proyectos", &day.projects), ("Con qué modelos", &day.models)] {
                self.label(&rt, &brush, head, drow(y, 16.0), 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                y += 20.0;
                if list.is_empty() {
                    self.label(&rt, &brush, "Sin actividad", drow(y, 18.0), 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                    y += 26.0;
                }
                let top = list.iter().map(|x| x.1).max().unwrap_or(1).max(1) as f32;
                for (n, (name, tok)) in list.iter().enumerate() {
                    let pct = if day.tokens > 0 { (*tok as f32 / day.tokens as f32 * 100.0).round() as u32 } else { 0 };
                    if let Some(f) = self.text.line(12.5 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        brush.SetColor(&fg);
                        self.text.draw(&rt, &f, name, D2D_RECT_F { right: dr - 86.0 * s, ..drow(y, 18.0) }, &brush);
                    }
                    self.label(&rt, &brush, &format!("{}  ·  {pct} %", claude::fmt_tokens(*tok)), drow(y, 18.0), 11.5, 600, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
                    let track = D2D_RECT_F { left: dl, top: (y + 21.0) * s, right: dr, bottom: (y + 25.0) * s };
                    brush.SetColor(&faint);
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: 2.0 * s, radiusY: 2.0 * s }, &brush);
                    let w = (dr - dl) * (*tok as f32 / top) * grow_d;
                    brush.SetColor(&hex(palette[n % palette.len()], 1.0));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { right: dl + w.max(4.0 * s), ..track }, radiusX: 2.0 * s, radiusY: 2.0 * s }, &brush);
                    y += 32.0;
                }
                y += 10.0;
            }
        }
    }
}
// ---------------------------------------------------------------------------------------------
// Música y bandeja: elementos del dock y paneles
// ---------------------------------------------------------------------------------------------

const MEDIA_W: f32 = 328.0;
const MEDIA_H: f32 = 232.0;
const TRAY_W: f32 = 360.0;
const TRAY_COLS: usize = 7;
const TRAY_CELL: f32 = 42.0;
/// Centro de control: alto del bloque Wi-Fi/Bluetooth/música y separación entre tarjetas.
const CC_TOP: f32 = 132.0;
const CC_GAP: f32 = 10.0;

fn contains(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

/// Pinta una imagen recortada en rectángulo redondeado, cubriendo todo el hueco (como `cover` en CSS).
fn fill_image(dc: &ID2D1DeviceContext, bmp: &ID2D1Bitmap, r: D2D_RECT_F, radius: f32, opacity: f32) {
    unsafe {
        let size = bmp.GetSize();
        if size.width <= 0.0 || size.height <= 0.0 {
            return;
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let k = (w / size.width).max(h / size.height);
        let tx = r.left + (w - size.width * k) / 2.0;
        let ty = r.top + (h - size.height * k) / 2.0;
        let props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        };
        let Ok(brush) = dc.CreateBitmapBrush(bmp, Some(&props), None) else { return };
        brush.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: tx, M32: ty });
        brush.SetOpacity(opacity);
        dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, &brush);
    }
}

impl Dock {
    fn media_bitmap(&mut self, rt: &ID2D1RenderTarget) -> Option<ID2D1Bitmap> {
        let m = self.media.as_ref()?;
        if let Some((id, b)) = &self.media_bmp {
            if *id == m.thumb_id {
                return b.clone();
            }
        }
        let id = m.thumb_id;
        let b = m
            .thumb
            .clone()
            .and_then(|bytes| self.icons.decode(&bytes))
            .and_then(|w| unsafe { rt.CreateBitmapFromWicBitmap(&w, None).ok() });
        self.media_bmp = Some((id, b.clone()));
        b
    }

    fn tray_bitmap(&mut self, rt: &ID2D1RenderTarget, icon: &TrayIcon) -> Option<ID2D1Bitmap> {
        if let Some(b) = self.tray_bmps.get(&icon.icon_gen) {
            return b.clone();
        }
        let b = self.icons.de_hicon(icon.icon).and_then(|w| unsafe { rt.CreateBitmapFromWicBitmap(&w, None).ok() });
        self.tray_bmps.insert(icon.icon_gen, b.clone());
        b
    }

    fn glyph(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, g: char, r: D2D_RECT_F, size: f32) {
        if let Some(fmt) = self.text.icons(size) {
            self.text.draw(rt, &fmt, &g.to_string(), r, brush);
        }
    }

    fn fill_poly(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, pts: &[(f32, f32)]) {
        unsafe {
            let Ok(geo) = self.d2d.CreatePathGeometry() else { return };
            let Ok(sink) = geo.Open() else { return };
            sink.BeginFigure(Vector2 { X: pts[0].0, Y: pts[0].1 }, D2D1_FIGURE_BEGIN_FILLED);
            let rest: Vec<Vector2> = pts[1..].iter().map(|p| Vector2 { X: p.0, Y: p.1 }).collect();
            sink.AddLines(&rest);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            rt.FillGeometry(&geo, brush, None);
        }
    }

    /// Carátula de lo que suena; con un ecualizador pequeño si está sonando.
    fn draw_media_tile(&mut self, dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32) {
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let s = self.scale_dpi * k;
        let playing = self.media.as_ref().is_some_and(|m| m.playing);
        let opacity = if playing { 1.0 } else { 0.6 };
        unsafe {
            match self.media_bitmap(&rt) {
                Some(b) => fill_image(dc, &b, r, 8.0 * s, opacity),
                None => {
                    brush.SetColor(&hex(0xE8825A, 0.9 * opacity));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 8.0 * s, radiusY: 8.0 * s }, brush);
                    brush.SetColor(&color(1.0, 1.0, 1.0, 0.95));
                    self.glyph(&rt, brush, '\u{EC4F}', r, 16.0 * s);
                }
            }
            // Insignia: ecualizador (sonando) o pausa.
            let d = 13.0 * s;
            let c = Vector2 { X: r.right - d / 2.0 + 2.0 * s, Y: r.bottom - d / 2.0 + 2.0 * s };
            brush.SetColor(&paper(0.92));
            rt.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: d / 2.0, radiusY: d / 2.0 }, brush);
            brush.SetColor(&ink(0.95));
            let bw = 1.6 * s;
            if playing {
                for (j, hgt) in [0.45f32, 0.85, 0.6].iter().enumerate() {
                    let x = c.X + (j as f32 - 1.0) * 2.6 * s;
                    let h = hgt * 7.0 * s;
                    let bar = D2D_RECT_F { left: x - bw / 2.0, top: c.Y + 3.5 * s - h, right: x + bw / 2.0, bottom: c.Y + 3.5 * s };
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar, radiusX: bw / 2.0, radiusY: bw / 2.0 }, brush);
                }
            } else {
                for dx in [-1.6f32, 1.6] {
                    let x = c.X + dx * s;
                    let bar = D2D_RECT_F { left: x - bw / 2.0, top: c.Y - 3.2 * s, right: x + bw / 2.0, bottom: c.Y + 3.2 * s };
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar, radiusX: bw / 2.0, radiusY: bw / 2.0 }, brush);
                }
            }
        }
    }

    /// Bandeja: losa de cristal con los primeros iconos en una rejilla de 2×2.
    fn draw_tray_tile(&mut self, dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32) {
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let s = self.scale_dpi * k;
        unsafe {
            brush.SetColor(&ink(0.12));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 9.0 * s, radiusY: 9.0 * s }, brush);
        }
        let icons: Vec<TrayIcon> = self.tray.iter().take(4).cloned().collect();
        let w = r.right - r.left;
        let (cells, sz): (Vec<(f32, f32)>, f32) = if icons.len() == 1 {
            (vec![(0.5, 0.5)], w * 0.56)
        } else {
            (vec![(0.29, 0.29), (0.71, 0.29), (0.29, 0.71), (0.71, 0.71)], w * 0.34)
        };
        for (ic, (fx, fy)) in icons.iter().zip(cells) {
            if let Some(b) = self.tray_bitmap(&rt, ic) {
                let cx = r.left + w * fx;
                let cy = r.top + (r.bottom - r.top) * fy;
                let rr = D2D_RECT_F { left: cx - sz / 2.0, top: cy - sz / 2.0, right: cx + sz / 2.0, bottom: cy + sz / 2.0 };
                unsafe { dc.DrawBitmap(&b, Some(&rr), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) };
            }
        }
    }

    fn hover_fill(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, h: Hit, r: D2D_RECT_F, radius: f32) {
        if self.panel_hover == Some(h) {
            unsafe {
                brush.SetColor(&ink(0.12));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius, radiusY: radius }, brush);
            }
        }
    }

    fn draw_media_panel(&mut self) {
        let (pw, ph) = self.panel.glass.size();
        let Ok(dc) = self.panel.glass.begin() else { return };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let s = self.scale_dpi;
        let fg = ink(1.0);
        let muted = ink(0.58);
        let m = self.media.clone().unwrap_or_default();
        let (l, r) = (PANEL_PAD * s, pw as f32 - PANEL_PAD * s);
        unsafe {
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            gfx::liquid_glass(&rt, pw as f32, ph as f32, PANEL_RADIUS * s, s);
            let Ok(brush) = rt.CreateSolidColorBrush(&fg, None) else { return };
            let top = PANEL_PAD * s;
            let art = 88.0 * s;
            let art_r = D2D_RECT_F { left: l, top, right: l + art, bottom: top + art };
            match self.media_bitmap(&rt) {
                Some(b) => fill_image(&dc, &b, art_r, 12.0 * s, 1.0),
                None => {
                    brush.SetColor(&hex(0xE8825A, 0.9));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: art_r, radiusX: 12.0 * s, radiusY: 12.0 * s }, &brush);
                    brush.SetColor(&fg);
                    self.glyph(&rt, &brush, '\u{EC4F}', art_r, 34.0 * s);
                }
            }
            self.hits.push((art_r, Hit::MediaOpen));
            // Textos a la derecha de la carátula.
            let tx = l + art + 14.0 * s;
            let line = |y: f32, h: f32| D2D_RECT_F { left: tx, top: top + y * s, right: r, bottom: top + (y + h) * s };
            let app = m.source_name();
            brush.SetColor(&hex(0x5FD68A, 1.0));
            let state = if m.playing { format!("Sonando en {app}") } else { format!("En pausa · {app}") };
            if let Some(f) = self.text.line(11.0 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING) {
                if !m.playing {
                    brush.SetColor(&muted);
                }
                self.text.draw(&rt, &f, &state, line(6.0, 16.0), &brush);
            }
            brush.SetColor(&fg);
            if let Some(f) = self.text.line(16.0 * s, 700, DWRITE_TEXT_ALIGNMENT_LEADING) {
                self.text.draw_tal_cual(&rt, &f, &m.title, line(26.0, 24.0), &brush);
            }
            brush.SetColor(&muted);
            if let Some(f) = self.text.line(13.0 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
                self.text.draw_tal_cual(&rt, &f, &m.artist, line(50.0, 18.0), &brush);
                if !m.album.is_empty() && m.album != m.title {
                    self.text.draw_tal_cual(&rt, &f, &m.album, line(68.0, 18.0), &brush);
                }
            }

            // Progreso
            let py = top + art + 18.0 * s;
            let track = D2D_RECT_F { left: l, top: py, right: r, bottom: py + 4.0 * s };
            brush.SetColor(&ink(0.14));
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: 2.0 * s, radiusY: 2.0 * s }, &brush);
            let pos = m.position_now();
            if m.duration > 0.0 {
                let frac = (pos / m.duration).clamp(0.0, 1.0) as f32;
                brush.SetColor(&fg);
                let fill = D2D_RECT_F { right: l + (r - l) * frac.max(0.01), ..track };
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: fill, radiusX: 2.0 * s, radiusY: 2.0 * s }, &brush);
                let times = D2D_RECT_F { left: l, top: py + 8.0 * s, right: r, bottom: py + 24.0 * s };
                self.label(&rt, &brush, &media::fmt_time(pos), times, 10.5, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                self.label(&rt, &brush, &format!("-{}", media::fmt_time(m.duration - pos)), times, 10.5, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
            }

            // Controles
            let cy = py + 52.0 * s;
            let cx = (l + r) / 2.0;
            let gap = 64.0 * s;
            let btn = |c: f32, rad: f32| D2D_RECT_F { left: c - rad, top: cy - rad, right: c + rad, bottom: cy + rad };
            for (h, c, rad) in [(Hit::MediaPrev, cx - gap, 20.0 * s), (Hit::MediaPlay, cx, 24.0 * s), (Hit::MediaNext, cx + gap, 20.0 * s)] {
                let br = btn(c, rad);
                self.hits.push((br, h));
                if h == Hit::MediaPlay {
                    brush.SetColor(&ink(if self.panel_hover == Some(h) { 1.0 } else { 0.92 }));
                    rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: c, Y: cy }, radiusX: rad, radiusY: rad }, &brush);
                } else {
                    self.hover_fill(&rt, &brush, h, br, rad);
                }
            }
            let u = s;
            // Play / pausa (oscuro sobre el círculo blanco)
            brush.SetColor(&paper(1.0));
            if m.playing {
                for dx in [-4.5f32, 4.5] {
                    let bar = D2D_RECT_F { left: cx + dx * u - 2.5 * u, top: cy - 8.0 * u, right: cx + dx * u + 2.5 * u, bottom: cy + 8.0 * u };
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar, radiusX: 1.5 * u, radiusY: 1.5 * u }, &brush);
                }
            } else {
                self.fill_poly(&rt, &brush, &[(cx - 5.5 * u, cy - 9.0 * u), (cx + 9.0 * u, cy), (cx - 5.5 * u, cy + 9.0 * u)]);
            }
            brush.SetColor(&fg);
            // Siguiente: ▶▶|
            let nx = cx + gap;
            self.fill_poly(&rt, &brush, &[(nx - 9.0 * u, cy - 7.0 * u), (nx + 1.0 * u, cy), (nx - 9.0 * u, cy + 7.0 * u)]);
            self.fill_poly(&rt, &brush, &[(nx - 1.0 * u, cy - 7.0 * u), (nx + 9.0 * u, cy), (nx - 1.0 * u, cy + 7.0 * u)]);
            // Anterior: |◀◀
            let px = cx - gap;
            self.fill_poly(&rt, &brush, &[(px + 9.0 * u, cy - 7.0 * u), (px - 1.0 * u, cy), (px + 9.0 * u, cy + 7.0 * u)]);
            self.fill_poly(&rt, &brush, &[(px + 1.0 * u, cy - 7.0 * u), (px - 9.0 * u, cy), (px + 1.0 * u, cy + 7.0 * u)]);
        }
    }

    /// Alto del centro de control (lógicos).
    fn control_height(&self) -> f32 {
        let mut h = PANEL_PAD + 30.0 + CC_TOP + CC_GAP + 56.0 + CC_GAP;
        if self.control.brightness.is_some() {
            h += 64.0 + CC_GAP;
        }
        h += 64.0;
        if self.devices.len() > 1 {
            h += 6.0 + self.devices.len() as f32 * 30.0;
        }
        h += CC_GAP;
        let rows = self.tray.len().div_ceil(TRAY_COLS).max(1) as f32;
        h += 30.0 + rows * TRAY_CELL + 24.0;
        h + PANEL_PAD
    }

    /// Centro de control: tarjetas de Wi-Fi, Bluetooth, música, accesos, brillo, sonido y bandeja.
    fn draw_tray_panel(&mut self) {
        let (pw, ph) = self.panel.glass.size();
        let Ok(dc) = self.panel.glass.begin() else { return };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let s = self.scale_dpi;
        let fg = ink(1.0);
        let muted = ink(0.58);
        let blue = gfx::acento(1.0);
        let (l, r) = (PANEL_PAD * s, pw as f32 - PANEL_PAD * s);
        let gap = CC_GAP * s;
        let icons = self.tray.clone();
        let st = self.control.clone();
        unsafe {
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            gfx::liquid_glass(&rt, pw as f32, ph as f32, PANEL_RADIUS * s, s);
            let Ok(brush) = rt.CreateSolidColorBrush(&fg, None) else { return };
            let card = |rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, rc: D2D_RECT_F, hover: bool| {
                brush.SetColor(&ink(if hover { 0.15 } else { 0.08 }));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rc, radiusX: 14.0 * s, radiusY: 14.0 * s }, brush);
            };
            let mut y = PANEL_PAD * s;
            self.label(&rt, &brush, "Centro de control", D2D_RECT_F { left: l, top: y, right: r, bottom: y + 22.0 * s }, 15.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            // Configuración de liquid-shell
            let gr = D2D_RECT_F { left: r - 28.0 * s, top: y - 3.0 * s, right: r, bottom: y + 25.0 * s };
            self.hits.push((gr, Hit::OpenSettings));
            self.hover_fill(&rt, &brush, Hit::OpenSettings, gr, 14.0 * s);
            brush.SetColor(&fg);
            self.glyph(&rt, &brush, '\u{E713}', gr, 14.0 * s);
            y += 30.0 * s;

            // --- Wi-Fi y Bluetooth (izquierda) + Ahora suena (derecha) ---
            let half = (r - l - gap) / 2.0;
            let rh = (CC_TOP * s - gap) / 2.0;
            // Sin adaptador Wi-Fi: tarjeta de red (cable). Sin Bluetooth: Configuración.
            let first = if st.wifi.is_some() || !st.loaded {
                (Hit::Wifi, '\u{E701}', "Wi-Fi", st.wifi, if st.network_wifi { st.network.clone() } else { None })
            } else {
                let connected = st.network.is_some();
                (Hit::Network, '\u{E839}', "Red", Some(connected), Some(if connected { "Ethernet · conectado".to_string() } else { "Sin conexión".to_string() }))
            };
            let second = if st.bluetooth.is_some() || !st.loaded {
                (Hit::Bluetooth, '\u{E702}', "Bluetooth", st.bluetooth, None)
            } else {
                (Hit::Settings, '\u{E713}', "Configuración", Some(false), Some("Ajustes de Windows".to_string()))
            };
            let radios = [first, second];
            for (n, (h, g, name, state, net)) in radios.into_iter().enumerate() {
                let rc = D2D_RECT_F { left: l, top: y + n as f32 * (rh + gap), right: l + half, bottom: y + n as f32 * (rh + gap) + rh };
                self.hits.push((rc, h));
                card(&rt, &brush, rc, self.panel_hover == Some(h));
                let on = state == Some(true);
                let c = Vector2 { X: rc.left + 26.0 * s, Y: (rc.top + rc.bottom) / 2.0 };
                brush.SetColor(&if on { blue } else { ink(0.16) });
                rt.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: 16.0 * s, radiusY: 16.0 * s }, &brush);
                brush.SetColor(&fg);
                self.glyph(&rt, &brush, g, D2D_RECT_F { left: c.X - 16.0 * s, top: c.Y - 16.0 * s, right: c.X + 16.0 * s, bottom: c.Y + 16.0 * s }, 14.0 * s);
                let tx = rc.left + 50.0 * s;
                self.label(&rt, &brush, name, D2D_RECT_F { left: tx, top: c.Y - 17.0 * s, right: rc.right - 8.0 * s, bottom: c.Y + 1.0 * s }, 12.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                let sub = match (state, net) {
                    (None, _) if !st.loaded => "…".to_string(),
                    (None, _) => "No disponible".to_string(),
                    (Some(false), Some(n)) if h == Hit::Settings => n,
                    (Some(false), _) => "Desactivado".to_string(),
                    (Some(true), Some(n)) => n,
                    (Some(true), None) => "Activado".to_string(),
                };
                if let Some(f) = self.text.line(11.0 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
                    brush.SetColor(&muted);
                    self.text.draw(&rt, &f, &sub, D2D_RECT_F { left: tx, top: c.Y, right: rc.right - 8.0 * s, bottom: c.Y + 16.0 * s }, &brush);
                }
            }
            // Ahora suena
            let mc = D2D_RECT_F { left: l + half + gap, top: y, right: r, bottom: y + CC_TOP * s };
            card(&rt, &brush, mc, false);
            match self.media.clone() {
                Some(m) => {
                    let art = 40.0 * s;
                    let ar = D2D_RECT_F { left: mc.left + 12.0 * s, top: mc.top + 12.0 * s, right: mc.left + 12.0 * s + art, bottom: mc.top + 12.0 * s + art };
                    match self.media_bitmap(&rt) {
                        Some(b) => fill_image(&dc, &b, ar, 9.0 * s, 1.0),
                        None => {
                            brush.SetColor(&hex(0xE8825A, 1.0));
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ar, radiusX: 9.0 * s, radiusY: 9.0 * s }, &brush);
                        }
                    }
                    self.hits.push((ar, Hit::MediaOpen));
                    let tr = D2D_RECT_F { left: mc.left + 12.0 * s, top: ar.bottom + 6.0 * s, right: mc.right - 10.0 * s, bottom: ar.bottom + 22.0 * s };
                    if let Some(f) = self.text.line(12.0 * s, 700, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        brush.SetColor(&fg);
                        self.text.draw_tal_cual(&rt, &f, &m.title, tr, &brush);
                    }
                    if let Some(f) = self.text.line(11.0 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        brush.SetColor(&muted);
                        self.text.draw_tal_cual(&rt, &f, &m.artist, D2D_RECT_F { top: tr.bottom - 2.0 * s, bottom: tr.bottom + 14.0 * s, ..tr }, &brush);
                    }
                    let cy = mc.bottom - 18.0 * s;
                    let cx = (mc.left + mc.right) / 2.0;
                    for (h, dx, g, sz) in [(Hit::MediaPrev, -38.0, '\u{E892}', 12.0), (Hit::MediaPlay, 0.0, if m.playing { '\u{E769}' } else { '\u{E768}' }, 15.0), (Hit::MediaNext, 38.0, '\u{E893}', 12.0)] {
                        let br = D2D_RECT_F { left: cx + dx * s - 15.0 * s, top: cy - 14.0 * s, right: cx + dx * s + 15.0 * s, bottom: cy + 14.0 * s };
                        self.hits.push((br, h));
                        if self.panel_hover == Some(h) {
                            brush.SetColor(&ink(0.14));
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: br, radiusX: 14.0 * s, radiusY: 14.0 * s }, &brush);
                        }
                        brush.SetColor(&fg);
                        self.glyph(&rt, &brush, g, br, sz * s);
                    }
                }
                None => {
                    brush.SetColor(&muted);
                    self.glyph(&rt, &brush, '\u{EC4F}', D2D_RECT_F { bottom: mc.top + 70.0 * s, ..mc }, 26.0 * s);
                    self.label(&rt, &brush, "Nada sonando", D2D_RECT_F { top: mc.top + 72.0 * s, bottom: mc.top + 92.0 * s, ..mc }, 12.0, 600, DWRITE_TEXT_ALIGNMENT_CENTER, muted);
                }
            }
            y += CC_TOP * s + gap;

            // --- Accesos: modo oscuro, captura, notificaciones ---
            let sq = 56.0 * s;
            let buttons = [
                (Hit::DarkMode, '\u{E793}', st.dark, l, l + sq),
                (Hit::CaptureShot, '\u{E722}', false, l + sq + gap, l + 2.0 * sq + gap),
            ];
            for (h, g, on, x0, x1) in buttons {
                let rc = D2D_RECT_F { left: x0, top: y, right: x1, bottom: y + sq };
                self.hits.push((rc, h));
                if on {
                    brush.SetColor(&ink(0.92));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rc, radiusX: 28.0 * s, radiusY: 28.0 * s }, &brush);
                    brush.SetColor(&paper(1.0));
                } else {
                    brush.SetColor(&ink(if self.panel_hover == Some(h) { 0.18 } else { 0.10 }));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rc, radiusX: 28.0 * s, radiusY: 28.0 * s }, &brush);
                    brush.SetColor(&fg);
                }
                self.glyph(&rt, &brush, g, rc, 17.0 * s);
            }
            let nr = D2D_RECT_F { left: l + 2.0 * (sq + gap), top: y, right: r, bottom: y + sq };
            self.hits.push((nr, Hit::Notifications));
            card(&rt, &brush, nr, self.panel_hover == Some(Hit::Notifications));
            brush.SetColor(&fg);
            self.glyph(&rt, &brush, '\u{EA8F}', D2D_RECT_F { left: nr.left + 10.0 * s, right: nr.left + 40.0 * s, ..nr }, 15.0 * s);
            self.label(&rt, &brush, "Notificaciones", D2D_RECT_F { left: nr.left + 42.0 * s, right: nr.right - 8.0 * s, ..nr }, 12.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            y += sq + gap;

            // --- Deslizador dentro de una tarjeta ---
            let slider = |this: &mut Dock, y: f32, title: &str, val: f32, dim: bool, bar: Hit, left_g: (Hit, char), right_g: char| {
                let rc = D2D_RECT_F { left: l, top: y, right: r, bottom: y + 64.0 * s };
                card(&rt, &brush, rc, false);
                this.label(&rt, &brush, title, D2D_RECT_F { left: rc.left + 14.0 * s, top: rc.top + 8.0 * s, right: rc.right - 14.0 * s, bottom: rc.top + 26.0 * s }, 12.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                let pct = format!("{:.0} %", val * 100.0);
                this.label(&rt, &brush, &pct, D2D_RECT_F { left: rc.left + 14.0 * s, top: rc.top + 8.0 * s, right: rc.right - 14.0 * s, bottom: rc.top + 26.0 * s }, 11.5, 600, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
                let cy = rc.top + 44.0 * s;
                let gl = D2D_RECT_F { left: rc.left + 6.0 * s, top: cy - 12.0 * s, right: rc.left + 32.0 * s, bottom: cy + 12.0 * s };
                // El icono izquierdo solo es pulsable si hace otra cosa (silenciar); si fuera la misma
                // zona que la barra, el clic se calcularía sobre el icono y no sobre la barra.
                if left_g.0 != bar {
                    this.hits.push((gl, left_g.0));
                }
                brush.SetColor(&fg);
                this.glyph(&rt, &brush, left_g.1, gl, 12.0 * s);
                this.glyph(&rt, &brush, right_g, D2D_RECT_F { left: rc.right - 32.0 * s, top: cy - 12.0 * s, right: rc.right - 6.0 * s, bottom: cy + 12.0 * s }, 14.0 * s);
                let (a, b) = (rc.left + 38.0 * s, rc.right - 38.0 * s);
                this.hits.push((D2D_RECT_F { left: a - 6.0 * s, top: cy - 14.0 * s, right: b + 6.0 * s, bottom: cy + 14.0 * s }, bar));
                let track = D2D_RECT_F { left: a, top: cy - 3.0 * s, right: b, bottom: cy + 3.0 * s };
                brush.SetColor(&ink(0.16));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: 3.0 * s, radiusY: 3.0 * s }, &brush);
                let fx = a + (b - a) * val.clamp(0.0, 1.0);
                brush.SetColor(&if dim { muted } else { fg });
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { right: fx.max(a + 6.0 * s), ..track }, radiusX: 3.0 * s, radiusY: 3.0 * s }, &brush);
                brush.SetColor(&color(1.0, 1.0, 1.0, 1.0));
                rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: fx, Y: cy }, radiusX: 9.0 * s, radiusY: 9.0 * s }, &brush);
                brush.SetColor(&color(0.0, 0.0, 0.0, 0.18));
                rt.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { X: fx, Y: cy }, radiusX: 9.0 * s, radiusY: 9.0 * s }, &brush, 0.8 * s, None);
            };
            if let Some(b) = st.brightness {
                slider(self, y, "Pantalla", b as f32 / 100.0, false, Hit::BrightBar, (Hit::BrightBar, '\u{E706}'), '\u{E706}');
                y += 64.0 * s + gap;
            }
            let (vol, muted_on) = self.volume.unwrap_or((0.0, false));
            let g = if muted_on || vol <= 0.001 { '\u{E74F}' } else if vol < 0.34 { '\u{E993}' } else if vol < 0.67 { '\u{E994}' } else { '\u{E995}' };
            slider(self, y, "Sonido", vol, muted_on, Hit::VolBar, (Hit::VolMute, g), '\u{E995}');
            y += 64.0 * s;
            // Salidas de sonido (si hay más de una)
            if self.devices.len() > 1 {
                y += 6.0 * s;
                let devs: Vec<(String, bool)> = self.devices.iter().map(|d| (d.name.clone(), d.default)).collect();
                for (n, (name, def)) in devs.iter().enumerate() {
                    let row = D2D_RECT_F { left: l, top: y, right: r, bottom: y + 28.0 * s };
                    self.hits.push((row, Hit::Device(n)));
                    let hover = self.panel_hover == Some(Hit::Device(n));
                    if *def || hover {
                        brush.SetColor(&ink(if *def { 0.10 } else { 0.06 } + if hover { 0.06 } else { 0.0 }));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: row, radiusX: 9.0 * s, radiusY: 9.0 * s }, &brush);
                    }
                    let low = name.to_lowercase();
                    let g = if low.contains("auricular") || low.contains("headphone") || low.contains("headset") { '\u{E7F6}' } else if low.contains("hdmi") || low.contains("display") || low.contains("monitor") { '\u{E7F4}' } else { '\u{E7F5}' };
                    brush.SetColor(&if *def { blue } else { fg });
                    self.glyph(&rt, &brush, g, D2D_RECT_F { left: row.left + 8.0 * s, right: row.left + 30.0 * s, ..row }, 13.0 * s);
                    if let Some(f) = self.text.line(12.0 * s, if *def { 600 } else { 500 }, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        brush.SetColor(&fg);
                        self.text.draw(&rt, &f, name, D2D_RECT_F { left: row.left + 36.0 * s, right: row.right - 8.0 * s, ..row }, &brush);
                    }
                    y += 30.0 * s;
                }
            }
            y += gap;

            // --- Bandeja ---
            let rows = icons.len().div_ceil(TRAY_COLS).max(1) as f32;
            let tc = D2D_RECT_F { left: l, top: y, right: r, bottom: y + (30.0 + rows * TRAY_CELL + 24.0 - 4.0) * s };
            card(&rt, &brush, tc, false);
            self.label(&rt, &brush, "Apps en segundo plano", D2D_RECT_F { left: tc.left + 14.0 * s, top: tc.top + 8.0 * s, right: tc.right - 14.0 * s, bottom: tc.top + 26.0 * s }, 12.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            let cell = TRAY_CELL * s;
            let gx = tc.left + ((tc.right - tc.left) - cell * TRAY_COLS as f32) / 2.0;
            let gy = tc.top + 30.0 * s;
            for (n, ic) in icons.iter().enumerate() {
                let (col, row) = (n % TRAY_COLS, n / TRAY_COLS);
                let cr = D2D_RECT_F { left: gx + col as f32 * cell + 3.0 * s, top: gy + row as f32 * cell + 3.0 * s, right: gx + (col + 1) as f32 * cell - 3.0 * s, bottom: gy + (row + 1) as f32 * cell - 3.0 * s };
                let saliendo = self.tray_saliendo.iter().find(|s| s.0 == ic.owner.0 as isize && s.1 == ic.uid).map(|s| s.2);
                if saliendo.is_none() {
                    self.hits.push((cr, Hit::Tray(n)));
                }
                if saliendo.is_none() && self.panel_hover == Some(Hit::Tray(n)) {
                    brush.SetColor(&ink(0.14));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: cr, radiusX: 10.0 * s, radiusY: 10.0 * s }, &brush);
                }
                if let Some(b) = self.tray_bitmap(&rt, ic) {
                    let c = ((cr.left + cr.right) / 2.0, (cr.top + cr.bottom) / 2.0);
                    // Saliendo: se encoge hasta la mitad y se desvanece.
                    let p = saliendo.map(ease_out).unwrap_or(0.0);
                    let hh = 10.0 * s * (1.0 - 0.5 * p);
                    let r = D2D_RECT_F { left: c.0 - hh, top: c.1 - hh, right: c.0 + hh, bottom: c.1 + hh };
                    let ir = if saliendo.is_some() { r } else { snap(r) };
                    dc.DrawBitmap(&b, Some(&ir), 1.0 - p, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                }
            }
            if icons.is_empty() {
                self.label(&rt, &brush, "Ninguna app en segundo plano", D2D_RECT_F { left: tc.left + 14.0 * s, top: gy, right: tc.right, bottom: gy + cell }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            }
            let tip = match self.panel_hover {
                Some(Hit::Tray(n)) => icons.get(n).map(|i| i.tip.lines().next().unwrap_or("").to_string()).unwrap_or_default(),
                _ => "Clic: abrir  ·  clic derecho: opciones".to_string(),
            };
            if let Some(f) = self.text.line(11.0 * s, 500, DWRITE_TEXT_ALIGNMENT_CENTER) {
                brush.SetColor(&muted);
                self.text.draw(&rt, &f, &tip, D2D_RECT_F { left: tc.left + 8.0 * s, top: tc.bottom - 24.0 * s, right: tc.right - 8.0 * s, bottom: tc.bottom - 6.0 * s }, &brush);
            }
        }
    }

    /// Ratón dentro del panel (reenviado por la ventana del panel).
    pub fn panel_mouse(&mut self, msg: u32, x: i32, y: i32) {
        use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP};
        let (fx, fy) = (x as f32, y as f32);
        let hit = self.hits.iter().rev().find(|(r, _)| contains(r, fx, fy)).map(|(_, h)| *h);
        match msg {
            WM_MOUSEMOVE => {
                if self.inicio_arrastrar(fx) {
                    return;
                }
                if self.vol_drag {
                    self.set_volume_at(fx);
                    return;
                }
                if self.bright_drag {
                    self.set_brightness_at(fx, false);
                    return;
                }
                if hit != self.panel_hover {
                    self.panel_hover = hit;
                    crate::panel::sobre_texto(hit == Some(Hit::Ini(inicio::Zona::Campo)));
                    if let Some(Hit::Ini(z)) = hit {
                        self.inicio_encima(z);
                    }
                    self.draw_panel();
                }
            }
            0x02A3 => {
                if !self.panel.visible() {
                    self.inicio_cerrado();
                }
                if self.panel_hover.take().is_some() && self.panel.visible() {
                    self.draw_panel();
                }
            }
            WM_LBUTTONDOWN => {
                self.inicio_apretar(hit, fx, false);
                if hit == Some(Hit::VolBar) {
                    self.vol_drag = true;
                    self.set_volume_at(fx);
                }
                if hit == Some(Hit::BrightBar) {
                    self.bright_drag = true;
                    self.set_brightness_at(fx, false);
                }
            }
            WM_LBUTTONUP => {
                if std::mem::take(&mut self.vol_drag) {
                    return;
                }
                if std::mem::take(&mut self.bright_drag) {
                    self.set_brightness_at(fx, true);
                    return;
                }
                if !self.inicio_soltar(hit) {
                    return;
                }
                if let Some(h) = hit {
                    self.panel_action(h, false, false);
                }
            }
            WM_RBUTTONUP => {
                if let Some(Hit::Ini(z)) = hit {
                    self.inicio_menu(z, x, y);
                }
                if let Some(h @ Hit::Tray(_)) = hit {
                    self.panel_action(h, true, false);
                }
            }
            WM_LBUTTONDBLCLK => {
                self.inicio_apretar(hit, fx, true);
                if let Some(h @ Hit::Tray(_)) = hit {
                    self.panel_action(h, false, true);
                }
            }
            _ => {}
        }
    }

    /// Brillo según la X del ratón. DDC/CI es lento: como mucho una orden cada 150 ms, y la
    /// última al soltar.
    fn set_brightness_at(&mut self, fx: f32, last: bool) {
        // La zona más ancha de la barra (por si hubiera varias).
        let Some((r, _)) = self
            .hits
            .iter()
            .filter(|(_, h)| *h == Hit::BrightBar)
            .max_by(|a, b| (a.0.right - a.0.left).total_cmp(&(b.0.right - b.0.left)))
            .copied()
        else {
            return;
        };
        let s = self.scale_dpi;
        let (a, b) = (r.left + 6.0 * s, r.right - 6.0 * s);
        let v = (((fx - a) / (b - a)).clamp(0.0, 1.0) * 100.0).round() as u32;
        self.control.brightness = Some(v);
        if let Ok(mut g) = self.control_shared.lock() {
            g.brightness = Some(v);
        }
        if last || self.bright_sent.elapsed().as_millis() > 150 {
            self.bright_sent = Instant::now();
            crate::control::set_brightness(v);
        }
        self.draw_panel();
    }

    pub fn control_updated(&mut self) {
        self.control = self.control_shared.lock().map(|g| g.clone()).unwrap_or_default();
        if self.panel.visible() && self.panel_kind == Some(PanelKind::Tray) {
            self.resize_panel();
            self.draw_panel();
        }
    }

    fn set_volume_at(&mut self, fx: f32) {
        let Some((r, _)) = self.hits.iter().find(|(_, h)| *h == Hit::VolBar) else { return };
        let s = self.scale_dpi;
        let (a, b) = (r.left + 6.0 * s, r.right - 6.0 * s);
        let v = ((fx - a) / (b - a)).clamp(0.0, 1.0);
        crate::audio::set(v);
        self.volume = Some((v, false));
        self.draw_panel();
    }

    fn panel_action(&mut self, h: Hit, right: bool, double: bool) {
        match h {
            Hit::MediaPlay => media::command(media::Cmd::PlayPause),
            Hit::MediaNext => media::command(media::Cmd::Next),
            Hit::MediaPrev => media::command(media::Cmd::Prev),
            Hit::MediaOpen => {
                self.panel.hide();
                self.open_media_app();
            }
            Hit::Tray(n) => {
                let Some(icon) = self.tray.get(n).cloned() else { return };
                let Some((r, _)) = self.hits.iter().find(|(_, x)| *x == h).copied() else { return };
                let mut pr = RECT::default();
                unsafe {
                    let _ = GetWindowRect(self.panel.hwnd, &mut pr);
                }
                let sx = pr.left + ((r.left + r.right) / 2.0) as i32;
                let sy = pr.top + ((r.top + r.bottom) / 2.0) as i32;
                let mut pid = 0u32;
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(icon.owner, Some(&mut pid));
                }
                // Solo con clic derecho (menú); con clic izquierdo se abre la app y el panel debe cerrarse.
                crate::panel::keep_for_pid(if right { pid } else { 0 });
                tray::click(&icon, right, double, sx, sy);
            }
            Hit::VolMute => {
                crate::audio::toggle_mute();
                self.volume = crate::audio::get();
                self.draw_panel();
            }
            Hit::VolBar | Hit::BrightBar => {}
            Hit::Ini(z) => self.inicio_pulsar(z),
            Hit::Cal(z) => self.calendario_pulsar(z),
            Hit::Wifi | Hit::Bluetooth => {
                let wifi = h == Hit::Wifi;
                let cur = if wifi { self.control.wifi } else { self.control.bluetooth };
                if let Some(on) = cur {
                    // Se muestra el cambio al momento; el hilo confirma el estado real.
                    if wifi {
                        self.control.wifi = Some(!on);
                    } else {
                        self.control.bluetooth = Some(!on);
                    }
                    crate::control::set_radio(wifi, !on, self.hwnd, self.control_shared.clone());
                    self.draw_panel();
                }
            }
            Hit::Network => {
                self.panel.hide();
                apps::launch("ms-settings:network");
            }
            Hit::Settings => {
                self.panel.hide();
                apps::launch("ms-settings:");
            }
            Hit::DarkMode => {
                crate::control::toggle_dark(&self.control_shared);
                self.control.dark = !self.control.dark;
                self.draw_panel();
            }
            Hit::CaptureShot => {
                self.panel.hide();
                apps::hotkey(&[VK_LWIN, windows::Win32::UI::Input::KeyboardAndMouse::VK_LSHIFT, windows::Win32::UI::Input::KeyboardAndMouse::VK_S]);
            }
            Hit::Day(i) => {
                // "Toda la semana" pulsado otra vez: vuelve al día en curso.
                let i = if i == 7 && self.sel_day == 7 { self.dia_actual() } else { i };
                if i != self.sel_day {
                    self.sel_day = i;
                    self.detail_anim = 0.0;
                    self.panel_anim_start();
                }
                self.draw_panel();
            }
            Hit::Session(_) | Hit::ProdOpenClaude => {
                self.panel.hide();
                self.focus_claude_app();
            }
            Hit::ProdDetail => {
                if let Some(i) = self.items.iter().position(|it| it.kind == Kind::Claude && it.acct.is_none()) {
                    self.panel.hide();
                    self.panel_kind = Some(PanelKind::Claude);
                    self.open_panel(PanelKind::Claude, i);
                }
            }
            Hit::Device(n) => {
                if let Some(d) = self.devices.get(n) {
                    crate::audio::set_output(&d.id);
                }
                self.devices = crate::audio::outputs();
                self.volume = crate::audio::get();
                self.draw_panel();
            }
            Hit::Opt(_) | Hit::Seg(..) | Hit::OrdenarWidgets | Hit::Acento(_) | Hit::AccLogin | Hit::AccLogout | Hit::AcctColor(_) | Hit::AcctLogin(_) | Hit::AcctRename(_) | Hit::AddClaude | Hit::AddCodex | Hit::Actualizar => self.settings_action(h),
            Hit::OpenSettings => {
                let i = self.items.iter().position(|it| it.kind == Kind::Tray).unwrap_or(usize::MAX);
                self.open_settings(i);
            }
            Hit::QuickSettings => {
                self.panel.hide();
                apps::hotkey(&[VK_LWIN, VK_A]);
            }
            Hit::Notifications => {
                self.panel.hide();
                apps::hotkey(&[VK_LWIN, VK_N]);
            }
        }
    }

    /// Trae al frente la app que está sonando (o la abre).
    fn open_media_app(&mut self) {
        let Some(src) = self.media.as_ref().map(|m| m.source.to_lowercase()) else { return };
        let stem = src.trim_end_matches(".exe").to_string();
        for it in &self.items {
            let hit = match &it.key {
                Some(AppKey::Aumid(a)) => a.to_lowercase() == src,
                Some(AppKey::Exe(e)) => std::path::Path::new(e).file_stem().is_some_and(|f| f.to_string_lossy().to_lowercase() == stem),
                None => false,
            };
            if hit {
                if let Some(h) = apps::mas_reciente(&it.windows) {
                    apps::focus(h);
                    return;
                }
            }
        }
        if !src.ends_with(".exe") {
            apps::launch(&format!("shell:AppsFolder\\{}", self.media.as_ref().map(|m| m.source.clone()).unwrap_or_default()));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Productividad: Claude Code y lo que te necesita
// ---------------------------------------------------------------------------------------------

const PROD_W: f32 = 344.0;

impl Dock {
    fn prod_lists(&self) -> (Vec<usize>, Vec<usize>) {
        let need: Vec<usize> = (0..self.activity.sessions.len()).filter(|&i| {
            let s = &self.activity.sessions[i];
            s.waiting || s.done
        }).collect();
        let work: Vec<usize> = (0..self.activity.sessions.len()).filter(|&i| self.activity.sessions[i].working).collect();
        (need, work)
    }

    fn prod_height(&self) -> f32 {
        let (need, work) = self.prod_lists();
        let mut h = PANEL_PAD + 28.0 + 2.0 * 40.0 + 10.0;
        h += 22.0 + need.len().max(1) as f32 * 40.0 + 8.0;
        if !work.is_empty() {
            h += 22.0 + work.len() as f32 * 40.0 + 8.0;
        }
        h + 40.0 + PANEL_PAD
    }

    fn focus_claude_app(&mut self) {
        for it in &self.items {
            let is_claude = match &it.key {
                Some(AppKey::Exe(e)) => e.ends_with("\\claude.exe"),
                Some(AppKey::Aumid(a)) => a.to_lowercase().contains("claude"),
                None => false,
            };
            if is_claude {
                if let Some(h) = apps::mas_reciente(&it.windows) {
                    apps::focus(h);
                    return;
                }
            }
        }
        apps::launch("claude:");
    }

    fn draw_prod_panel(&mut self) {
        let (pw, ph) = self.panel.glass.size();
        let Ok(dc) = self.panel.glass.begin() else { return };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let s = self.scale_dpi;
        let fg = ink(1.0);
        let muted = ink(0.58);
        let (l, r) = (PANEL_PAD * s, pw as f32 - PANEL_PAD * s);
        let usage = self.claude.clone().unwrap_or_default();
        let (need, work) = self.prod_lists();
        let sessions = self.activity.sessions.clone();
        // Al abrir el panel, lo terminado cuenta como visto (la insignia se apaga).
        for x in &sessions {
            if x.done && !self.seen.iter().any(|(id, t)| *id == x.id && *t == x.modified) {
                self.seen.push((x.id.clone(), x.modified));
            }
        }
        self.seen.retain(|(id, _)| sessions.iter().any(|x| x.id == *id));
        self.invalidate();
        unsafe {
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            gfx::liquid_glass(&rt, pw as f32, ph as f32, PANEL_RADIUS * s, s);
            let Ok(brush) = rt.CreateSolidColorBrush(&fg, None) else { return };
            let mut y = PANEL_PAD * s;
            let row = |y: f32, h: f32| D2D_RECT_F { left: l, top: y, right: r, bottom: y + h * s };
            self.label(&rt, &brush, "Productividad", row(y, 22.0), 16.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            let plan = usage.plan.clone().map(|p| format!("Claude {p}")).unwrap_or_else(|| "Claude".into());
            self.label(&rt, &brush, &plan, row(y, 22.0), 11.5, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
            y += 28.0 * s;

            // Límites con barras de color
            for (name, lim) in [("Sesión 5 h", &usage.session), ("Semana", &usage.week)] {
                let pct = lim.as_ref().map(|l| l.pct).unwrap_or(0);
                let c = level_color(pct as f32);
                let txt = lim.as_ref().map(|l| format!("{name}  {} %", l.pct)).unwrap_or_else(|| format!("{name}  --"));
                self.label(&rt, &brush, &txt, row(y, 18.0), 12.5, 600, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
                if let Some(l) = lim {
                    self.label(&rt, &brush, &format!("reinicia {}", l.resets), row(y, 18.0), 11.0, 500, DWRITE_TEXT_ALIGNMENT_TRAILING, muted);
                }
                let track = D2D_RECT_F { left: l, top: y + 22.0 * s, right: r, bottom: y + 28.0 * s };
                brush.SetColor(&ink(0.12));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: track, radiusX: 3.0 * s, radiusY: 3.0 * s }, &brush);
                brush.SetColor(&c);
                let w = (r - l) * pct.min(100) as f32 / 100.0;
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: D2D_RECT_F { right: l + w.max(6.0 * s), ..track }, radiusX: 3.0 * s, radiusY: 3.0 * s }, &brush);
                y += 40.0 * s;
            }
            y += 10.0 * s;

            // Te necesitan / trabajando
            let section = |this: &mut Dock, y: &mut f32, title: &str, idx: &[usize], empty: &str| {
                this.label(&rt, &brush, title, D2D_RECT_F { left: l, top: *y, right: r, bottom: *y + 16.0 * s }, 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                *y += 22.0 * s;
                if idx.is_empty() {
                    this.label(&rt, &brush, empty, D2D_RECT_F { left: l, top: *y, right: r, bottom: *y + 34.0 * s }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                    *y += 40.0 * s;
                }
                for &i in idx {
                    let x = &sessions[i];
                    let card = D2D_RECT_F { left: l - 6.0 * s, top: *y, right: r + 6.0 * s, bottom: *y + 36.0 * s };
                    this.hits.push((card, Hit::Session(i)));
                    let hover = this.panel_hover == Some(Hit::Session(i));
                    brush.SetColor(&ink(if hover { 0.14 } else { 0.06 }));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: card, radiusX: 10.0 * s, radiusY: 10.0 * s }, &brush);
                    let (accent, g, state) = if x.waiting {
                        (0xFF6B6B, '\u{E72E}', "espera tu permiso".to_string())
                    } else if x.done {
                        let mins = x.modified.elapsed().unwrap_or_default().as_secs() / 60;
                        let when = if mins == 0 { "ahora".to_string() } else { format!("hace {mins} min") };
                        (0xFF9F0A, '\u{E8BD}', format!("te toca responder · {when}"))
                    } else {
                        let secs = this.island_working_secs(&x.id);
                        (0xE8825A, '\u{E895}', format!("trabajando · {}:{:02}", secs / 60, secs % 60))
                    };
                    brush.SetColor(&hex(accent, 1.0));
                    this.glyph(&rt, &brush, g, D2D_RECT_F { left: card.left + 8.0 * s, right: card.left + 30.0 * s, ..card }, 14.0 * s);
                    let title = if x.title.is_empty() { x.project.clone() } else { x.title.clone() };
                    if let Some(f) = this.text.line(12.5 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        brush.SetColor(&fg);
                        this.text.draw(&rt, &f, &title, D2D_RECT_F { left: card.left + 36.0 * s, top: card.top + 3.0 * s, right: card.right - 8.0 * s, bottom: card.top + 19.0 * s }, &brush);
                    }
                    if let Some(f) = this.text.line(11.0 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
                        brush.SetColor(&hex(accent, 1.0));
                        let quien = if x.codex { "Codex · " } else { "" };
                        let sub = if x.project.is_empty() { format!("{quien}{state}") } else { format!("{quien}{} · {state}", x.project) };
                        this.text.draw(&rt, &f, &sub, D2D_RECT_F { left: card.left + 36.0 * s, top: card.top + 18.0 * s, right: card.right - 8.0 * s, bottom: card.bottom - 3.0 * s }, &brush);
                    }
                    *y += 40.0 * s;
                }
                *y += 8.0 * s;
            };
            section(self, &mut y, "Te necesitan", &need, "Nada pendiente: ninguna sesión espera por ti");
            if !work.is_empty() {
                section(self, &mut y, "Trabajando", &work, "");
            }

            // Botones
            let bw = (r - l - 8.0 * s) / 2.0;
            for (n, (h, g, txt)) in [(Hit::ProdDetail, '\u{E9D2}', "Uso detallado"), (Hit::ProdOpenClaude, '\u{E8A7}', "Abrir Claude")].into_iter().enumerate() {
                let x0 = l + n as f32 * (bw + 8.0 * s);
                let br = D2D_RECT_F { left: x0, top: y, right: x0 + bw, bottom: y + 32.0 * s };
                self.hits.push((br, h));
                brush.SetColor(&ink(if self.panel_hover == Some(h) { 0.16 } else { 0.08 }));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: br, radiusX: 10.0 * s, radiusY: 10.0 * s }, &brush);
                brush.SetColor(&fg);
                self.glyph(&rt, &brush, g, D2D_RECT_F { left: x0 + 8.0 * s, right: x0 + 30.0 * s, ..br }, 13.0 * s);
                self.label(&rt, &brush, txt, D2D_RECT_F { left: x0 + 30.0 * s, right: x0 + bw - 6.0 * s, ..br }, 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Menú del clic derecho
// ---------------------------------------------------------------------------------------------

const CMD_NEW: usize = 1;
const CMD_PIN: usize = 2;
const CMD_UNPIN: usize = 3;
const CMD_CLOSE: usize = 4;
/// Clic en la cabecera del menú: lo mismo que «Ventana nueva».
const CMD_NEW_APP: usize = 5;
const CMD_WIN: usize = 10; // + índice de ventana
const CMD_CLAUDE_PANEL: usize = 50;
const CMD_CLAUDE_WEB: usize = 51;
const CMD_TASKMGR: usize = 52;
const CMD_CALENDAR: usize = 53;
const CMD_CAL_PROPIO: usize = 55;
const CMD_SETTINGS_SOUND: usize = 54;
const CMD_MEDIA_PLAY: usize = 60;
const CMD_MEDIA_NEXT: usize = 61;
const CMD_MEDIA_PREV: usize = 62;
const CMD_MEDIA_OPEN: usize = 63;
const CMD_TRAY_PANEL: usize = 64;
const CMD_QUICK: usize = 65;
const CMD_SETTINGS: usize = 66;
const CMD_ESC_NUEVO: usize = 67;
const CMD_ESC_CERRAR: usize = 68;
const CMD_ESC_TODOS: usize = 69;
const CMD_ESC: usize = 70; // + índice de escritorio (hasta 20)
const CMD_JUMP: usize = 200; // + índice en la lista de accesos (hasta 40)
pub const CMD_QUIT: usize = 99;

impl Dock {
    pub fn context_menu(&mut self, x: i32) {
        self.tip.hide();
        crate::preview::hide();
        self.menu_x = x;
        let Some(i) = self.hit_test(x) else { return };
        if self.items[i].kind == Kind::Inicio {
            // Como en la barra de Windows: el menú de herramientas del sistema (Win+X).
            return apps::hotkey(&[VK_LWIN, VK_X]);
        }
        self.menu_target = Some(item_key(&self.items[i]));
        // Icono grande de la app para la fila que abre una ventana nueva.
        let icono = if self.items[i].kind == Kind::App { self.icons.get(&self.items[i].icon_source, 64) } else { None };
        let it = &self.items[i];
        let mut e: Vec<Entry> = Vec::new();
        let item = |id: usize, label: &str| {
            let glyph = match id {
                CMD_CLAUDE_PANEL => '\u{E9D2}',
                CMD_CLAUDE_WEB => '\u{E774}',
                CMD_TASKMGR => '\u{E9D9}',
                CMD_CALENDAR => '\u{E787}',
                CMD_MEDIA_PLAY => '\u{E768}',
                CMD_MEDIA_NEXT => '\u{E893}',
                CMD_MEDIA_PREV => '\u{E892}',
                CMD_MEDIA_OPEN => '\u{E8A7}',
                CMD_TRAY_PANEL => '\u{E71D}',
                CMD_ESC_NUEVO => '\u{E710}',
                CMD_ESC_CERRAR => '\u{E711}',
                CMD_ESC_TODOS => '\u{E7C4}',
                CMD_QUIT => '\u{E7E8}',
                _ => '\u{E713}',
            };
            Entry::Item { id, label: label.to_string(), check: false, danger: id == CMD_QUIT, glyph: Some(glyph) }
        };
        match it.kind {
            Kind::Inicio => return, // tiene el menú de Windows (arriba)
            Kind::App => {
                // Arriba la app y lo que se hace con ella; debajo, sus ventanas y sus listas.
                self.menu_windows = it.windows.clone();
                let abiertas = it.windows.len();
                let sub = match abiertas {
                    0 => "Sin abrir".to_string(),
                    1 => "1 ventana abierta".to_string(),
                    n => format!("{n} ventanas abiertas"),
                };
                e.push(Entry::App { id: CMD_NEW_APP, label: it.name.clone(), sub, icon: icono });
                let boton = |id: usize, label: &str, glyph: char, danger: bool| menu::Accion { id, label: label.to_string(), glyph, danger };
                let mut botones = vec![boton(CMD_NEW, if abiertas == 0 { "Abrir" } else { "Ventana nueva" }, '\u{E710}', false)];
                botones.push(if it.pinned.is_some() { boton(CMD_UNPIN, "Quitar", '\u{E77A}', false) } else { boton(CMD_PIN, "Fijar", '\u{E718}', false) });
                if abiertas > 0 {
                    botones.push(boton(CMD_CLOSE, if abiertas > 1 { "Cerrar todas" } else { "Cerrar" }, '\u{E711}', true));
                }
                e.push(Entry::Acciones(botones));
                if abiertas > 1 {
                    e.push(Entry::Section("Ventanas abiertas".into()));
                    for (k, h) in it.windows.iter().enumerate().take(8) {
                        e.push(Entry::Item { id: CMD_WIN + k, label: apps::window_title(*h), check: *h == self.foreground, danger: false, glyph: Some('\u{E7C4}') });
                    }
                }
                // Lista de accesos (como la barra de Windows): fijados y recientes de la app.
                let app = item_key(it);
                let aumid = match &it.key {
                    Some(AppKey::Aumid(a)) => Some(a.clone()),
                    _ => it.pinned.as_ref().and_then(|p| p.aumid.clone()),
                };
                let exe = match &it.key {
                    Some(AppKey::Exe(e)) => Some(e.clone()),
                    _ => it.pinned.as_ref().and_then(|p| p.target_exe.clone()),
                }
                .or_else(|| it.windows.first().and_then(|h| apps::describe_window(*h)).and_then(|w| w.exe));
                let secs = crate::jumplist::sections(&app, aumid.as_deref(), exe.as_deref(), 10);
                self.menu_app = app;
                self.menu_jumps.clear();
                for (title, items, pinned) in secs {
                    let tareas = title == crate::jumplist::TAREAS;
                    e.push(Entry::Section(title));
                    for j in items {
                        let low = format!("{} {}", j.file, j.args).to_lowercase();
                        let glyph = if tareas { '\u{E7C3}' } else if low.contains("http") { '\u{E774}' } else if low.contains("--folder-uri") || std::path::Path::new(&j.file).extension().is_none() { '\u{E8B7}' } else { '\u{E8A5}' };
                        e.push(Entry::Jump { id: CMD_JUMP + self.menu_jumps.len(), label: j.title.clone(), pinned, glyph });
                        self.menu_jumps.push(j);
                    }
                }
            }
            Kind::Claude if it.acct.is_some() => {
                // Otra cuenta: su nombre y su página (el uso detallado es solo de la principal).
                let id = it.acct.clone().unwrap_or_default();
                let nombre = self.cuentas.iter().find(|c| c.id == id).map(|c| c.nombre.clone()).unwrap_or(id);
                e.push(Entry::Header(nombre));
                e.push(item(CMD_CLAUDE_WEB, if es_codex(it.acct.as_deref()) { "Abrir uso en chatgpt.com" } else { "Abrir uso en claude.ai" }));
            }
            Kind::Claude => {
                e.push(Entry::Header("Claude".into()));
                e.push(item(CMD_CLAUDE_PANEL, "Ver uso detallado"));
                e.push(item(CMD_CLAUDE_WEB, "Abrir uso en claude.ai"));
            }
            Kind::System => {
                e.push(Entry::Header("Sistema".into()));
                e.push(item(CMD_TASKMGR, "Administrador de tareas"));
                e.push(item(CMD_SETTINGS_SOUND, "Configuración del sistema"));
            }
            Kind::Media => {
                let (title, playing, app) = match &self.media {
                    Some(m) => (m.title.clone(), m.playing, m.source_name()),
                    None => ("Música".into(), false, String::new()),
                };
                e.push(Entry::Header(title));
                e.push(item(CMD_MEDIA_PLAY, if playing { "Pausar" } else { "Reproducir" }));
                e.push(item(CMD_MEDIA_NEXT, "Siguiente"));
                e.push(item(CMD_MEDIA_PREV, "Anterior"));
                if !app.is_empty() {
                    e.push(Entry::Separator);
                    e.push(item(CMD_MEDIA_OPEN, &format!("Abrir {app}")));
                }
            }
            Kind::Escritorios => {
                e.push(Entry::Header("Escritorios".into()));
                for k in 0..self.escritorios.nombres.len().min(20) {
                    e.push(Entry::Item { id: CMD_ESC + k, label: self.escritorios.nombre(k), check: k == self.escritorios.actual, danger: false, glyph: Some('\u{E7F4}') });
                }
                e.push(Entry::Separator);
                e.push(item(CMD_ESC_TODOS, "Ver todos"));
                e.push(item(CMD_ESC_NUEVO, "Escritorio nuevo"));
                e.push(item(CMD_ESC_CERRAR, "Cerrar este escritorio"));
            }
            Kind::Tray => {
                e.push(Entry::Header("Bandeja del sistema".into()));
                e.push(item(CMD_TRAY_PANEL, "Ver iconos"));
                e.push(item(CMD_QUICK, "Wi-Fi, sonido y ajustes rápidos"));
            }
            Kind::Clock => {
                e.push(Entry::Header(self.clock.long_date.clone()));
                e.push(item(CMD_CALENDAR, "Calendario y notificaciones de Windows"));
                e.push(Entry::Item { id: CMD_CAL_PROPIO, label: "Al pulsar, el calendario de liquid-shell".into(), check: self.cfg.calendario, danger: false, glyph: Some('\u{E73E}') });
            }
            Kind::Actualizar => {
                e.push(Entry::Header("Versión nueva de liquid-shell".into()));
                e.push(item(CMD_SETTINGS, "Ver novedades"));
            }
        }
        if it.kind != Kind::App {
            e.push(Entry::Separator);
            e.push(item(CMD_SETTINGS, "Configuración de liquid-shell"));
            e.push(item(CMD_QUIT, "Salir de liquid-shell"));
        }
        let s = self.scale_dpi;
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        let fr = self.frame();
        let cx = wr.left + (fr.centers[i] * s).round() as i32;
        let bottom = wr.top + ((HEAD - 2.0) * s).round() as i32;
        let mon = self.monitor_rect();
        self.menu_pant = self.cur;
        crate::glasswin::animar(self.cfg.animaciones);
        menu::show(e, cx, bottom, s, mon.left, mon.right);
    }

    /// Ejecuta una opción del menú. Devuelve `true` si hay que salir de liquid-shell.
    pub fn menu_command(&mut self, id: usize) -> bool {
        if (inicio::CMD_INI..inicio::CMD_INI + 10).contains(&id) {
            self.inicio_orden(id);
            return false;
        }
        if (widgets::CMD_WIDGETS..widgets::CMD_WIDGETS + 10).contains(&id) {
            self.widgets_orden(id);
            return false;
        }
        // Lista de accesos: abrir, o fijar/quitar y volver a abrir el menú para verlo.
        if (CMD_JUMP..CMD_JUMP + 40).contains(&id) {
            if let Some(j) = self.menu_jumps.get(id - CMD_JUMP) {
                j.launch();
            }
            return false;
        }
        if (CMD_JUMP + menu::JUMP_PIN..CMD_JUMP + menu::JUMP_PIN + 40).contains(&id) {
            if let Some(j) = self.menu_jumps.get(id - CMD_JUMP - menu::JUMP_PIN).cloned() {
                crate::jumplist::toggle_pin(&self.menu_app, &j);
                let x = self.menu_x;
                self.context_menu(x);
            }
            return false;
        }
        // Las ventanas se guardaron al abrir el menú: sirven aunque el icono ya no esté.
        if (CMD_WIN..CMD_WIN + 8).contains(&id) {
            if let Some(h) = self.menu_windows.get(id - CMD_WIN) {
                apps::focus(*h);
            }
            return false;
        }
        if (CMD_ESC..CMD_ESC + 20).contains(&id) {
            crate::escritorios::ir(self.escritorios.actual, id - CMD_ESC);
            return false;
        }
        let clave = self.menu_target.take();
        let Some(i) = clave.and_then(|k| self.items.iter().position(|it| item_key(it) == k)) else { return id == CMD_QUIT };
        match id {
            CMD_QUIT => return true,
            CMD_CLAUDE_PANEL => self.open_panel(PanelKind::Claude, i),
            CMD_MEDIA_PLAY => media::command(media::Cmd::PlayPause),
            CMD_MEDIA_NEXT => media::command(media::Cmd::Next),
            CMD_MEDIA_PREV => media::command(media::Cmd::Prev),
            CMD_MEDIA_OPEN => self.open_media_app(),
            CMD_TRAY_PANEL => self.open_panel(PanelKind::Tray, i),
            CMD_ESC_NUEVO => crate::escritorios::nuevo(),
            CMD_ESC_CERRAR => crate::escritorios::cerrar(),
            CMD_ESC_TODOS => crate::escritorios::ver_todos(),
            CMD_QUICK => apps::hotkey(&[VK_LWIN, VK_A]),
            CMD_SETTINGS => self.open_settings(i),
            CMD_CLAUDE_WEB => apps::launch(url_uso(self.items[i].acct.as_deref())),
            CMD_TASKMGR => apps::launch("taskmgr.exe"),
            CMD_SETTINGS_SOUND => apps::launch("ms-settings:"),
            CMD_CAL_PROPIO => {
                self.cfg.calendario = !self.cfg.calendario;
                crate::config::save_ajustes(&self.cfg);
            }
            CMD_CALENDAR => apps::hotkey(&[VK_LWIN, VK_N]),
            CMD_NEW | CMD_NEW_APP => {
                self.otra_ventana(i);
            }
            CMD_CLOSE => self.menu_windows.iter().for_each(|h| apps::close(*h)),
            CMD_PIN => {
                let it = &self.items[i];
                let (aumid, exe) = match &it.key {
                    Some(AppKey::Aumid(a)) => (Some(a.clone()), None),
                    Some(AppKey::Exe(e)) => (None, Some(e.clone())),
                    None => (None, None),
                };
                self.pinned.push(Pinned {
                    name: it.name.clone(),
                    launch: it.icon_source.clone(),
                    icon_source: it.icon_source.clone(),
                    aumid,
                    target_exe: exe,
                });
                crate::config::save_pins(&self.pinned);
                self.rebuild_items();
            }
            CMD_UNPIN => {
                if let Some(p) = &self.items[i].pinned {
                    let launch = p.launch.clone();
                    self.pinned.retain(|x| x.launch != launch);
                    crate::config::save_pins(&self.pinned);
                    self.rebuild_items();
                }
            }
            _ => {}
        }
        false
    }
}

/// Lo que el dock espera a esconderse después de que el ratón salga de él.
const GRACIA: std::time::Duration = std::time::Duration::from_millis(600);
/// Sin moverse este rato, el ratón se da por quieto (ver `cada_borde`).
const RATON_QUIETO: std::time::Duration = std::time::Duration::from_secs(3);

/// ¿El ratón saca el dock o lo mantiene a la vista? Escondido, solo cuenta tocar el borde de abajo.
/// A la vista cuentan la cápsula con lo que crece al ampliarse y toda la franja hasta el borde:
/// antes, entre el borde y la cápsula quedaban 5 píxeles «fuera» y el dock se escondía al ir hacia él.
fn raton_en_dock(p: POINT, dock: RECT, mon: RECT, escondido: bool, s: f32) -> bool {
    if p.x < mon.left || p.x >= mon.right || p.y >= mon.bottom {
        return false;
    }
    if escondido {
        return p.y >= mon.bottom - 3;
    }
    let lado = ((EXTRA_W / 2.0 + 12.0) * s) as i32;
    p.y >= dock.bottom || p.y >= dock.top - (HEAD * s) as i32 && p.x >= dock.left - lado && p.x <= dock.right + lado
}

/// Alinea un rectángulo a píxeles enteros para que los iconos en reposo no salgan borrosos.
fn snap(r: D2D_RECT_F) -> D2D_RECT_F {
    let w = (r.right - r.left).round();
    let h = (r.bottom - r.top).round();
    let left = r.left.round();
    let top = r.top.round();
    D2D_RECT_F { left, top, right: left + w, bottom: top + h }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_dock_no_se_esconde_al_ir_hacia_el() {
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let dock = RECT { left: 700, top: 1016, right: 1220, bottom: 1072 };
        let en = |x, y, escondido| raton_en_dock(POINT { x, y }, dock, mon, escondido, 1.0);
        // Escondido, solo sale en el borde.
        assert!(en(100, 1079, true) && !en(960, 1070, true));
        // Del borde a la cápsula no hay ningún hueco, tampoco viniendo de lejos por abajo.
        assert!((1000..1080).all(|y| en(960, y, false)));
        assert!(en(100, 1074, false));
        // Lejos, o en la pantalla de debajo, sí se esconde.
        assert!(!en(960, 800, false) && !en(100, 1040, false) && !en(960, 1090, false));
    }

    #[test]
    fn pagina_de_uso_de_cada_cuenta() {
        assert!(url_uso(None).contains("claude.ai"));
        assert!(url_uso(Some("claude:.claude-2")).contains("claude.ai"));
        assert!(url_uso(Some("codex")).contains("chatgpt.com"));
        assert!(url_uso(Some("codex:.codex-2")).contains("chatgpt.com"));
    }
}
