//! Widgets del escritorio: reloj, CPU y RAM, y uso de Claude. Apagados de serie.
//!
//! Cada uno es una ventana de cristal que vive justo encima del escritorio, debajo de todas las
//! demás. Se mueven arrastrándolos, cambian de tamaño tirando de la esquina de abajo a la derecha y el
//! clic derecho elige cuáles salen. No tienen temporizador: aprovechan el del dock, y solo se repintan
//! si cambia algo de lo que enseñan y no están tapados.
//!
//! De serie son transparentes: se ve el fondo tal cual y el texto va en blanco o en negro según lo
//! claro que sea ahí (ver `fondo`).

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_ROUNDED_RECT, ID2D1RenderTarget};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, MONITOR_DEFAULTTONULL, MonitorFromPoint, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, w};
use windows_numerics::Vector2;

use super::Dock;
use crate::apps;
use crate::gfx::{self, color, ink};
use crate::glasswin::GlassWindow;
use crate::menu::{self, Entry};

/// Aviso de un widget al dock: wParam = `QUE_…`, lParam = su ventana.
pub const WM_WIDGET: u32 = 0x8000 + 17;
const QUE_MENU: usize = 0;
const QUE_ABRIR: usize = 1;
const QUE_MOVIDO: usize = 2;
const QUE_ESCALA: usize = 3;
const QUE_TAMANO: usize = 4;
const QUE_FONDO: usize = 5;

/// Opciones del menú: una por widget, los tamaños y las de abajo.
pub const CMD_WIDGETS: usize = 2100;
const CMD_TAMANO: usize = CMD_WIDGETS + 3;
const CMD_AJUSTES: usize = CMD_WIDGETS + 7;
const CMD_ORDENAR: usize = CMD_WIDGETS + 8;
const CMD_APAGAR: usize = CMD_WIDGETS + 9;

const CLASS: PCWSTR = w!("LiquidShellWidget");
/// Lado del tamaño normal, para el que está pensado el dibujo; los demás son el mismo a escala.
const LADO: f32 = 168.0;
/// En los pequeños las letras a escala no se leerían: llevan un dibujo propio, con menos cosas.
const LADO_CHICO: f32 = 120.0;
const HASTA_CHICO: f32 = 140.0;
/// Tamaños con nombre. Tirando de la esquina vale cualquiera entre `LADO_MIN` y `LADO_MAX`.
pub const TAMANOS: [(&str, f32); 3] = [("Pequeño", LADO_CHICO), ("Mediano", LADO), ("Grande", 232.0)];
const LADO_MIN: f32 = 112.0;
const LADO_MAX: f32 = 320.0;
/// Esquina de la que se tira.
const ESQUINA: i32 = 22;
/// A partir de esta claridad del fondo se escribe en negro.
const FONDO_CLARO: f32 = 0.58;
const RADIO: f32 = 24.0;
/// Hueco entre widgets y con los bordes de la pantalla.
const HUECO: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tipo {
    Reloj,
    Sistema,
    Claude,
}

/// (tipo, nombre en el archivo, nombre en el menú)
pub const TIPOS: [(Tipo, &str, &str); 3] = [(Tipo::Reloj, "reloj", "Reloj"), (Tipo::Sistema, "sistema", "CPU y RAM"), (Tipo::Claude, "claude", "Claude")];

/// Lo que se guarda de cada uno: si sale, dónde (sin sitio, en la columna de la derecha) y su lado.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Guardado {
    pub puesto: bool,
    sitio: Option<(i32, i32)>,
    lado: f32,
}

pub type Guardados = [Guardado; 3];

fn leer(txt: &str) -> Guardados {
    let mut g = [Guardado { puesto: true, sitio: None, lado: LADO }; 3];
    for linea in txt.lines() {
        let Some((k, v)) = linea.split_once('=') else { continue };
        let k = k.trim();
        let (k, es_lado) = k.strip_suffix(".lado").map_or((k, false), |k| (k, true));
        let Some(i) = TIPOS.iter().position(|t| t.1 == k) else { continue };
        if es_lado {
            g[i].lado = v.trim().parse().ok().filter(|l| (LADO_MIN..=LADO_MAX).contains(l)).unwrap_or(LADO);
            continue;
        }
        let mut v = v.split_whitespace();
        g[i].puesto = v.next() != Some("no");
        g[i].sitio = v.next().and_then(|x| x.parse().ok()).zip(v.next().and_then(|y| y.parse().ok()));
    }
    g
}

fn escribir(g: &Guardados) -> String {
    TIPOS
        .iter()
        .zip(g)
        .map(|(t, g)| {
            let sitio = g.sitio.map(|(x, y)| format!(" {x} {y}")).unwrap_or_default();
            format!("{0}={1}{sitio}\n{0}.lado={2:.0}\n", t.1, if g.puesto { "si" } else { "no" }, g.lado)
        })
        .collect()
}

pub fn cargar() -> Guardados {
    leer(&crate::config::leer_archivo("widgets.txt"))
}

/// El tamaño con nombre más parecido.
fn tamano(lado: f32) -> usize {
    let lejos = |n: usize| (TAMANOS[n].1 - lado).abs();
    (0..TAMANOS.len()).min_by(|a, b| lejos(*a).total_cmp(&lejos(*b))).unwrap_or(1)
}

pub struct Widget {
    tipo: Tipo,
    hwnd: HWND,
    glass: GlassWindow,
    /// Lo que enseña el dibujo actual: si no cambia, no se repinta.
    pintado: String,
    /// Letras oscuras, porque lo de detrás es claro.
    claro: bool,
}

impl Drop for Widget {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Widget {
    fn escala(&self) -> f32 {
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0
    }

    fn rect(&self) -> RECT {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        r
    }

    /// ¿Se ve algún trozo? Basta con mirar el centro y cerca de las esquinas.
    fn a_la_vista(&self) -> bool {
        let r = self.rect();
        let (mx, my) = ((r.right - r.left) / 8, (r.bottom - r.top) / 8);
        [(r.left + mx, r.top + my), (r.right - mx, r.top + my), (r.left + mx, r.bottom - my), (r.right - mx, r.bottom - my), (r.left + mx * 4, r.top + my * 4)]
            .into_iter()
            .any(|(x, y)| unsafe { WindowFromPoint(POINT { x, y }) } == self.hwnd)
    }
}

thread_local! {
    /// Los está recolocando el dock: el resto de cambios de orden se ignoran.
    static ORDENANDO: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let avisar = |que: usize| {
        if let Ok(dueno) = unsafe { FindWindowW(w!("LiquidShellDock"), None) } {
            let _ = unsafe { PostMessageW(Some(dueno), WM_WIDGET, WPARAM(que), LPARAM(hwnd.0 as isize)) };
        }
        LRESULT(0)
    };
    unsafe {
        match msg {
            // Todo él es «barra de título»: Windows se encarga de arrastrarlo.
            // La esquina de abajo a la derecha es para cambiarle el tamaño.
            WM_NCHITTEST => {
                let mut r = RECT::default();
                let _ = GetWindowRect(hwnd, &mut r);
                let e = ESQUINA * GetDpiForWindow(hwnd).max(96) as i32 / 96;
                let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
                LRESULT(if x >= r.right - e && y >= r.bottom - e { HTBOTTOMRIGHT } else { HTCAPTION } as isize)
            }
            // Siempre cuadrado, de 8 en 8. Se aplica aquí por lo mismo que en WM_MOVING.
            WM_SIZING => {
                let r = &mut *(lp.0 as *mut RECT);
                let s = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                let tira = (r.right - r.left).max(r.bottom - r.top) as f32 / s;
                let lado = (((tira / 8.0).round() * 8.0).clamp(LADO_MIN, LADO_MAX) * s).round() as i32;
                (r.right, r.bottom) = (r.left + lado, r.top + lado);
                let mut antes = RECT::default();
                let _ = GetWindowRect(hwnd, &mut antes);
                if antes.right - antes.left != lado {
                    let _ = SetWindowPos(hwnd, None, 0, 0, lado, lado, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                    avisar(QUE_TAMANO);
                }
                LRESULT(1)
            }
            // Una ventana sin marco tiene un tamaño mínimo mayor que el nuestro.
            WM_GETMINMAXINFO => {
                (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: 1, y: 1 };
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_NCRBUTTONDOWN => LRESULT(0),
            WM_NCRBUTTONUP => avisar(QUE_MENU),
            WM_NCLBUTTONDBLCLK => avisar(QUE_ABRIR),
            WM_EXITSIZEMOVE => avisar(QUE_MOVIDO),
            WM_DPICHANGED => avisar(QUE_ESCALA),
            // Una ventana que no se activa no se ve moverse hasta soltarla: se mueve aquí, a saltos
            // de 8 para que sea fácil alinearlos.
            WM_MOVING => {
                let r = &mut *(lp.0 as *mut RECT);
                let paso = (GetDpiForWindow(hwnd).max(96) * 8 / 96) as i32;
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                r.left = (r.left + paso / 2).div_euclid(paso) * paso;
                r.top = (r.top + paso / 2).div_euclid(paso) * paso;
                (r.right, r.bottom) = (r.left + w, r.top + h);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                LRESULT(1)
            }
            // Que un clic no lo suba por encima de las demás ventanas.
            WM_WINDOWPOSCHANGING => {
                if !ORDENANDO.get() {
                    (*(lp.0 as *mut WINDOWPOS)).flags |= SWP_NOZORDER;
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Ventana donde Windows pinta los iconos del escritorio: `Progman` o, según el fondo, un `WorkerW`.
fn escritorio() -> Option<HWND> {
    let con_iconos = |h: HWND| unsafe { FindWindowExW(Some(h), None, w!("SHELLDLL_DefView"), None) }.is_ok();
    unsafe {
        if let Ok(h) = FindWindowW(w!("Progman"), None) {
            if con_iconos(h) {
                return Some(h);
            }
        }
        let mut anterior = None;
        while let Ok(h) = FindWindowExW(None, anterior, w!("WorkerW"), None) {
            if con_iconos(h) {
                return Some(h);
            }
            anterior = Some(h);
        }
    }
    None
}

fn mayuscula(t: &str) -> String {
    let mut c = t.chars();
    c.next().map(|p| p.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

impl Dock {
    /// Crea o quita los widgets según la Configuración y su archivo.
    pub fn widgets_aplicar(&mut self) {
        if !self.cfg.widgets {
            self.widgets.clear();
            return;
        }
        let guardado = self.wid_guardado;
        let habia = self.widgets.len();
        self.widgets.retain(|w| TIPOS.iter().zip(&guardado).any(|(t, g)| t.0 == w.tipo && g.puesto));
        let mut cambio = self.widgets.len() != habia;
        for (t, g) in TIPOS.iter().zip(&guardado) {
            if !g.puesto || self.widgets.iter().any(|w| w.tipo == t.0) {
                continue;
            }
            if let Ok(w) = self.crear_widget(t.0) {
                self.widgets.push(w);
                cambio = true;
            }
        }
        if cambio {
            self.widgets_colocar();
            self.widgets_mirar_fondo();
        }
    }

    /// Pide lo claro que es el fondo; al saberlo, los widgets se repintan.
    pub fn widgets_mirar_fondo(&self) {
        if !self.widgets.is_empty() && crate::config::CRISTALES[self.cfg.cristal] != "oscuro" {
            crate::fondo::mirar(self.main_hwnd, WM_WIDGET, QUE_FONDO);
        }
    }

    /// Le pone el cristal elegido y decide el color de sus letras. Hay que repintarlo después.
    fn vestir(&self, w: &mut Widget) {
        w.pintado.clear();
        let cristal = crate::config::CRISTALES[self.cfg.cristal];
        if cristal == "oscuro" {
            w.claro = gfx::is_light();
            w.glass.velo(None);
            return;
        }
        let luz = crate::fondo::claridad(&w.rect());
        w.claro = luz > FONDO_CLARO;
        // Un velo mínimo: el justo para que las letras se lean.
        let velo = if w.claro {
            windows::UI::Color { A: 64, R: 255, G: 255, B: 255 }
        } else {
            windows::UI::Color { A: (16.0 + luz * 100.0) as u8, R: 10, G: 12, B: 18 }
        };
        w.glass.velo(Some((velo, cristal == "esmerilado" && crate::config::transparencia())));
    }

    /// Con un juego delante se esconden del todo, como el resto de liquid-shell.
    pub fn widgets_mostrar(&mut self, on: bool) {
        for w in &self.widgets {
            let _ = unsafe { ShowWindow(w.hwnd, if on { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
        }
        self.widgets_debajo();
        self.widgets_al_dia(true);
    }

    fn crear_widget(&self, tipo: Tipo) -> windows::core::Result<Widget> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(proc_),
                hInstance: hinst.into(),
                lpszClassName: CLASS,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            RegisterClassExW(&wc); // la segunda vez no hace nada
            let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
            let hwnd = CreateWindowExW(ex, CLASS, w!(""), WS_POPUP, 0, 0, 10, 10, None, None, Some(hinst.into()), None)?;
            let glass = GlassWindow::new(&self.comp, hwnd, windows::UI::Color { A: 120, R: 22, G: 22, B: 26 }).inspect_err(|_| {
                let _ = DestroyWindow(hwnd);
            })?;
            Ok(Widget { tipo, hwnd, glass, pintado: String::new(), claro: false })
        }
    }

    /// Los lleva a su sitio: el guardado, si su pantalla sigue ahí, o una columna a la derecha de la
    /// principal.
    pub fn widgets_colocar(&mut self) {
        if self.widgets.is_empty() {
            return;
        }
        let mon = super::monitores().first().copied().unwrap_or_default();
        let mut baja = HUECO;
        let mut ws = std::mem::take(&mut self.widgets);
        for (t, g) in TIPOS.iter().zip(self.wid_guardado) {
            let Some(w) = ws.iter_mut().find(|w| w.tipo == t.0) else { continue };
            let sitio = g.sitio.filter(|&(x, y)| !unsafe { MonitorFromPoint(POINT { x: x + 40, y: y + 40 }, MONITOR_DEFAULTTONULL) }.is_invalid());
            // Primero a su pantalla, para tomar la escala de ella.
            let (x, y) = sitio.unwrap_or((mon.right - 40, mon.top));
            let _ = unsafe { SetWindowPos(w.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
            let s = w.escala();
            let lado = (g.lado * s).round() as i32;
            let (x, y) = sitio.unwrap_or_else(|| (mon.right - lado - (HUECO * s) as i32, mon.top + (baja * s) as i32));
            if sitio.is_none() {
                baja += g.lado + HUECO;
            }
            let _ = w.glass.resize(lado, lado, redondeo(g.lado) * s);
            let _ = unsafe { SetWindowPos(w.hwnd, None, x, y, lado, lado, SWP_NOZORDER | SWP_NOACTIVATE | if self.modo_juego { SWP_NOACTIVATE } else { SWP_SHOWWINDOW }) };
            self.vestir(w);
        }
        self.widgets = ws;
        self.widgets_debajo();
        self.widgets_al_dia(true);
    }

    pub fn hay_widget(&self, tipo: Tipo) -> bool {
        self.widgets.iter().any(|w| w.tipo == tipo)
    }

    /// Los deja justo encima del escritorio. «Mostrar escritorio» lo sube por encima de todo y luego
    /// lo devuelve abajo; si ya están en su sitio no se toca nada.
    pub fn widgets_debajo(&self) {
        if self.widgets.is_empty() {
            return;
        }
        let Some(fondo) = escritorio() else { return };
        unsafe {
            // Hacia arriba desde el escritorio: primero tienen que salir los nuestros.
            let (mut h, mut vistos) = (fondo, 0);
            while let Ok(arriba) = GetWindow(h, GW_HWNDPREV) {
                h = arriba;
                if self.widgets.iter().any(|w| w.hwnd == h) {
                    vistos += 1;
                } else if IsWindowVisible(h).as_bool() {
                    break;
                }
            }
            if vistos == self.widgets.len() {
                return;
            }
            ORDENANDO.set(true);
            for w in &self.widgets {
                // Detrás de la que está justo encima del escritorio.
                let tras = GetWindow(fondo, GW_HWNDPREV).unwrap_or(HWND_TOP);
                if tras != w.hwnd {
                    let _ = SetWindowPos(w.hwnd, Some(tras), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            ORDENANDO.set(false);
        }
    }

    /// Repinta los que enseñan algo que ha cambiado. Los tapados esperan (`todos`: también ellos).
    pub fn widgets_al_dia(&mut self, todos: bool) {
        if self.widgets.is_empty() || self.modo_juego {
            return;
        }
        let mut ws = std::mem::take(&mut self.widgets);
        for w in &mut ws {
            let datos = self.widget_datos(w.tipo);
            if datos != w.pintado && (todos || w.a_la_vista()) && self.dibujar_widget(w) {
                w.pintado = datos;
            }
        }
        self.widgets = ws;
    }

    /// Vuelve a pintarlos enteros (cambio de tema, de color, de fondo o de tarjeta gráfica).
    pub fn widgets_repintar(&mut self) {
        let mut ws = std::mem::take(&mut self.widgets);
        ws.iter_mut().for_each(|w| self.vestir(w));
        self.widgets = ws;
        self.widgets_al_dia(true);
    }

    /// Todo lo que enseña un widget, en un texto: sirve para saber si ha cambiado.
    fn widget_datos(&self, tipo: Tipo) -> String {
        match tipo {
            Tipo::Reloj => self.clock.minute_key.to_string(),
            // De 2 en 2: menos no se aprecia y serían muchos más dibujos.
            Tipo::Sistema => format!("{} {:.1}", (self.cpu_pct / 2.0).round(), self.ram.used_gb),
            Tipo::Claude => format!("{:?}", self.claude.as_ref().map(|c| (&c.session, &c.week, &c.error))),
        }
    }

    fn dibujar_widget(&mut self, w: &Widget) -> bool {
        // Los colores salen del tema: mientras se dibuja, el que pide lo que tiene detrás.
        let tema = gfx::is_light();
        gfx::set_light(w.claro);
        let hecho = self.dibujar_contenido(w);
        gfx::set_light(tema);
        hecho
    }

    fn dibujar_contenido(&mut self, w: &Widget) -> bool {
        let (ancho, alto) = w.glass.size();
        let pantalla = w.escala();
        let lado = ancho as f32 / pantalla;
        let chico = lado < HASTA_CHICO;
        // El dibujo se piensa para `base` y se estira hasta el tamaño que tenga.
        let (base, pad) = if chico { (LADO_CHICO, 12.0) } else { (LADO, 16.0) };
        let s = ancho as f32 / base;
        let fino = crate::config::CRISTALES[self.cfg.cristal] != "oscuro";
        let Ok(dc) = w.glass.begin() else { return false };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return false };
        let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&ink(1.0), None) }) else { return false };
        unsafe { rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0))) };
        let radio = redondeo(lado) * pantalla;
        if fino {
            gfx::cristal_fino(&rt, ancho as f32, alto as f32, radio, pantalla);
        } else {
            gfx::liquid_glass(&rt, ancho as f32, alto as f32, radio, pantalla);
        }
        let caja = |l: f32, t: f32, r: f32, b: f32| D2D_RECT_F { left: l * s, top: t * s, right: r * s, bottom: b * s };
        let (izq, centro, der) = (DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING);
        let text = &mut self.text;
        // Sobre el fondo tal cual, una sombra suave separa las letras de lo que tengan detrás.
        let sombra = fino && !w.claro;
        let mut pon = |t: &str, r: D2D_RECT_F, tam: f32, peso: i32, lado: DWRITE_TEXT_ALIGNMENT, c| {
            if let Some(f) = text.line(tam * s, peso, lado) {
                if sombra {
                    let b = pantalla;
                    unsafe { brush.SetColor(&color(0.0, 0.0, 0.0, 0.30)) };
                    text.draw(&rt, &f, t, D2D_RECT_F { top: r.top + b, bottom: r.bottom + b, ..r }, &brush);
                }
                unsafe { brush.SetColor(&c) };
                text.draw(&rt, &f, t, r, &brush);
            }
        };
        let fin = base - pad;
        // El gris de los paneles se pierde sobre una foto: ahí, menos apagado.
        let (suave, pista) = if fino { (ink(0.82), ink(0.24)) } else { (ink(0.6), ink(0.14)) };
        match w.tipo {
            Tipo::Reloj => {
                let (dia, fecha) = self.clock.long_date.split_once(", ").unwrap_or(("", &self.clock.long_date));
                // Sin el año: «22 de diciembre».
                let fecha = fecha.rsplit_once(" de ").map_or(fecha, |f| f.0);
                let c_dia = if fino { ink(0.9) } else { gfx::acento_fino(1.0) };
                if chico {
                    pon(&mayuscula(dia), caja(pad, 13.0, fin, 29.0), 12.0, 700, izq, c_dia);
                    pon(&self.clock.hm, caja(pad - 1.0, 34.0, base - 2.0, 80.0), 38.0, 600, izq, ink(1.0));
                    pon(fecha, caja(pad, 87.0, base - 6.0, 103.0), 11.5, 600, izq, ink(1.0));
                } else {
                    pon(&mayuscula(dia), caja(pad, 16.0, fin, 36.0), 14.0, 700, izq, c_dia);
                    pon(&self.clock.hm, caja(pad - 2.0, 40.0, base - 4.0, 100.0), 50.0, 600, izq, ink(1.0));
                    pon(fecha, caja(pad, 108.0, fin, 128.0), 14.0, 600, izq, ink(1.0));
                    pon(&super::calendario::pie_de_hoy(), caja(pad, 130.0, fin, 150.0), 12.0, 500, izq, suave);
                }
            }
            Tipo::Sistema => {
                // Centros y radio de los anillos, y altura del nombre.
                let (xs, y, r, grueso, tam, ny) = if chico { ([33.0, 87.0], 48.0, 21.0, 5.0, 10.5, 78.0) } else { ([46.0, 122.0], 60.0, 28.0, 6.0, 13.0, 98.0) };
                for (x, pct, nombre) in [(xs[0], self.cpu_pct, "CPU"), (xs[1], self.ram.pct, "RAM")] {
                    pon(&format!("{pct:.0} %"), caja(x - r, y - 10.0, x + r, y + 10.0), tam, 700, centro, ink(1.0));
                    pon(nombre, caja(x - r, ny, x + r, ny + 18.0), tam.min(12.5) + if chico { 1.0 } else { 0.0 }, 600, centro, ink(1.0));
                    gfx::ring(&self.d2d, &rt, &brush, self.stroke.as_ref(), Vector2 { X: x * s, Y: y * s }, r * s, grueso * s, pct, pista, gfx::level_color(pct));
                }
                if !chico {
                    let ram = format!("{:.1} de {:.0} GB", self.ram.used_gb, self.ram.total_gb).replace('.', ",");
                    pon(&ram, caja(pad, 128.0, fin, 146.0), 12.0, 500, centro, suave);
                }
            }
            Tipo::Claude => {
                let naranja = if w.claro { 0xB4502E } else { 0xFF9E7A };
                let (ty, tam, ys, t2) = if chico { (11.0, 12.5, [34.0, 74.0], 11.5) } else { (14.0, 14.0, [42.0, 98.0], 12.5) };
                pon("Claude", caja(pad, ty, fin, ty + 20.0), tam, 700, izq, gfx::hex(if fino { naranja } else { 0xD97757 }, 1.0));
                let uso = self.claude.as_ref();
                let limites = [("Sesión", "a las", uso.and_then(|u| u.session.as_ref())), ("Semana", "el", uso.and_then(|u| u.week.as_ref()))];
                if limites.iter().all(|l| l.2.is_none()) {
                    let medio = base / 2.0;
                    pon(if self.cfg.claude { "Sin datos todavía" } else { "Apagado en Configuración" }, caja(pad, medio - 10.0, fin, medio + 10.0), if chico { 11.0 } else { 12.0 }, 500, izq, suave);
                }
                for (y, (nombre, cuando, lim)) in ys.into_iter().zip(limites) {
                    let Some(l) = lim else { continue };
                    pon(nombre, caja(pad, y, fin, y + 18.0), t2, 600, izq, ink(1.0));
                    pon(&format!("{} %", l.pct), caja(pad, y, fin, y + 18.0), t2, 700, der, ink(1.0));
                    let carril = caja(pad, y + 22.0, fin, y + 28.0);
                    let barra = |r| D2D1_ROUNDED_RECT { rect: r, radiusX: 3.0 * s, radiusY: 3.0 * s };
                    let largo = ((fin - pad) * l.pct.min(100) as f32 / 100.0).max(6.0) * s;
                    if !chico {
                        pon(&format!("Se renueva {cuando} {}", l.resets), caja(pad, y + 32.0, fin, y + 48.0), 11.0, 500, izq, suave);
                    }
                    unsafe {
                        brush.SetColor(&pista);
                        rt.FillRoundedRectangle(&barra(carril), &brush);
                        brush.SetColor(&gfx::level_color(l.pct as f32));
                        rt.FillRoundedRectangle(&barra(D2D_RECT_F { right: carril.left + largo, ..carril }), &brush);
                    }
                }
            }
        }
        true
    }

    /// Avisos que mandan los propios widgets.
    pub fn widget_aviso(&mut self, que: usize, hwnd: HWND) {
        if que == QUE_FONDO {
            return self.widgets_repintar();
        }
        let Some(w) = self.widgets.iter().find(|w| w.hwnd == hwnd) else { return };
        let (tipo, r, s) = (w.tipo, w.rect(), w.escala());
        match que {
            QUE_MENU => self.widgets_menu(tipo, r, s),
            QUE_ABRIR => match tipo {
                Tipo::Reloj => apps::launch("ms-settings:dateandtime"),
                Tipo::Sistema => apps::launch("taskmgr.exe"),
                Tipo::Claude => apps::launch(super::url_uso(None)),
            },
            // Mientras se tira de la esquina se redibuja a cada salto; se guarda al soltar.
            QUE_TAMANO => {
                let lado = (r.right - r.left) as f32 / s;
                if let Some(w) = self.widgets.iter_mut().find(|w| w.hwnd == hwnd) {
                    let _ = w.glass.resize(r.right - r.left, r.bottom - r.top, redondeo(lado) * s);
                    w.pintado.clear();
                }
                self.widgets_al_dia(false);
            }
            QUE_MOVIDO => {
                let lado = ((r.right - r.left) as f32 / s).round().clamp(LADO_MIN, LADO_MAX);
                self.widgets_guardar(|t, g| {
                    if t == tipo {
                        (g.sitio, g.lado) = (Some((r.left, r.top)), lado);
                    }
                });
                self.widgets_debajo();
                // En su sitio nuevo el fondo puede ser más claro o más oscuro.
                self.widgets_repintar();
            }
            QUE_ESCALA => self.widgets_escala(),
            _ => {}
        }
    }

    /// Ha pasado a una pantalla con otra escala: mismo sitio, otro tamaño.
    fn widgets_escala(&mut self) {
        for w in &mut self.widgets {
            let s = w.escala();
            let g = TIPOS.iter().zip(&self.wid_guardado).find(|(t, _)| t.0 == w.tipo);
            let logico = g.map_or(LADO, |(_, g)| g.lado);
            let lado = (logico * s).round() as i32;
            if w.glass.size() != (lado, lado) {
                let _ = w.glass.resize(lado, lado, redondeo(logico) * s);
                w.pintado.clear();
                let _ = unsafe { SetWindowPos(w.hwnd, None, 0, 0, lado, lado, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) };
            }
        }
        self.widgets_al_dia(true);
    }

    fn widgets_guardar(&mut self, cambio: impl Fn(Tipo, &mut Guardado)) {
        for (t, g) in TIPOS.iter().zip(&mut self.wid_guardado) {
            cambio(t.0, g);
        }
        crate::config::escribir_archivo("widgets.txt", &escribir(&self.wid_guardado));
    }

    /// Posición en `TAMANOS` del widget `i` de `TIPOS` (la más parecida si se ha hecho a mano).
    pub fn widget_tamano(&self, i: usize) -> usize {
        self.wid_guardado.get(i).map_or(1, |g| tamano(g.lado))
    }

    /// Le da al widget `i` uno de los tamaños con nombre.
    pub fn widget_poner_tamano(&mut self, i: usize, n: usize) {
        let (Some(t), Some(lado)) = (TIPOS.get(i), TAMANOS.get(n).map(|t| t.1)) else { return };
        self.widgets_guardar(|x, g| {
            if x == t.0 {
                g.lado = lado;
            }
        });
        self.widgets_colocar();
    }

    /// Todos a la columna de la derecha.
    pub fn widgets_en_columna(&mut self) {
        self.widgets_guardar(|_, g| g.sitio = None);
        self.widgets_colocar();
    }

    /// Pone o quita el widget `i` de `TIPOS`.
    pub fn widget_cambiar(&mut self, i: usize) {
        let Some(t) = TIPOS.get(i) else { return };
        self.widgets_guardar(|x, g| {
            if x == t.0 {
                g.puesto = !g.puesto;
            }
        });
        // Sin ninguno no habría dónde volver a pedirlos: se apagan y se vuelve a empezar.
        if self.wid_guardado.iter().all(|g| !g.puesto) {
            self.widgets_guardar(|_, g| g.puesto = true);
            self.cfg.widgets = false;
            crate::config::save_ajustes(&self.cfg);
        }
        self.widgets_aplicar();
    }

    fn widgets_menu(&mut self, tipo: Tipo, r: RECT, s: f32) {
        let item = |id, label: &str, check| Entry::Item { id, label: label.into(), check, danger: false, glyph: None };
        let boton = |id, label: &str, glyph| Entry::Item { id, label: label.into(), check: false, danger: false, glyph: Some(glyph) };
        self.wid_menu = TIPOS.iter().position(|t| t.0 == tipo).unwrap_or(0);
        let mut e = vec![Entry::Header("Widgets del escritorio".into())];
        e.extend(TIPOS.iter().enumerate().map(|(i, t)| item(CMD_WIDGETS + i, t.2, self.hay_widget(t.0))));
        e.push(Entry::Section("Tamaño de este".into()));
        let actual = self.widget_tamano(self.wid_menu);
        e.extend(TAMANOS.iter().enumerate().map(|(i, t)| item(CMD_TAMANO + i, t.0, i == actual)));
        e.push(Entry::Separator);
        e.push(boton(CMD_ORDENAR, "Ponerlos en columna", '\u{E8CB}'));
        e.push(boton(CMD_AJUSTES, "Más opciones", '\u{E713}'));
        e.push(boton(CMD_APAGAR, "Quitar los widgets", '\u{E711}'));
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        let mon = super::monitores().into_iter().find(|m| p.x >= m.left && p.x < m.right && p.y >= m.top && p.y < m.bottom).unwrap_or(r);
        self.menu_pant = self.cur;
        menu::show(e, p.x, p.y, s, mon.left, mon.right);
    }

    pub(super) fn widgets_orden(&mut self, id: usize) {
        match id {
            CMD_ORDENAR => self.widgets_en_columna(),
            CMD_APAGAR => {
                self.cfg.widgets = false;
                crate::config::save_ajustes(&self.cfg);
                self.widgets_aplicar();
            }
            CMD_AJUSTES => {
                self.aj_pagina = super::ajustes::PAG_WIDGETS;
                self.open_settings(usize::MAX);
            }
            _ if id >= CMD_TAMANO => self.widget_poner_tamano(self.wid_menu, id - CMD_TAMANO),
            _ => self.widget_cambiar(id - CMD_WIDGETS),
        }
    }
}

/// Radio de las esquinas según el tamaño.
fn redondeo(lado: f32) -> f32 {
    RADIO * (lado / LADO).clamp(0.8, 1.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_archivo_va_y_vuelve() {
        let g = [
            Guardado { puesto: true, sitio: Some((-1200, 40)), lado: 232.0 },
            Guardado { puesto: false, sitio: None, lado: 120.0 },
            Guardado { puesto: true, sitio: None, lado: LADO },
        ];
        assert_eq!(leer(&escribir(&g)), g);
        // Vacío o con cosas raras: todos, en su columna y del tamaño normal.
        assert!(leer("reloj=si 12 x\nreloj.lado=9999\notro=no\nsin igual\n").iter().all(|g| g.puesto && g.sitio.is_none() && g.lado == LADO));
    }

    #[test]
    fn a_mano_cuenta_como_el_mas_parecido() {
        assert_eq!([112.0, 136.0, 160.0, 192.0, 208.0, 320.0].map(tamano), [0, 0, 1, 1, 2, 2]);
    }
}
