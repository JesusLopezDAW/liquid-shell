//! Ventana del dock: disposición, dibujo con Direct2D, ratón y animaciones.
//!
//! Consumo: sin animaciones activas no hay temporizadores de 60 fps; solo se redibuja cuando
//! algo cambia (ventanas, foco, ratón encima, datos de los widgets).

use std::collections::HashMap;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow, PAINTSTRUCT,
};
use windows::Win32::Graphics::Imaging::IWICBitmapSource;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetWindowRect, HWND_TOPMOST, IsIconic, KillTimer, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SetTimer, SetWindowPos,
};
use windows::core::Interface;
use windows_numerics::Vector2;

use crate::apps::{self, AppKey, AppWindow, Pinned};
use crate::claude::{self, Shared as ClaudeShared, Usage};
use crate::gfx::{self, Text, color, hex, level_color};
use crate::icons::IconCache;
use crate::sysinfo::{self, Clock, Cpu, Ram};
use crate::tooltip::Tooltip;

pub const TIMER_ANIM: usize = 1;
pub const TIMER_EDGE: usize = 2;
pub const TIMER_SYS: usize = 3;
pub const TIMER_TIP: usize = 4;

const ICON: f32 = 44.0; // tamaño base de cada elemento, en píxeles lógicos
const GAP: f32 = 10.0;
const SEP: f32 = 14.0; // hueco extra donde va el separador apps | widgets
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 13.0;
const MARGIN_BOTTOM: f32 = 8.0;
const HOVER_SCALE: f32 = 1.18;
const NEIGHBOR_SCALE: f32 = 1.08;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    App,
    Claude,
    System,
    Clock,
}

pub struct Item {
    pub kind: Kind,
    pub pinned: Option<Pinned>,
    pub key: Option<AppKey>,
    pub windows: Vec<HWND>,
    pub icon_source: String,
    pub name: String,
    pub scale: f32,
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
            scale: 1.0,
        }
    }
}

pub struct Dock {
    pub hwnd: HWND,
    pub own_pid: u32,
    pinned: Vec<Pinned>,
    windows: Vec<AppWindow>,
    pub items: Vec<Item>,
    icons: IconCache,
    d2d: ID2D1Factory,
    text: Text,
    stroke: Option<ID2D1StrokeStyle>,
    rt: Option<ID2D1HwndRenderTarget>,
    bitmaps: HashMap<String, Option<ID2D1Bitmap>>,
    tip: Tooltip,
    hover: Option<usize>,
    pressed: Option<usize>,
    pub foreground: HWND,
    // Mostrar / ocultar
    pub hidden: bool,
    visible_frac: f32, // 1 = totalmente visible, 0 = escondido bajo el borde
    last_tick: Instant,
    scale_dpi: f32,
    // Datos de los widgets
    cpu: Cpu,
    cpu_pct: f32,
    ram: Ram,
    clock: Clock,
    claude_shared: ClaudeShared,
    claude: Option<Usage>,
}

impl Dock {
    pub fn new(hwnd: HWND, own_pid: u32, claude_shared: ClaudeShared) -> windows::core::Result<Self> {
        let d2d: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let stroke = gfx::round_stroke(&d2d);
        let mut cpu = Cpu::default();
        cpu.sample();
        let mut dock = Self {
            hwnd,
            own_pid,
            pinned: apps::pinned_from_windows_taskbar(),
            windows: Vec::new(),
            items: Vec::new(),
            icons: IconCache::new()?,
            d2d,
            text: Text::new()?,
            stroke,
            rt: None,
            bitmaps: HashMap::new(),
            tip: Tooltip::new(hwnd)?,
            hover: None,
            pressed: None,
            foreground: HWND::default(),
            hidden: false,
            visible_frac: 1.0,
            last_tick: Instant::now(),
            scale_dpi: 1.0,
            cpu,
            cpu_pct: 0.0,
            ram: sysinfo::ram(),
            clock: sysinfo::clock(),
            claude_shared,
            claude: None,
        };
        dock.refresh_windows();
        unsafe {
            SetTimer(Some(hwnd), TIMER_SYS, 2000, None);
        }
        Ok(dock)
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

    /// Cada 2 s: CPU, RAM y reloj. Solo redibuja si algo visible cambia.
    pub fn sys_tick(&mut self) {
        let cpu = self.cpu.sample();
        let ram = sysinfo::ram();
        let clock = sysinfo::clock();
        let changed = cpu.round() != self.cpu_pct.round()
            || ram.pct.round() != self.ram.pct.round()
            || clock.minute_key != self.clock.minute_key;
        self.cpu_pct = cpu;
        self.ram = ram;
        self.clock = clock;
        if changed {
            self.invalidate();
        }
    }

    pub fn claude_updated(&mut self) {
        self.claude = self.claude_shared.lock().ok().and_then(|g| g.clone());
        self.invalidate();
    }

    fn rebuild_items(&mut self) {
        let old_scales: HashMap<String, f32> =
            self.items.iter().map(|i| (i.icon_source.clone(), i.scale)).collect();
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
                scale: 1.0,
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
                AppKey::Exe(_) => w.exe.clone().unwrap_or_default(),
            };
            let name = w
                .exe
                .as_deref()
                .and_then(|e| std::path::Path::new(e).file_stem())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            items.push(Item {
                kind: Kind::App,
                pinned: None,
                key: Some(w.key.clone()),
                windows: vec![w.hwnd],
                icon_source,
                name,
                scale: 1.0,
            });
        }
        items.push(Item::widget(Kind::Claude));
        items.push(Item::widget(Kind::System));
        items.push(Item::widget(Kind::Clock));
        for it in &mut items {
            if let Some(s) = old_scales.get(&it.icon_source) {
                it.scale = *s;
            }
        }
        self.items = items;
        if self.hover.is_some_and(|h| h >= self.items.len()) {
            self.hover = None;
        }
        self.layout();
    }

    fn app_count(&self) -> usize {
        self.items.iter().filter(|i| i.kind == Kind::App).count()
    }

    // -----------------------------------------------------------------------------------------
    // Geometría (unidades lógicas salvo que se diga)
    // -----------------------------------------------------------------------------------------

    fn dpi(&mut self) -> f32 {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        self.scale_dpi = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        self.scale_dpi
    }

    /// Centro X lógico del elemento `i`.
    fn center_x(&self, i: usize) -> f32 {
        let sep = if i >= self.app_count() && self.app_count() > 0 { SEP } else { 0.0 };
        PAD_X + ICON / 2.0 + i as f32 * (ICON + GAP) + sep
    }

    fn width_logical(&self) -> f32 {
        let n = self.items.len().max(1);
        self.center_x(n - 1) + ICON / 2.0 + PAD_X
    }

    fn size_px(&mut self) -> (i32, i32) {
        let s = self.dpi();
        let w = self.width_logical();
        let h = PAD_Y * 2.0 + ICON;
        ((w * s).round() as i32, (h * s).round() as i32)
    }

    fn monitor_rect(&self) -> RECT {
        unsafe {
            let mon = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            mi.rcMonitor
        }
    }

    /// Rectángulo del dock totalmente visible (coordenadas de pantalla).
    pub fn shown_rect(&mut self) -> RECT {
        let (w, h) = self.size_px();
        let m = self.monitor_rect();
        let s = self.scale_dpi;
        let x = m.left + ((m.right - m.left) - w) / 2;
        let y = m.bottom - h - (MARGIN_BOTTOM * s).round() as i32;
        RECT { left: x, top: y, right: x + w, bottom: y + h }
    }

    pub fn layout(&mut self) {
        let r = self.shown_rect();
        let h = r.bottom - r.top;
        let hidden_offset = h + (MARGIN_BOTTOM * self.scale_dpi).round() as i32 + 2;
        let y = r.top + ((1.0 - self.visible_frac) * hidden_offset as f32).round() as i32;
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), r.left, y, r.right - r.left, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        if let Some(rt) = &self.rt {
            let _ = unsafe { rt.Resize(&D2D_SIZE_U { width: (r.right - r.left) as u32, height: h as u32 }) };
        }
        self.invalidate();
    }

    pub fn hit_test(&self, x: i32) -> Option<usize> {
        let fx = x as f32 / self.scale_dpi;
        (0..self.items.len()).find(|&i| (fx - self.center_x(i)).abs() <= (ICON + GAP) / 2.0)
    }

    // -----------------------------------------------------------------------------------------
    // Ratón y textos emergentes
    // -----------------------------------------------------------------------------------------

    pub fn mouse_move(&mut self, x: i32) {
        let h = self.hit_test(x);
        if h != self.hover {
            self.hover = h;
            self.tip.hide();
            unsafe {
                if h.is_some() {
                    SetTimer(Some(self.hwnd), TIMER_TIP, 350, None);
                } else {
                    let _ = KillTimer(Some(self.hwnd), TIMER_TIP);
                }
            }
            self.start_anim();
        }
    }

    pub fn mouse_leave(&mut self) {
        self.tip.hide();
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_TIP);
        }
        if self.hover.is_some() || self.pressed.is_some() {
            self.hover = None;
            self.pressed = None;
            self.start_anim();
        }
    }

    pub fn mouse_down(&mut self, x: i32) {
        self.tip.hide();
        self.pressed = self.hit_test(x);
        self.start_anim();
    }

    pub fn mouse_up(&mut self, x: i32) {
        let was = self.pressed.take();
        self.start_anim();
        let Some(i) = self.hit_test(x).filter(|i| Some(*i) == was) else { return };
        self.activate(i);
    }

    fn tooltip_text(&self, i: usize) -> String {
        let it = &self.items[i];
        match it.kind {
            Kind::App => {
                let n = it.windows.len();
                if n > 1 { format!("{} · {n} ventanas", it.name) } else { it.name.clone() }
            }
            Kind::Clock => {
                let mut d = self.clock.long_date.clone();
                if let Some(c) = d.get_mut(0..1) {
                    c.make_ascii_uppercase();
                }
                format!("{d}\n{}", self.clock.hm)
            }
            Kind::System => format!(
                "CPU: {:.0} %\nRAM: {:.1} GB de {:.0} GB ({:.0} %)",
                self.cpu_pct, self.ram.used_gb, self.ram.total_gb, self.ram.pct
            ),
            Kind::Claude => match &self.claude {
                None => "Claude: cargando…".into(),
                Some(u) => {
                    let mut l = vec!["Claude Code".to_string()];
                    if let Some(s) = &u.session {
                        l.push(format!("Sesión (5 h): {} % · queda {} % · reinicia {}", s.pct, 100u32.saturating_sub(s.pct), s.resets));
                    }
                    if let Some(w) = &u.week {
                        l.push(format!("Semana: {} % · queda {} % · reinicia {}", w.pct, 100u32.saturating_sub(w.pct), w.resets));
                    }
                    if u.session.is_none() && u.week.is_none() {
                        l.push(format!("Límites no disponibles: {}", u.error.clone().unwrap_or_default()));
                    }
                    l.push(format!(
                        "Hoy: {} tokens · {} respuestas",
                        claude::fmt_tokens(u.today_tokens),
                        u.today_msgs
                    ));
                    l.push(format!("7 días: {} tokens", claude::fmt_tokens(u.week_tokens)));
                    if let Some(p) = &u.plan {
                        l.push(format!("Plan {p}"));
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
        let text = self.tooltip_text(i);
        if text.is_empty() {
            return;
        }
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut wr);
        }
        let s = self.scale_dpi;
        let cx = wr.left + (self.center_x(i) * s).round() as i32;
        let bottom = wr.top - (8.0 * s) as i32;
        let d2d = self.d2d.clone();
        self.tip.show(&d2d, &mut self.text, &text, cx, bottom, s);
    }

    fn activate(&mut self, i: usize) {
        match self.items[i].kind {
            Kind::Claude => return apps::launch("https://claude.ai/settings/usage"),
            Kind::System => return apps::launch("taskmgr.exe"),
            Kind::Clock => return apps::launch("ms-actioncenter:"),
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
            apps::focus(live[live.len() - 1]);
        }
    }

    pub fn item_at(&self, x: i32) -> Option<&Item> {
        self.hit_test(x).map(|i| &self.items[i])
    }

    // -----------------------------------------------------------------------------------------
    // Mostrar / ocultar (cuando una ventana tapa el dock)
    // -----------------------------------------------------------------------------------------

    pub fn update_overlap(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        if fg != self.foreground {
            self.foreground = fg;
            self.invalidate();
        }
        let mut cursor = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cursor);
        }
        let dock = self.shown_rect();
        let mon = self.monitor_rect();
        let cursor_near = cursor.y >= mon.bottom - 3
            || (cursor.y >= dock.top && cursor.x >= dock.left && cursor.x <= dock.right && !self.hidden);
        let mut r = RECT::default();
        let got = unsafe { GetWindowRect(fg, &mut r).is_ok() };
        let tracked = self.windows.iter().any(|w| w.hwnd == fg) && unsafe { !IsIconic(fg).as_bool() };
        let overlapped = tracked
            && got
            && r.left < dock.right
            && r.right > dock.left
            && r.top < dock.bottom
            && r.bottom > dock.top;
        // Pantalla completa (juegos, vídeos): esconder siempre.
        let fullscreen = tracked && got && r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom;
        let want_hidden = fullscreen || (overlapped && !cursor_near);
        if want_hidden != self.hidden {
            self.hidden = want_hidden;
            if want_hidden {
                self.tip.hide();
            }
            self.start_anim();
        }
        // Mientras está escondido vigilamos el borde inferior con un temporizador barato (10 Hz).
        unsafe {
            if self.hidden && !fullscreen {
                SetTimer(Some(self.hwnd), TIMER_EDGE, 100, None);
            } else if overlapped && !fullscreen {
                SetTimer(Some(self.hwnd), TIMER_EDGE, 150, None);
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
        let dt = (now - self.last_tick).as_secs_f32().min(0.05);
        self.last_tick = now;
        let k = 1.0 - (-dt * 16.0).exp();
        let mut moving = false;
        let hover = self.hover;
        let pressed = self.pressed;
        for (i, it) in self.items.iter_mut().enumerate() {
            let target = match hover {
                Some(h) if h == i && pressed == Some(i) => 1.05,
                Some(h) if h == i => HOVER_SCALE,
                Some(h) if h.abs_diff(i) == 1 => NEIGHBOR_SCALE,
                _ => 1.0,
            };
            it.scale += (target - it.scale) * k;
            if (target - it.scale).abs() > 0.002 {
                moving = true;
            } else {
                it.scale = target;
            }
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

    fn ensure_target(&mut self) -> windows::core::Result<ID2D1HwndRenderTarget> {
        if let Some(rt) = &self.rt {
            return Ok(rt.clone());
        }
        let mut rc = RECT::default();
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetClientRect(self.hwnd, &mut rc)? };
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: self.hwnd,
            pixelSize: D2D_SIZE_U {
                width: (rc.right - rc.left).max(1) as u32,
                height: (rc.bottom - rc.top).max(1) as u32,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        let rt = unsafe { self.d2d.CreateHwndRenderTarget(&props, &hprops)? };
        self.rt = Some(rt.clone());
        self.bitmaps.clear();
        Ok(rt)
    }

    fn bitmap(&mut self, rt: &ID2D1HwndRenderTarget, source: &str, px: i32) -> Option<ID2D1Bitmap> {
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
        let hrt = self.ensure_target()?;
        let rt: ID2D1RenderTarget = hrt.cast()?;
        let s = self.scale_dpi;
        let icon_px = (ICON * s * HOVER_SCALE).ceil() as i32;
        let size = unsafe { rt.GetSize() };
        let bitmaps: Vec<Option<ID2D1Bitmap>> = (0..self.items.len())
            .map(|i| {
                if self.items[i].kind == Kind::App {
                    let src = self.items[i].icon_source.clone();
                    self.bitmap(&hrt, &src, icon_px)
                } else {
                    None
                }
            })
            .collect();
        unsafe {
            rt.BeginDraw();
            // Fondo transparente: debajo se ve el desenfoque acrílico de DWM.
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            let brush: ID2D1SolidColorBrush = rt.CreateSolidColorBrush(&color(1.0, 1.0, 1.0, 0.10), None)?;
            // Reflejo superior y borde fino, el toque "liquid glass".
            let r = D2D_RECT_F { left: 0.5, top: 0.5, right: size.width - 0.5, bottom: size.height - 0.5 };
            let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: 8.0 * s, radiusY: 8.0 * s };
            brush.SetColor(&color(1.0, 1.0, 1.0, 0.035));
            rt.FillRoundedRectangle(&rr, &brush);
            brush.SetColor(&color(1.0, 1.0, 1.0, 0.16));
            rt.DrawRoundedRectangle(&rr, &brush, 1.0, None);
            brush.SetColor(&color(1.0, 1.0, 1.0, 0.30));
            rt.DrawLine(Vector2 { X: 10.0 * s, Y: 1.0 }, Vector2 { X: size.width - 10.0 * s, Y: 1.0 }, &brush, 1.0, None);

            // Separador apps | widgets.
            let apps_n = self.app_count();
            if apps_n > 0 && apps_n < self.items.len() {
                let x = (self.center_x(apps_n - 1) + ICON / 2.0 + (GAP + SEP) / 2.0) * s;
                brush.SetColor(&color(1.0, 1.0, 1.0, 0.18));
                rt.DrawLine(
                    Vector2 { X: x, Y: (PAD_Y + 8.0) * s },
                    Vector2 { X: x, Y: (PAD_Y + ICON - 8.0) * s },
                    &brush,
                    1.0 * s,
                    None,
                );
            }

            let base_bottom = (PAD_Y + ICON) * s;
            for i in 0..self.items.len() {
                let it = &self.items[i];
                let cx = self.center_x(i) * s;
                let px = ICON * s * it.scale;
                let lift = (it.scale - 1.0) * 3.0 * s;
                let rect = D2D_RECT_F {
                    left: cx - px / 2.0,
                    top: base_bottom - px - lift,
                    right: cx + px / 2.0,
                    bottom: base_bottom - lift,
                };
                match it.kind {
                    Kind::App => {
                        if let Some(b) = &bitmaps[i] {
                            rt.DrawBitmap(b, Some(&rect), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                        } else {
                            brush.SetColor(&color(1.0, 1.0, 1.0, 0.25));
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect, radiusX: 10.0 * s, radiusY: 10.0 * s }, &brush);
                        }
                        self.draw_indicator(&rt, &brush, i, cx, size.height);
                    }
                    Kind::Claude => self.draw_claude(&rt, &brush, rect, it.scale),
                    Kind::System => self.draw_system(&rt, &brush, rect, it.scale),
                    Kind::Clock => self.draw_clock(&rt, &brush, rect, it.scale),
                }
            }
            if let Err(e) = rt.EndDraw(None, None) {
                if e.code() == windows::Win32::Foundation::D2DERR_RECREATE_TARGET {
                    self.rt = None;
                    self.bitmaps.clear();
                }
            }
        }
        Ok(())
    }

    fn draw_indicator(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, i: usize, cx: f32, h: f32) {
        let it = &self.items[i];
        if it.windows.is_empty() {
            return;
        }
        let s = self.scale_dpi;
        let y = h - 3.5 * s;
        unsafe {
            if it.windows.contains(&self.foreground) {
                brush.SetColor(&color(1.0, 1.0, 1.0, 0.95));
                let w = 7.0 * s;
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: cx - w, top: y - 1.5 * s, right: cx + w, bottom: y + 1.5 * s },
                        radiusX: 1.5 * s,
                        radiusY: 1.5 * s,
                    },
                    brush,
                );
            } else {
                brush.SetColor(&color(1.0, 1.0, 1.0, 0.65));
                rt.FillEllipse(
                    &D2D1_ELLIPSE { point: Vector2 { X: cx, Y: y }, radiusX: 2.0 * s, radiusY: 2.0 * s },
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

    /// Límites de Claude: sesión (5 h) arriba y semana abajo, con color según lo usado.
    fn draw_claude(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32) {
        let s = self.scale_dpi * k;
        let h = r.bottom - r.top;
        let half_top = D2D_RECT_F { bottom: r.top + h * 0.52, ..r };
        let half_bot = D2D_RECT_F { top: r.top + h * 0.48, ..r };
        let (sess, week) = match &self.claude {
            Some(u) => (u.session.as_ref().map(|l| l.pct), u.week.as_ref().map(|l| l.pct)),
            None => (None, None),
        };
        for (val, rect) in [(sess, half_top), (week, half_bot)] {
            unsafe {
                match val {
                    Some(p) => brush.SetColor(&level_color(p as f32)),
                    None => brush.SetColor(&color(1.0, 1.0, 1.0, 0.45)),
                }
            }
            let t = val.map(|p| format!("{p}%")).unwrap_or_else(|| "--".into());
            self.text_in(rt, brush, &t, rect, 15.0 * s, 700);
        }
    }

    /// CPU (anillo exterior) y RAM (anillo interior).
    fn draw_system(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32) {
        let s = self.scale_dpi * k;
        let c = Vector2 { X: (r.left + r.right) / 2.0, Y: (r.top + r.bottom) / 2.0 };
        let w = 3.6 * s;
        let outer = (r.right - r.left) / 2.0 - w - 2.0 * s;
        let inner = outer - w * 1.9;
        let track = color(1.0, 1.0, 1.0, 0.14);
        let fill = |p: f32| if p >= 85.0 { hex(0xFF6B6B, 1.0) } else { color(0.96, 0.96, 0.97, 0.95) };
        gfx::ring(&self.d2d, rt, brush, self.stroke.as_ref(), c, outer, w, self.cpu_pct, track, fill(self.cpu_pct));
        gfx::ring(&self.d2d, rt, brush, self.stroke.as_ref(), c, inner, w, self.ram.pct, track, fill(self.ram.pct));
    }

    fn draw_clock(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, k: f32) {
        let s = self.scale_dpi * k;
        let h = r.bottom - r.top;
        let hm = self.clock.hm.clone();
        let date = self.clock.short_date.clone();
        unsafe { brush.SetColor(&color(0.97, 0.97, 0.98, 1.0)) };
        self.text_in(rt, brush, &hm, D2D_RECT_F { left: r.left - 6.0 * s, right: r.right + 6.0 * s, bottom: r.top + h * 0.62, ..r }, 15.5 * s, 700);
        unsafe { brush.SetColor(&color(0.97, 0.97, 0.98, 0.62)) };
        self.text_in(rt, brush, &date, D2D_RECT_F { left: r.left - 6.0 * s, right: r.right + 6.0 * s, top: r.top + h * 0.55, ..r }, 11.0 * s, 600);
    }
}
