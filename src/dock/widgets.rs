//! Widgets del escritorio: reloj, CPU y RAM, y uso de Claude. Apagados de serie.
//!
//! Cada uno es una ventana de cristal que vive justo encima del escritorio, debajo de todas las
//! demás. Se mueven arrastrándolos y el clic derecho elige cuáles salen. No tienen temporizador:
//! aprovechan el del dock, y solo se repintan si cambia algo de lo que enseñan y no están tapados.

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

/// Opciones del menú: una por widget y las dos de abajo.
pub const CMD_WIDGETS: usize = 2100;
const CMD_ORDENAR: usize = CMD_WIDGETS + 8;
const CMD_APAGAR: usize = CMD_WIDGETS + 9;

const CLASS: PCWSTR = w!("LiquidShellWidget");
const LADO: f32 = 168.0;
const RADIO: f32 = 24.0;
const PAD: f32 = 16.0;
/// Hueco entre widgets y con los bordes de la pantalla.
const HUECO: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tipo {
    Reloj,
    Sistema,
    Claude,
}

/// (tipo, nombre en el archivo, nombre en el menú)
const TIPOS: [(Tipo, &str, &str); 3] = [(Tipo::Reloj, "reloj", "Reloj"), (Tipo::Sistema, "sistema", "CPU y RAM"), (Tipo::Claude, "claude", "Claude")];

/// Lo que se guarda de cada uno: si sale y dónde (sin sitio, en la columna de la derecha).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Guardado {
    puesto: bool,
    sitio: Option<(i32, i32)>,
}

fn leer(txt: &str) -> [Guardado; 3] {
    let mut g = [Guardado { puesto: true, sitio: None }; 3];
    for linea in txt.lines() {
        let Some((k, v)) = linea.split_once('=') else { continue };
        let Some(i) = TIPOS.iter().position(|t| t.1 == k.trim()) else { continue };
        let mut v = v.split_whitespace();
        g[i].puesto = v.next() != Some("no");
        g[i].sitio = v.next().and_then(|x| x.parse().ok()).zip(v.next().and_then(|y| y.parse().ok()));
    }
    g
}

fn escribir(g: &[Guardado; 3]) -> String {
    TIPOS
        .iter()
        .zip(g)
        .map(|(t, g)| {
            let sitio = g.sitio.map(|(x, y)| format!(" {x} {y}")).unwrap_or_default();
            format!("{}={}{sitio}\n", t.1, if g.puesto { "si" } else { "no" })
        })
        .collect()
}

pub struct Widget {
    tipo: Tipo,
    hwnd: HWND,
    glass: GlassWindow,
    /// Lo que enseña el dibujo actual: si no cambia, no se repinta.
    pintado: String,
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
            WM_NCHITTEST => LRESULT(HTCAPTION as isize),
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
        let guardado = leer(&crate::config::leer_archivo("widgets.txt"));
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
        }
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
            Ok(Widget { tipo, hwnd, glass, pintado: String::new() })
        }
    }

    /// Los lleva a su sitio: el guardado, si su pantalla sigue ahí, o una columna a la derecha de la
    /// principal.
    pub fn widgets_colocar(&mut self) {
        if self.widgets.is_empty() {
            return;
        }
        let guardado = leer(&crate::config::leer_archivo("widgets.txt"));
        let mon = super::monitores().first().copied().unwrap_or_default();
        let mut n = 0;
        for (t, g) in TIPOS.iter().zip(&guardado) {
            let Some(w) = self.widgets.iter_mut().find(|w| w.tipo == t.0) else { continue };
            let sitio = g.sitio.filter(|&(x, y)| !unsafe { MonitorFromPoint(POINT { x: x + 40, y: y + 40 }, MONITOR_DEFAULTTONULL) }.is_invalid());
            // Primero a su pantalla, para tomar la escala de ella.
            let (x, y) = sitio.unwrap_or((mon.right - 40, mon.top));
            let _ = unsafe { SetWindowPos(w.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
            let s = w.escala();
            let lado = (LADO * s).round() as i32;
            let (x, y) = sitio.unwrap_or_else(|| (mon.right - lado - (HUECO * s) as i32, mon.top + ((HUECO + n as f32 * (LADO + HUECO)) * s) as i32));
            if sitio.is_none() {
                n += 1;
            }
            let _ = w.glass.resize(lado, lado, RADIO * s);
            w.pintado.clear();
            let _ = unsafe { SetWindowPos(w.hwnd, None, x, y, lado, lado, SWP_NOZORDER | SWP_NOACTIVATE | if self.modo_juego { SWP_NOACTIVATE } else { SWP_SHOWWINDOW }) };
        }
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

    /// Vuelve a pintarlos enteros (cambio de tema, de color o de tarjeta gráfica).
    pub fn widgets_repintar(&mut self) {
        for w in &mut self.widgets {
            w.glass.apply_theme();
            w.pintado.clear();
        }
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
        let s = w.escala();
        let (ancho, alto) = w.glass.size();
        let Ok(dc) = w.glass.begin() else { return false };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return false };
        let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&ink(1.0), None) }) else { return false };
        unsafe { rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0))) };
        gfx::liquid_glass(&rt, ancho as f32, alto as f32, RADIO * s, s);
        let caja = |l: f32, t: f32, r: f32, b: f32| D2D_RECT_F { left: l * s, top: t * s, right: r * s, bottom: b * s };
        let (izq, centro, der) = (DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING);
        let text = &mut self.text;
        let mut pon = |t: &str, r: D2D_RECT_F, tam: f32, peso: i32, lado: DWRITE_TEXT_ALIGNMENT, c| {
            if let Some(f) = text.line(tam * s, peso, lado) {
                unsafe { brush.SetColor(&c) };
                text.draw(&rt, &f, t, r, &brush);
            }
        };
        let fin = LADO - PAD;
        match w.tipo {
            Tipo::Reloj => {
                let (dia, fecha) = self.clock.long_date.split_once(", ").unwrap_or(("", &self.clock.long_date));
                // Sin el año: «22 de diciembre».
                let fecha = fecha.rsplit_once(" de ").map_or(fecha, |f| f.0);
                pon(&mayuscula(dia), caja(PAD, 16.0, fin, 36.0), 14.0, 700, izq, gfx::acento_fino(1.0));
                pon(&self.clock.hm, caja(PAD - 2.0, 40.0, LADO - 4.0, 100.0), 50.0, 600, izq, ink(1.0));
                pon(fecha, caja(PAD, 108.0, fin, 128.0), 14.0, 600, izq, ink(1.0));
                pon(&super::calendario::pie_de_hoy(), caja(PAD, 130.0, fin, 150.0), 12.0, 500, izq, ink(0.6));
            }
            Tipo::Sistema => {
                for (x, pct, nombre) in [(46.0, self.cpu_pct, "CPU"), (122.0, self.ram.pct, "RAM")] {
                    pon(&format!("{pct:.0} %"), caja(x - 30.0, 50.0, x + 30.0, 70.0), 13.0, 700, centro, ink(1.0));
                    pon(nombre, caja(x - 30.0, 98.0, x + 30.0, 116.0), 12.5, 600, centro, ink(1.0));
                    gfx::ring(&self.d2d, &rt, &brush, self.stroke.as_ref(), Vector2 { X: x * s, Y: 60.0 * s }, 28.0 * s, 6.0 * s, pct, ink(0.14), gfx::level_color(pct));
                }
                let ram = format!("{:.1} de {:.0} GB", self.ram.used_gb, self.ram.total_gb).replace('.', ",");
                pon(&ram, caja(PAD, 128.0, fin, 146.0), 12.0, 500, centro, ink(0.6));
            }
            Tipo::Claude => {
                pon("Claude", caja(PAD, 14.0, fin, 34.0), 14.0, 700, izq, gfx::hex(0xD97757, 1.0));
                let uso = self.claude.as_ref();
                let limites = [("Sesión", "a las", uso.and_then(|u| u.session.as_ref())), ("Semana", "el", uso.and_then(|u| u.week.as_ref()))];
                if limites.iter().all(|l| l.2.is_none()) {
                    pon(if self.cfg.claude { "Sin datos todavía" } else { "Apagado en Configuración" }, caja(PAD, 72.0, fin, 92.0), 12.0, 500, izq, ink(0.6));
                }
                for (y, (nombre, cuando, lim)) in [42.0, 98.0].into_iter().zip(limites) {
                    let Some(l) = lim else { continue };
                    pon(nombre, caja(PAD, y, fin, y + 18.0), 12.5, 600, izq, ink(1.0));
                    pon(&format!("{} %", l.pct), caja(PAD, y, fin, y + 18.0), 12.5, 700, der, ink(1.0));
                    let pista = caja(PAD, y + 22.0, fin, y + 28.0);
                    let barra = |r| D2D1_ROUNDED_RECT { rect: r, radiusX: 3.0 * s, radiusY: 3.0 * s };
                    let largo = ((fin - PAD) * l.pct.min(100) as f32 / 100.0).max(6.0) * s;
                    pon(&format!("Se renueva {cuando} {}", l.resets), caja(PAD, y + 32.0, fin, y + 48.0), 11.0, 500, izq, ink(0.6));
                    unsafe {
                        brush.SetColor(&ink(0.14));
                        rt.FillRoundedRectangle(&barra(pista), &brush);
                        brush.SetColor(&gfx::level_color(l.pct as f32));
                        rt.FillRoundedRectangle(&barra(D2D_RECT_F { right: pista.left + largo, ..pista }), &brush);
                    }
                }
            }
        }
        true
    }

    /// Avisos que mandan los propios widgets.
    pub fn widget_aviso(&mut self, que: usize, hwnd: HWND) {
        let Some(w) = self.widgets.iter().find(|w| w.hwnd == hwnd) else { return };
        match que {
            QUE_MENU => self.widgets_menu(w.rect(), w.escala()),
            QUE_ABRIR => match w.tipo {
                Tipo::Reloj => apps::launch("ms-settings:dateandtime"),
                Tipo::Sistema => apps::launch("taskmgr.exe"),
                Tipo::Claude => apps::launch(super::url_uso(None)),
            },
            QUE_MOVIDO => {
                let r = w.rect();
                let tipo = w.tipo;
                self.widgets_guardar(|t, g| {
                    if t == tipo {
                        g.sitio = Some((r.left, r.top));
                    }
                });
                self.widgets_debajo();
            }
            QUE_ESCALA => self.widgets_escala(),
            _ => {}
        }
    }

    /// Ha pasado a una pantalla con otra escala: mismo sitio, otro tamaño.
    fn widgets_escala(&mut self) {
        for w in &mut self.widgets {
            let s = w.escala();
            let lado = (LADO * s).round() as i32;
            if w.glass.size() != (lado, lado) {
                let _ = w.glass.resize(lado, lado, RADIO * s);
                w.pintado.clear();
                let _ = unsafe { SetWindowPos(w.hwnd, None, 0, 0, lado, lado, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) };
            }
        }
        self.widgets_al_dia(true);
    }

    fn widgets_guardar(&self, cambio: impl Fn(Tipo, &mut Guardado)) {
        let mut g = leer(&crate::config::leer_archivo("widgets.txt"));
        for (t, g) in TIPOS.iter().zip(&mut g) {
            cambio(t.0, g);
        }
        crate::config::escribir_archivo("widgets.txt", &escribir(&g));
    }

    fn widgets_menu(&mut self, r: RECT, s: f32) {
        let mut e = vec![Entry::Header("Widgets del escritorio".into())];
        for (i, t) in TIPOS.iter().enumerate() {
            e.push(Entry::Item { id: CMD_WIDGETS + i, label: t.2.into(), check: self.hay_widget(t.0), danger: false, glyph: None });
        }
        e.push(Entry::Separator);
        e.push(Entry::Item { id: CMD_ORDENAR, label: "Ponerlos en columna".into(), check: false, danger: false, glyph: Some('\u{E8CB}') });
        e.push(Entry::Item { id: CMD_APAGAR, label: "Quitar los widgets".into(), check: false, danger: false, glyph: Some('\u{E711}') });
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        let mon = super::monitores().into_iter().find(|m| p.x >= m.left && p.x < m.right && p.y >= m.top && p.y < m.bottom).unwrap_or(r);
        self.menu_pant = self.cur;
        menu::show(e, p.x, p.y, s, mon.left, mon.right);
    }

    pub(super) fn widgets_orden(&mut self, id: usize) {
        match id {
            CMD_ORDENAR => {
                self.widgets_guardar(|_, g| g.sitio = None);
                self.widgets_colocar();
            }
            CMD_APAGAR => {
                self.cfg.widgets = false;
                crate::config::save_ajustes(&self.cfg);
            }
            _ => {
                let Some(t) = TIPOS.get(id - CMD_WIDGETS) else { return };
                let puesto = !self.hay_widget(t.0);
                self.widgets_guardar(|x, g| {
                    if x == t.0 {
                        g.puesto = puesto;
                    }
                });
                // Sin ninguno no habría dónde volver a pedirlos: se apagan y se vuelve a empezar.
                if !puesto && self.widgets.len() == 1 {
                    self.widgets_guardar(|_, g| g.puesto = true);
                    self.cfg.widgets = false;
                    crate::config::save_ajustes(&self.cfg);
                }
            }
        }
        self.widgets_aplicar();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_archivo_va_y_vuelve() {
        let g = [Guardado { puesto: true, sitio: Some((-1200, 40)) }, Guardado { puesto: false, sitio: None }, Guardado { puesto: true, sitio: None }];
        assert_eq!(leer(&escribir(&g)), g);
        // Vacío o con cosas raras: todos, en su columna.
        assert!(leer("reloj=si 12 x\notro=no\nsin igual\n").iter().all(|g| g.puesto && g.sitio.is_none()));
    }
}
