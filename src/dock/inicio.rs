//! Menú de inicio propio: se abre, se escribe y se pulsa Intro.
//!
//! - Portada: apps fijadas y últimos archivos; abajo, carpetas y botones de apagado.
//! - Al escribir: apps, acciones del equipo («apagar»), archivos recientes, cuentas («12*3,5») y,
//!   si no está, buscarlo en los archivos o en la web.
//! - «Todas las apps»: la lista entera por orden alfabético.
//!
//! En reposo no gasta nada: las apps y los recientes se leen en un hilo aparte al abrir el menú, y
//! los iconos se cargan según se ven (unos milisegundos por pasada, para que nunca se atasque).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1Bitmap,
    ID2D1DeviceContext, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, PostMessageW, SetForegroundWindow, WM_CHAR, WM_KEYDOWN, WM_MOUSEWHEEL};
use windows::core::Interface;
use windows_numerics::Vector2;

use super::{Dock, Hit, PANEL_RADIUS, PanelKind};
use crate::apps::{self, Pinned};
use crate::gfx::{self, color, hex, ink};
use crate::menu::{self, Entry};

/// Las apps y los recientes ya están leídos, o quedan iconos por cargar.
pub const WM_INICIO: u32 = 0x8000 + 15;

// Medidas (lógicas, rejilla de 4).
const ANCHO: f32 = 600.0;
const MARGEN: f32 = 20.0;
const BUSCADOR_H: f32 = 40.0;
/// Donde empieza el contenido: buscador y título de la sección.
const CUERPO: f32 = MARGEN + BUSCADOR_H + 16.0 + 32.0;
const COLS: usize = 6;
const CELDA_H: f32 = 84.0;
const DOC_H: f32 = 44.0;
const PIE_H: f32 = 56.0;
const FILA_H: f32 = 40.0;
const TITULO_H: f32 = 28.0;
const ICONO: f32 = 40.0;
/// Como mucho cuatro filas de fijadas.
const MAX_FIJAS: usize = COLS * 4;
const MAX_DOCS: usize = 6;

pub const CMD_INI: usize = 2000;
const CMD_ABRIR: usize = CMD_INI;
const CMD_FIJAR: usize = CMD_INI + 1;
const CMD_QUITAR: usize = CMD_INI + 2;
const CMD_AL_DOCK: usize = CMD_INI + 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Energia {
    Bloquear,
    Suspender,
    Reiniciar,
    Apagar,
}

impl Energia {
    const TODAS: [Energia; 4] = [Energia::Bloquear, Energia::Suspender, Energia::Reiniciar, Energia::Apagar];

    fn nombre(self) -> &'static str {
        match self {
            Energia::Bloquear => "Bloquear",
            Energia::Suspender => "Suspender",
            Energia::Reiniciar => "Reiniciar",
            Energia::Apagar => "Apagar",
        }
    }

    fn simbolo(self) -> char {
        match self {
            Energia::Bloquear => '\u{E72E}',
            Energia::Suspender => '\u{E708}',
            Energia::Reiniciar => '\u{E777}',
            Energia::Apagar => '\u{E7E8}',
        }
    }

    /// Cierra lo que tengas abierto: se pide pulsar dos veces.
    fn confirma(self) -> bool {
        matches!(self, Energia::Reiniciar | Energia::Apagar)
    }

    fn hacer(self) {
        use std::os::windows::process::CommandExt;
        match self {
            Energia::Bloquear => unsafe {
                let _ = windows::Win32::System::Shutdown::LockWorkStation();
            },
            // La llamada no vuelve hasta que el PC despierta: en un hilo aparte.
            Energia::Suspender => {
                std::thread::spawn(|| unsafe {
                    permiso_de_apagado();
                    let _ = windows::Win32::System::Power::SetSuspendState(false, false, false);
                });
            }
            // Sin forzar: una app con algo sin guardar puede pararlo, como en el menú de Windows.
            Energia::Reiniciar | Energia::Apagar => {
                let args: &[&str] = if self == Energia::Reiniciar { &["/r", "/t", "0"] } else { &["/s", "/hybrid", "/t", "0"] };
                let _ = std::process::Command::new("shutdown.exe").args(args).creation_flags(0x0800_0000).spawn();
            }
        }
    }
}

/// Windows pide este permiso para suspender; se tiene, pero viene apagado.
unsafe fn permiso_de_apagado() {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES,
        TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut t).is_err() {
            return;
        }
        let mut p = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Attributes: SE_PRIVILEGE_ENABLED, ..Default::default() }] };
        if LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut p.Privileges[0].Luid).is_ok() {
            let _ = AdjustTokenPrivileges(t, false, Some(&p), 0, None, None);
        }
        let _ = CloseHandle(t);
    }
}

const CARPETAS: [(&str, char, &str); 4] = [
    ("Descargas", '\u{E896}', "shell:Downloads"),
    ("Documentos", '\u{E8A5}', "shell:Personal"),
    ("Imágenes", '\u{E8B9}', "shell:My Pictures"),
    ("Escritorio", '\u{E7F4}', "shell:Desktop"),
];

/// Zonas pulsables del menú.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zona {
    Fija(usize),
    Doc(usize),
    /// Fila de los resultados o de «Todas las apps».
    Fila(usize),
    Todas,
    Carpeta(usize),
    Configuracion,
    Energia(Energia),
}

#[derive(Clone, Debug)]
struct App {
    nombre: String,
    /// Lo que se abre: `shell:AppsFolder\<id>`.
    abre: String,
    /// Nombre sin acentos ni mayúsculas, para buscar.
    busca: String,
}

#[derive(Clone, Debug)]
struct Doc {
    nombre: String,
    ruta: String,
    busca: String,
}

#[derive(Default)]
struct Datos {
    apps: Vec<App>,
    docs: Vec<Doc>,
}

#[derive(Clone, Debug, PartialEq)]
enum Fila {
    Letra(char),
    App(usize),
    Doc(usize),
    Energia(Energia),
    Calculo(String),
    Archivos,
    Web,
}

impl Fila {
    fn alto(&self) -> f32 {
        if matches!(self, Fila::Letra(_)) { TITULO_H } else { FILA_H }
    }
}

#[derive(Default)]
pub struct Inicio {
    apps: Vec<App>,
    docs: Vec<Doc>,
    /// (lo que se abre, nombre)
    fijas: Vec<(String, String)>,
    texto: String,
    todas: bool,
    filas: Vec<Fila>,
    sel: usize,
    scroll: f32,
    confirmar: Option<Energia>,
    leido: Arc<Mutex<Option<Datos>>>,
    leyendo: bool,
    iconos: HashMap<String, Option<ID2D1Bitmap>>,
    /// App del menú del clic derecho: (lo que se abre, nombre).
    menu: Option<(String, String)>,
}

impl Inicio {
    pub fn soltar_iconos(&mut self) {
        self.iconos.clear();
    }

    /// Se ve la lista (resultados o todas las apps) en vez de la portada.
    fn lista(&self) -> bool {
        self.todas || !self.texto.trim().is_empty()
    }

    fn rehacer_filas(&mut self) {
        self.filas = if self.texto.trim().is_empty() {
            if self.todas { alfabetico(&self.apps) } else { Vec::new() }
        } else {
            buscar(&self.texto, &self.apps, &self.docs)
        };
        self.scroll = 0.0;
        self.sel = self.filas.iter().position(|f| !matches!(f, Fila::Letra(_))).unwrap_or(0);
    }

    fn es_fija(&self, abre: &str, nombre: &str) -> bool {
        self.fijas.iter().any(|(a, n)| a.eq_ignore_ascii_case(abre) || n == nombre)
    }

    /// Y (lógica, dentro de la lista) de una fila.
    fn y_fila(&self, n: usize) -> f32 {
        self.filas.iter().take(n).map(Fila::alto).sum()
    }
}

// ---------------------------------------------------------------------------------------------
// Búsqueda y cuentas (sin Windows: se prueban con `cargo test`)
// ---------------------------------------------------------------------------------------------

/// Minúsculas y sin acentos: «Música» se encuentra con «musica».
fn normalizar(t: &str) -> String {
    t.trim()
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Lo bien que encaja `q` en un nombre (menos es mejor): empieza por ello, empieza una palabra, lo
/// contiene, o son las iniciales («vsc» = Visual Studio Code).
fn puntuar(q: &str, nombre: &str) -> Option<u32> {
    let palabras = || nombre.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty());
    let base = if nombre.starts_with(q) {
        0
    } else if palabras().any(|p| p.starts_with(q)) || nombre.contains(&format!(" {q}")) {
        1
    } else if nombre.contains(q) {
        2
    } else if q.len() > 1 && palabras().filter_map(|p| p.chars().next()).collect::<String>().starts_with(q) {
        3
    } else {
        return None;
    };
    // Los desinstaladores, siempre al final.
    let quita = nombre.starts_with("desinstal") || nombre.starts_with("uninstall");
    Some(base + if quita { 10 } else { 0 })
}

fn mejores<'a>(q: &str, nombres: impl Iterator<Item = &'a str>, max: usize) -> Vec<usize> {
    let mut v: Vec<(u32, usize, usize)> = nombres.enumerate().filter_map(|(i, n)| puntuar(q, n).map(|p| (p, n.len(), i))).collect();
    v.sort_unstable();
    v.into_iter().take(max).map(|(_, _, i)| i).collect()
}

fn buscar(texto: &str, apps: &[App], docs: &[Doc]) -> Vec<Fila> {
    let q = normalizar(texto);
    let mut out = Vec::new();
    if let Some(r) = calcular(texto) {
        out.push(Fila::Calculo(r));
    }
    out.extend(mejores(&q, apps.iter().map(|a| a.busca.as_str()), 8).into_iter().map(Fila::App));
    if q.len() > 2 {
        // Detrás de las apps: que un Intro rápido no apague el PC.
        out.extend(Energia::TODAS.into_iter().filter(|e| normalizar(e.nombre()).starts_with(&q)).map(Fila::Energia));
    }
    out.extend(mejores(&q, docs.iter().map(|d| d.busca.as_str()), 5).into_iter().map(Fila::Doc));
    out.push(Fila::Archivos);
    out.push(Fila::Web);
    out
}

/// Todas las apps, con su letra delante de cada grupo.
fn alfabetico(apps: &[App]) -> Vec<Fila> {
    let mut out = Vec::new();
    let mut letra = None;
    for (i, a) in apps.iter().enumerate() {
        let c = a.busca.chars().next().filter(|c| c.is_alphabetic()).map(|c| c.to_uppercase().next().unwrap_or(c)).unwrap_or('#');
        if letra != Some(c) {
            letra = Some(c);
            out.push(Fila::Letra(c));
        }
        out.push(Fila::App(i));
    }
    out
}

/// Resuelve una cuenta sencilla (+ − × ÷ ^ %, paréntesis y coma decimal). `None` si no es una cuenta.
fn calcular(t: &str) -> Option<String> {
    let c: Vec<char> = t.chars().filter(|c| !c.is_whitespace()).map(|c| match c {
        ',' => '.',
        '×' | 'x' | 'X' => '*',
        '÷' | ':' => '/',
        '−' => '-',
        c => c,
    }).collect();
    // Tiene que haber una operación entre dos cosas: «7» o «-5» no son cuentas.
    if c.len() > 200 || !c.iter().skip(1).any(|x| "+-*/^%".contains(*x)) || !c.iter().any(char::is_ascii_digit) {
        return None;
    }
    let mut p = Cuenta { c, i: 0, hondo: 0 };
    let v = p.suma()?;
    if p.i != p.c.len() || !v.is_finite() {
        return None;
    }
    let mut s = format!("{v:.8}");
    if s.contains('.') {
        s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
    }
    Some(if s == "-0" { "0".into() } else { s.replace('.', ",") })
}

struct Cuenta {
    c: Vec<char>,
    i: usize,
    hondo: u32,
}

impl Cuenta {
    fn sigue(&mut self, op: &[char]) -> Option<char> {
        let x = self.c.get(self.i).copied().filter(|x| op.contains(x))?;
        self.i += 1;
        Some(x)
    }

    fn suma(&mut self) -> Option<f64> {
        let mut v = self.producto()?;
        while let Some(op) = self.sigue(&['+', '-']) {
            let b = self.producto()?;
            v = if op == '+' { v + b } else { v - b };
        }
        Some(v)
    }

    fn producto(&mut self) -> Option<f64> {
        let mut v = self.signo()?;
        while let Some(op) = self.sigue(&['*', '/']) {
            let b = self.signo()?;
            v = if op == '*' { v * b } else { v / b };
        }
        Some(v)
    }

    /// El signo va por fuera de la potencia: -2^2 = -4.
    fn signo(&mut self) -> Option<f64> {
        if self.hondo > 60 {
            return None;
        }
        if self.sigue(&['-']).is_some() {
            self.hondo += 1;
            let v = self.signo().map(|v| -v);
            self.hondo -= 1;
            return v;
        }
        let base = self.numero()?;
        if self.sigue(&['^']).is_some() {
            self.hondo += 1;
            let e = self.signo();
            self.hondo -= 1;
            return Some(base.powf(e?));
        }
        Some(base)
    }

    fn numero(&mut self) -> Option<f64> {
        let mut v = if self.sigue(&['(']).is_some() {
            self.hondo += 1;
            let v = self.suma()?;
            self.hondo -= 1;
            self.sigue(&[')'])?;
            v
        } else {
            let ini = self.i;
            while self.c.get(self.i).is_some_and(|x| x.is_ascii_digit() || *x == '.') {
                self.i += 1;
            }
            self.c[ini..self.i].iter().collect::<String>().parse().ok()?
        };
        while self.sigue(&['%']).is_some() {
            v /= 100.0; // «200*15%» = 30
        }
        Some(v)
    }
}

// ---------------------------------------------------------------------------------------------
// Lectura de apps y archivos recientes (en un hilo aparte)
// ---------------------------------------------------------------------------------------------

/// Las mismas apps que el menú Inicio de Windows (carpeta `shell:AppsFolder`).
fn leer_apps() -> windows::core::Result<Vec<App>> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };
    use windows::core::w;
    let mut out: Vec<App> = Vec::new();
    unsafe {
        let texto = |it: &IShellItem, que: SIGDN| -> Option<String> {
            let p = it.GetDisplayName(que).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s.filter(|s| !s.trim().is_empty())
        };
        let carpeta: IShellItem = SHCreateItemFromParsingName(w!("shell:AppsFolder"), None)?;
        let lista: IEnumShellItems = carpeta.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut uno = [None];
            let mut n = 0u32;
            if lista.Next(&mut uno, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(it) = uno[0].take() else { break };
            if let (Some(nombre), Some(id)) = (texto(&it, SIGDN_NORMALDISPLAY), texto(&it, SIGDN_PARENTRELATIVEPARSING)) {
                out.push(App { busca: normalizar(&nombre), nombre, abre: format!("shell:AppsFolder\\{id}") });
            }
        }
    }
    out.sort_by(|a, b| a.busca.cmp(&b.busca));
    Ok(out)
}

/// Últimos archivos abiertos, del más nuevo al más viejo (los accesos de «Recientes» de Windows).
fn leer_docs() -> Vec<Doc> {
    let dir = std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Recent");
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<_> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    v.sort_unstable_by(|a, b| b.cmp(a));
    let mut out: Vec<Doc> = Vec::new();
    for (_, lnk) in v.into_iter().take(80) {
        let Some(ruta) = apps::resolve_lnk(&lnk).and_then(|l| l.target) else { continue };
        // Lo que está en la red no se comprueba (un equipo apagado tarda segundos en contestar).
        let red = ruta.starts_with(r"\\");
        let p = std::path::Path::new(&ruta);
        if !red && !p.is_file() || out.iter().any(|d| d.ruta.eq_ignore_ascii_case(&ruta)) {
            continue;
        }
        let Some(nombre) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        out.push(Doc { busca: normalizar(&nombre), nombre, ruta });
        if out.len() >= 30 {
            break;
        }
    }
    out
}

/// «Escritorio», «Descargas»…: la carpeta donde está un archivo.
fn carpeta_de(ruta: &str) -> String {
    let n = std::path::Path::new(ruta).parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match n.as_str() {
        "Downloads" => "Descargas".into(),
        "Desktop" => "Escritorio".into(),
        "Documents" => "Documentos".into(),
        "Pictures" => "Imágenes".into(),
        _ => n,
    }
}

// ---------------------------------------------------------------------------------------------
// Menú
// ---------------------------------------------------------------------------------------------

impl Dock {
    fn inicio_visible(&self) -> bool {
        self.panel.visible() && self.panel_kind == Some(PanelKind::Inicio)
    }

    pub(super) fn abrir_inicio(&mut self) {
        if !self.inicio_visible() {
            let del_dock = || self.pinned.iter().map(|p| (p.launch.clone(), p.name.clone())).collect();
            let mut fijas = crate::config::load_inicio().unwrap_or_else(del_dock);
            fijas.truncate(MAX_FIJAS);
            let i = &mut self.ini;
            i.fijas = fijas;
            i.texto.clear();
            i.todas = false;
            i.confirmar = None;
            i.rehacer_filas();
            self.inicio_leer();
        }
        self.open_panel(PanelKind::Inicio, usize::MAX);
    }

    /// Lee apps y recientes en un hilo; al acabar avisa con `WM_INICIO`. Mientras, vale lo anterior.
    fn inicio_leer(&mut self) {
        if std::mem::replace(&mut self.ini.leyendo, true) {
            return;
        }
        let (hwnd, hueco) = (self.main_hwnd.0 as isize, self.ini.leido.clone());
        std::thread::spawn(move || unsafe {
            use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let datos = Datos { apps: leer_apps().unwrap_or_default(), docs: leer_docs() };
            if let Ok(mut g) = hueco.lock() {
                *g = Some(datos);
            }
            let _ = PostMessageW(Some(HWND(hwnd as _)), WM_INICIO, WPARAM(0), LPARAM(0));
            if com {
                CoUninitialize();
            }
        });
    }

    /// Llegaron los datos, o toca seguir cargando iconos.
    pub fn inicio_datos(&mut self) {
        let nuevos = self.ini.leido.lock().ok().and_then(|mut g| g.take());
        if let Some(d) = nuevos {
            let i = &mut self.ini;
            i.leyendo = false;
            // Si Windows no contesta, mejor la lista de antes que ninguna.
            if !d.apps.is_empty() {
                i.apps = d.apps;
            }
            i.docs = d.docs;
            i.rehacer_filas();
        }
        if self.inicio_visible() {
            self.draw_panel();
        }
    }

    /// Cerrado: se sueltan los iconos que solo salían en las listas.
    pub(super) fn inicio_cerrado(&mut self) {
        let i = &mut self.ini;
        let portada: Vec<&str> = i.fijas.iter().map(|f| f.0.as_str()).chain(i.docs.iter().take(MAX_DOCS).map(|d| d.ruta.as_str())).collect();
        i.iconos.retain(|k, _| portada.contains(&k.as_str()));
        i.confirmar = None;
    }

    fn inicio_filas_fijas(&self) -> usize {
        self.ini.fijas.len().div_ceil(COLS).clamp(2, MAX_FIJAS / COLS)
    }

    pub(super) fn inicio_tam(&self) -> (f32, f32) {
        let portada = self.inicio_filas_fijas() as f32 * CELDA_H + 8.0 + TITULO_H + (MAX_DOCS / 2) as f32 * DOC_H;
        (ANCHO, CUERPO + portada + 12.0 + PIE_H)
    }

    /// Alto (lógico) de la zona de la lista.
    fn inicio_alto_lista(&self) -> f32 {
        self.inicio_tam().1 - CUERPO - PIE_H - 12.0
    }

    // -----------------------------------------------------------------------------------------
    // Teclado y ratón
    // -----------------------------------------------------------------------------------------

    pub fn panel_tecla(&mut self, msg: u32, v: usize) {
        if !self.inicio_visible() {
            return;
        }
        self.ini.confirmar = self.ini.confirmar.filter(|_| msg == WM_CHAR && v == 0x0D);
        match msg {
            WM_CHAR => {
                let i = &mut self.ini;
                match v {
                    0x0D => return self.inicio_intro(),
                    0x08 => {
                        // Borrar con el texto vacío vuelve de «Todas las apps» a la portada.
                        if i.texto.pop().is_none() {
                            i.todas = false;
                        }
                    }
                    0x7F => i.texto.clear(), // Ctrl+Retroceso
                    0x16 => {
                        if let Some(t) = super::island::read_clipboard(self.main_hwnd) {
                            i.texto.extend(t.lines().next().unwrap_or("").chars().filter(|c| !c.is_control()).take(120));
                        }
                    }
                    _ => match char::from_u32(v as u32).filter(|c| !c.is_control()) {
                        Some(c) if i.texto.chars().count() < 120 => i.texto.push(c),
                        _ => return,
                    },
                }
                self.ini.rehacer_filas();
            }
            WM_KEYDOWN => {
                let paso: isize = match v {
                    0x26 => -1,
                    0x28 => 1,
                    0x21 => -8,
                    0x22 => 8,
                    _ => return,
                };
                if !self.ini.lista() {
                    self.ini.todas = true;
                    self.ini.rehacer_filas();
                } else {
                    self.inicio_mover(paso);
                }
            }
            WM_MOUSEWHEEL => {
                let giro = v as isize as f32 / 120.0;
                self.inicio_desplazar(self.ini.scroll - giro * FILA_H * 3.0);
            }
            _ => return,
        }
        self.draw_panel();
    }

    /// Mueve la selección `paso` filas (sin contar las letras) y la deja a la vista.
    fn inicio_mover(&mut self, paso: isize) {
        let validas: Vec<usize> = (0..self.ini.filas.len()).filter(|&n| !matches!(self.ini.filas[n], Fila::Letra(_))).collect();
        let Some(p) = validas.iter().position(|&n| n == self.ini.sel) else { return };
        let n = validas[(p as isize + paso).clamp(0, validas.len() as isize - 1) as usize];
        self.ini.sel = n;
        let (y, alto) = (self.ini.y_fila(n), self.inicio_alto_lista());
        // La primera deja ver también la letra de encima.
        let arriba = if n > 0 && matches!(self.ini.filas[n - 1], Fila::Letra(_)) { y - TITULO_H } else { y };
        self.inicio_desplazar(self.ini.scroll.min(arriba).max(y + FILA_H - alto));
    }

    fn inicio_desplazar(&mut self, y: f32) {
        let max = (self.ini.y_fila(usize::MAX) - self.inicio_alto_lista()).max(0.0);
        self.ini.scroll = y.clamp(0.0, max);
    }

    /// El ratón entra en una zona: en la lista, la selección le sigue.
    pub(super) fn inicio_encima(&mut self, z: Zona) {
        if let Zona::Fila(n) = z {
            self.ini.sel = n;
        }
        if !matches!(z, Zona::Energia(_)) {
            self.ini.confirmar = None;
        }
    }

    fn inicio_intro(&mut self) {
        if self.ini.lista() && !self.ini.filas.is_empty() {
            self.inicio_pulsar(Zona::Fila(self.ini.sel));
        }
    }

    fn inicio_abrir(&mut self, que: &str) {
        self.panel.hide();
        self.inicio_cerrado();
        apps::launch(que);
    }

    pub(super) fn inicio_pulsar(&mut self, z: Zona) {
        match z {
            Zona::Fija(n) => {
                if let Some((abre, _)) = self.ini.fijas.get(n).cloned() {
                    self.inicio_abrir(&abre);
                }
            }
            Zona::Doc(n) => {
                if let Some(d) = self.ini.docs.get(n).cloned() {
                    self.inicio_abrir(&d.ruta);
                }
            }
            Zona::Carpeta(n) => self.inicio_abrir(CARPETAS[n].2),
            Zona::Configuracion => {
                self.panel.hide();
                self.inicio_cerrado();
                self.panel_action(Hit::OpenSettings, false, false);
            }
            Zona::Todas => {
                self.ini.todas = !self.ini.todas;
                self.ini.rehacer_filas();
                self.draw_panel();
            }
            Zona::Energia(e) => {
                if e.confirma() && self.ini.confirmar != Some(e) {
                    self.ini.confirmar = Some(e);
                    return self.draw_panel();
                }
                self.panel.hide();
                self.inicio_cerrado();
                e.hacer();
            }
            Zona::Fila(n) => match self.ini.filas.get(n).cloned() {
                Some(Fila::App(a)) => {
                    if let Some(a) = self.ini.apps.get(a).cloned() {
                        self.inicio_abrir(&a.abre);
                    }
                }
                Some(Fila::Doc(d)) => self.inicio_pulsar(Zona::Doc(d)),
                Some(Fila::Energia(e)) => self.inicio_pulsar(Zona::Energia(e)),
                Some(Fila::Calculo(r)) => {
                    super::island::write_clipboard(self.main_hwnd, &r);
                    self.panel.hide();
                }
                Some(Fila::Archivos) => {
                    let q = codificar(self.ini.texto.trim());
                    self.inicio_abrir(&format!("search-ms:query={q}"));
                }
                Some(Fila::Web) => {
                    let q = codificar(self.ini.texto.trim());
                    self.inicio_abrir(&format!("https://www.google.com/search?q={q}"));
                }
                Some(Fila::Letra(_)) | None => {}
            },
        }
    }

    /// Clic derecho en una app: abrir, fijar o quitar.
    pub(super) fn inicio_menu(&mut self, z: Zona, x: i32, y: i32) {
        let app = match z {
            Zona::Fija(n) => self.ini.fijas.get(n).cloned(),
            Zona::Fila(n) => match self.ini.filas.get(n) {
                Some(Fila::App(a)) => self.ini.apps.get(*a).map(|a| (a.abre.clone(), a.nombre.clone())),
                _ => None,
            },
            _ => None,
        };
        let Some((abre, nombre)) = app else { return };
        let fila = |id: usize, label: &str, glyph: char| Entry::Item { id, label: label.to_string(), check: false, danger: false, glyph: Some(glyph) };
        let mut e = vec![Entry::Header(nombre.clone()), fila(CMD_ABRIR, "Abrir", '\u{E8A7}')];
        if self.ini.es_fija(&abre, &nombre) {
            e.push(fila(CMD_QUITAR, "Quitar de Inicio", '\u{E77A}'));
        } else if self.ini.fijas.len() < MAX_FIJAS {
            e.push(fila(CMD_FIJAR, "Fijar en Inicio", '\u{E718}'));
        }
        if !self.pinned.iter().any(|p| p.launch.eq_ignore_ascii_case(&abre) || p.name == nombre) {
            e.push(fila(CMD_AL_DOCK, "Fijar en el dock", '\u{E718}'));
        }
        self.ini.menu = Some((abre, nombre));
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.panel.hwnd, &mut r);
        }
        let mon = self.monitor_rect();
        self.menu_pant = self.cur;
        crate::panel::mantener_con_menu();
        menu::show(e, r.left + x, r.top + y, self.scale_dpi, mon.left, mon.right);
    }

    pub(super) fn inicio_orden(&mut self, id: usize) {
        let Some((abre, nombre)) = self.ini.menu.take() else { return };
        match id {
            CMD_ABRIR => return self.inicio_abrir(&abre),
            CMD_FIJAR => self.ini.fijas.push((abre, nombre)),
            CMD_QUITAR => self.ini.fijas.retain(|(a, n)| !a.eq_ignore_ascii_case(&abre) && *n != nombre),
            CMD_AL_DOCK => {
                // El id de una app de la Store o de escritorio registrada es su AUMID; el de las
                // demás es la ruta de su .exe, que es como el dock reconoce sus ventanas.
                let id = abre.trim_start_matches("shell:AppsFolder\\").to_string();
                let exe = ruta_conocida(&id).filter(|r| r.to_lowercase().ends_with(".exe"));
                self.pinned.push(Pinned {
                    name: nombre,
                    launch: abre.clone(),
                    icon_source: abre,
                    aumid: exe.is_none().then_some(id),
                    target_exe: exe.map(|e| e.to_lowercase()),
                });
                crate::config::save_pins(&self.pinned);
                self.rebuild_items();
            }
            _ => return,
        }
        if id != CMD_AL_DOCK {
            crate::config::save_inicio(&self.ini.fijas);
        }
        if self.inicio_visible() {
            unsafe {
                let _ = SetForegroundWindow(self.panel.hwnd);
            }
            self.resize_panel();
            self.draw_panel();
        }
    }

    // -----------------------------------------------------------------------------------------
    // Dibujo
    // -----------------------------------------------------------------------------------------

    /// Icono de una app o archivo. Cargarlos cuesta: pasado `limite`, se dejan para la siguiente
    /// pasada (`falta`).
    fn inicio_icono(&mut self, dc: &ID2D1DeviceContext, brush: &ID2D1SolidColorBrush, que: &str, r: D2D_RECT_F, limite: Instant, falta: &mut bool) {
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        if !self.ini.iconos.contains_key(que) {
            if Instant::now() < limite {
                let px = (ICONO * self.scale_dpi).round() as i32;
                let b = self.icons.get(que, px).and_then(|w| unsafe { rt.CreateBitmapFromWicBitmap(&w, None).ok() });
                self.ini.iconos.insert(que.to_string(), b);
            } else {
                *falta = true;
            }
        }
        unsafe {
            match self.ini.iconos.get(que) {
                Some(Some(b)) => dc.DrawBitmap(b, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None),
                _ => {
                    let radio = (r.right - r.left) * 0.24;
                    brush.SetColor(&ink(0.10));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radio, radiusY: radio }, brush);
                }
            }
        }
    }

    /// Casilla redonda del pie. Devuelve si el ratón está encima.
    fn inicio_boton(&mut self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, g: char, z: Zona) -> bool {
        let s = self.scale_dpi;
        let radio = 18.0 * s;
        let r = D2D_RECT_F { left: cx - radio, top: cy - radio, right: cx + radio, bottom: cy + radio };
        self.hits.push((r, Hit::Ini(z)));
        let encima = self.panel_hover == Some(Hit::Ini(z));
        let aviso = matches!(z, Zona::Energia(e) if self.ini.confirmar == Some(e));
        unsafe {
            brush.SetColor(&if aviso { hex(0xFF453A, 0.90) } else { ink(if encima { 0.18 } else { 0.08 }) });
            rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: radio, radiusY: radio }, brush);
            brush.SetColor(&if aviso { color(1.0, 1.0, 1.0, 1.0) } else { ink(if encima { 1.0 } else { 0.80 }) });
        }
        self.glyph(rt, brush, g, r, 15.0 * s);
        encima
    }

    pub(super) fn draw_inicio_panel(&mut self) {
        let (pw, ph) = self.panel.glass.size();
        let Ok(dc) = self.panel.glass.begin() else { return };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let s = self.scale_dpi;
        let (w, h) = (pw as f32, ph as f32);
        let (l, r) = (MARGEN * s, w - MARGEN * s);
        let (fg, suave) = (ink(1.0), ink(0.55));
        let limite = Instant::now() + Duration::from_millis(12);
        let mut falta = false;
        let brush = unsafe {
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            gfx::liquid_glass(&rt, w, h, PANEL_RADIUS * s, s);
            let Ok(b) = rt.CreateSolidColorBrush(&fg, None) else { return };
            b
        };

        // Buscador
        let caja = D2D_RECT_F { left: l, top: MARGEN * s, right: r, bottom: (MARGEN + BUSCADOR_H) * s };
        unsafe {
            let rr = D2D1_ROUNDED_RECT { rect: caja, radiusX: BUSCADOR_H / 2.0 * s, radiusY: BUSCADOR_H / 2.0 * s };
            brush.SetColor(&ink(0.09));
            rt.FillRoundedRectangle(&rr, &brush);
            brush.SetColor(&ink(0.16));
            rt.DrawRoundedRectangle(&rr, &brush, 1.0 * s, None);
            brush.SetColor(&ink(0.70));
        }
        self.glyph(&rt, &brush, '\u{E721}', D2D_RECT_F { left: l + 8.0 * s, right: l + 40.0 * s, ..caja }, 15.0 * s);
        let campo = D2D_RECT_F { left: l + 44.0 * s, right: r - 16.0 * s, ..caja };
        let texto = self.ini.texto.clone();
        if let Some(f) = self.text.line(14.5 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
            let ancho = if texto.is_empty() { 0.0 } else { self.text.measure(&f, &texto, 10_000.0).0 };
            let hueco = campo.right - campo.left;
            unsafe {
                rt.PushAxisAlignedClip(&campo, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                if texto.is_empty() {
                    brush.SetColor(&ink(0.50));
                    self.text.draw(&rt, &f, "Busca apps y archivos, o escribe una cuenta", D2D_RECT_F { left: campo.left + 6.0 * s, ..campo }, &brush);
                }
                // Si el texto no cabe, se ve el final, que es donde se escribe.
                let x = campo.left - (ancho + 4.0 * s - hueco).max(0.0);
                brush.SetColor(&fg);
                self.text.draw(&rt, &f, &texto, D2D_RECT_F { left: x, right: x + ancho + 8.0 * s, ..campo }, &brush);
                let cur = x + ancho + 1.0 * s;
                brush.SetColor(&hex(0x4FC3FF, 1.0));
                rt.FillRectangle(&D2D_RECT_F { left: cur, top: caja.top + 11.0 * s, right: cur + 1.5 * s, bottom: caja.bottom - 11.0 * s }, &brush);
                rt.PopAxisAlignedClip();
            }
        }

        // Título de la sección y botón de «Todas las apps»
        let ty = (MARGEN + BUSCADOR_H + 16.0) * s;
        let titulo = D2D_RECT_F { left: l + 4.0 * s, top: ty, right: r, bottom: ty + 24.0 * s };
        let buscando = !texto.trim().is_empty();
        let nombre = if buscando { "Resultados" } else if self.ini.todas { "Todas las apps" } else { "Fijadas" };
        self.label(&rt, &brush, nombre, titulo, 13.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
        if !buscando {
            let (t, ancho) = if self.ini.todas { ("Volver", 68.0) } else { ("Todas las apps", 116.0) };
            let b = D2D_RECT_F { left: r - ancho * s, ..titulo };
            self.hits.push((b, Hit::Ini(Zona::Todas)));
            let encima = self.panel_hover == Some(Hit::Ini(Zona::Todas));
            unsafe {
                brush.SetColor(&ink(if encima { 0.18 } else { 0.09 }));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: b, radiusX: 12.0 * s, radiusY: 12.0 * s }, &brush);
            }
            self.label(&rt, &brush, t, b, 12.0, 600, DWRITE_TEXT_ALIGNMENT_CENTER, fg);
        }

        if self.ini.lista() {
            self.inicio_lista(&dc, &rt, &brush, l, r, limite, &mut falta);
        } else {
            self.inicio_portada(&dc, &rt, &brush, l, r, limite, &mut falta);
        }

        // Pie: carpetas a la izquierda, equipo a la derecha y, entre medias, el nombre del botón.
        let py = h - PIE_H * s;
        unsafe {
            brush.SetColor(&ink(0.10));
            rt.DrawLine(Vector2 { X: l, Y: py.round() + 0.5 }, Vector2 { X: r, Y: py.round() + 0.5 }, &brush, 1.0, None);
        }
        let cy = py + PIE_H / 2.0 * s;
        let mut rotulo = String::new();
        for (n, (t, g, _)) in CARPETAS.into_iter().enumerate() {
            if self.inicio_boton(&rt, &brush, l + (18.0 + n as f32 * 44.0) * s, cy, g, Zona::Carpeta(n)) {
                rotulo = t.to_string();
            }
        }
        let mut derecha = vec![(Zona::Configuracion, '\u{E713}', "Configuración de liquid-shell")];
        derecha.extend(Energia::TODAS.map(|e| (Zona::Energia(e), e.simbolo(), e.nombre())));
        let n_der = derecha.len();
        for (n, (z, g, t)) in derecha.into_iter().enumerate() {
            if self.inicio_boton(&rt, &brush, r - (18.0 + (n_der - 1 - n) as f32 * 44.0) * s, cy, g, z) {
                rotulo = t.to_string();
            }
        }
        if let Some(e) = self.ini.confirmar {
            rotulo = format!("Pulsa otra vez para {}", e.nombre().to_lowercase());
        }
        let medio = D2D_RECT_F { left: l + 172.0 * s, top: py, right: r - 220.0 * s, bottom: h };
        self.label(&rt, &brush, &rotulo, medio, 11.5, 600, DWRITE_TEXT_ALIGNMENT_CENTER, suave);

        if falta {
            unsafe {
                let _ = PostMessageW(Some(self.main_hwnd), WM_INICIO, WPARAM(0), LPARAM(0));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn inicio_portada(&mut self, dc: &ID2D1DeviceContext, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, l: f32, r: f32, limite: Instant, falta: &mut bool) {
        let s = self.scale_dpi;
        let (fg, suave) = (ink(1.0), ink(0.55));
        let y0 = CUERPO * s;
        let cw = (r - l) / COLS as f32;
        let fijas = self.ini.fijas.clone();
        for (n, (abre, nombre)) in fijas.iter().enumerate() {
            let (x, y) = (l + (n % COLS) as f32 * cw, y0 + (n / COLS) as f32 * CELDA_H * s);
            let celda = D2D_RECT_F { left: x, top: y, right: x + cw, bottom: y + (CELDA_H - 4.0) * s };
            let z = Hit::Ini(Zona::Fija(n));
            self.hits.push((celda, z));
            self.hover_fill(rt, brush, z, celda, 12.0 * s);
            let lado = (ICONO * s).round();
            let (ix, iy) = ((x + (cw - lado) / 2.0).round(), (y + 8.0 * s).round());
            self.inicio_icono(dc, brush, abre, D2D_RECT_F { left: ix, top: iy, right: ix + lado, bottom: iy + lado }, limite, falta);
            if let Some(f) = self.text.line(11.5 * s, 500, DWRITE_TEXT_ALIGNMENT_CENTER) {
                unsafe { brush.SetColor(&fg) };
                self.text.draw(rt, &f, nombre, D2D_RECT_F { left: x + 4.0 * s, top: y + 52.0 * s, right: x + cw - 4.0 * s, bottom: y + 74.0 * s }, brush);
            }
        }
        if fijas.is_empty() {
            let hueco = D2D_RECT_F { left: l, top: y0, right: r, bottom: y0 + CELDA_H * s };
            self.label(rt, brush, "Clic derecho en una app de «Todas las apps» para fijarla aquí", hueco, 12.5, 500, DWRITE_TEXT_ALIGNMENT_CENTER, suave);
        }

        let ry = y0 + (self.inicio_filas_fijas() as f32 * CELDA_H + 8.0) * s;
        let titulo = D2D_RECT_F { left: l + 4.0 * s, top: ry, right: r, bottom: ry + 24.0 * s };
        self.label(rt, brush, "Recientes", titulo, 13.5, 700, DWRITE_TEXT_ALIGNMENT_LEADING, fg);
        let docs: Vec<Doc> = self.ini.docs.iter().take(MAX_DOCS).cloned().collect();
        let dy = ry + TITULO_H * s;
        if docs.is_empty() {
            let t = if self.ini.leyendo { "Buscando tus archivos…" } else { "Aquí saldrán los últimos archivos que abras" };
            self.label(rt, brush, t, D2D_RECT_F { left: l, top: dy, right: r, bottom: dy + DOC_H * s }, 12.5, 500, DWRITE_TEXT_ALIGNMENT_CENTER, suave);
        }
        let dw = (r - l) / 2.0;
        for (n, d) in docs.iter().enumerate() {
            let (x, y) = (l + (n % 2) as f32 * dw, dy + (n / 2) as f32 * DOC_H * s);
            let celda = D2D_RECT_F { left: x, top: y, right: x + dw - 4.0 * s, bottom: y + (DOC_H - 4.0) * s };
            let z = Hit::Ini(Zona::Doc(n));
            self.hits.push((celda, z));
            self.hover_fill(rt, brush, z, celda, 10.0 * s);
            let lado = (24.0 * s).round();
            let (ix, iy) = ((x + 8.0 * s).round(), ((celda.top + celda.bottom - lado) / 2.0).round());
            self.inicio_icono(dc, brush, &d.ruta, D2D_RECT_F { left: ix, top: iy, right: ix + lado, bottom: iy + lado }, limite, falta);
            let tx = D2D_RECT_F { left: x + 42.0 * s, right: celda.right - 8.0 * s, ..celda };
            if let Some(f) = self.text.line(12.5 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING) {
                unsafe { brush.SetColor(&fg) };
                self.text.draw(rt, &f, &d.nombre, D2D_RECT_F { top: y + 4.0 * s, bottom: y + 21.0 * s, ..tx }, brush);
            }
            if let Some(f) = self.text.line(11.0 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
                unsafe { brush.SetColor(&suave) };
                self.text.draw(rt, &f, &carpeta_de(&d.ruta), D2D_RECT_F { top: y + 20.0 * s, bottom: y + 36.0 * s, ..tx }, brush);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn inicio_lista(&mut self, dc: &ID2D1DeviceContext, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, l: f32, r: f32, limite: Instant, falta: &mut bool) {
        let s = self.scale_dpi;
        let (fg, suave) = (ink(1.0), ink(0.55));
        let zona = D2D_RECT_F { left: l, top: CUERPO * s, right: r, bottom: (CUERPO + self.inicio_alto_lista()) * s };
        let filas = self.ini.filas.clone();
        if filas.is_empty() {
            let t = if self.ini.leyendo { "Buscando tus apps…" } else { "Windows no ha dado la lista de apps. Cierra el menú y vuelve a abrirlo." };
            self.label(rt, brush, t, D2D_RECT_F { bottom: zona.top + 80.0 * s, ..zona }, 12.5, 500, DWRITE_TEXT_ALIGNMENT_CENTER, suave);
            return;
        }
        unsafe { rt.PushAxisAlignedClip(&zona, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        let mut y = zona.top - self.ini.scroll * s;
        for (n, fila) in filas.iter().enumerate() {
            let caja = D2D_RECT_F { left: l, top: y, right: r - 12.0 * s, bottom: y + fila.alto() * s };
            y = caja.bottom;
            if caja.bottom <= zona.top || caja.top >= zona.bottom {
                continue;
            }
            if let Fila::Letra(c) = fila {
                self.label(rt, brush, &c.to_string(), D2D_RECT_F { left: l + 12.0 * s, ..caja }, 12.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, suave);
                continue;
            }
            // Solo se puede pulsar lo que se ve.
            self.hits.push((D2D_RECT_F { top: caja.top.max(zona.top), bottom: caja.bottom.min(zona.bottom), ..caja }, Hit::Ini(Zona::Fila(n))));
            if self.ini.sel == n {
                unsafe {
                    brush.SetColor(&ink(0.13));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: caja, radiusX: 10.0 * s, radiusY: 10.0 * s }, brush);
                }
            }
            let lado = (28.0 * s).round();
            let (ix, iy) = ((l + 8.0 * s).round(), ((caja.top + caja.bottom - lado) / 2.0).round());
            let ic = D2D_RECT_F { left: ix, top: iy, right: ix + lado, bottom: iy + lado };
            let q = self.ini.texto.trim().to_string();
            // (nombre, a la derecha, símbolo y su color si no tiene icono propio)
            let (nombre, nota, simbolo) = match fila {
                Fila::App(a) => {
                    let Some(a) = self.ini.apps.get(*a).cloned() else { continue };
                    self.inicio_icono(dc, brush, &a.abre, ic, limite, falta);
                    let nota = if self.ini.todas && q.is_empty() { "" } else { "App" };
                    (a.nombre, nota.to_string(), None)
                }
                Fila::Doc(d) => {
                    let Some(d) = self.ini.docs.get(*d).cloned() else { continue };
                    self.inicio_icono(dc, brush, &d.ruta, ic, limite, falta);
                    let nota = carpeta_de(&d.ruta);
                    (d.nombre, nota, None)
                }
                Fila::Energia(e) => {
                    let pide = self.ini.confirmar == Some(*e);
                    let nota = if pide { "Intro otra vez para confirmar" } else { "Equipo" };
                    (e.nombre().to_string(), nota.to_string(), Some((e.simbolo(), 0xFF453A)))
                }
                Fila::Calculo(v) => (format!("= {v}"), "Intro para copiar".to_string(), Some(('\u{E8EF}', 0xFF9F0A))),
                Fila::Archivos => (format!("Buscar «{q}» en tus archivos"), String::new(), Some(('\u{E8B7}', 0x0A84FF))),
                Fila::Web => (format!("Buscar «{q}» en la web"), String::new(), Some(('\u{E774}', 0x30B0C7))),
                Fila::Letra(_) => continue,
            };
            if let Some((g, c)) = simbolo {
                unsafe {
                    brush.SetColor(&hex(c, 1.0));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ic, radiusX: 8.0 * s, radiusY: 8.0 * s }, brush);
                    brush.SetColor(&color(1.0, 1.0, 1.0, 1.0));
                }
                self.glyph(rt, brush, g, ic, 14.0 * s);
            }
            if let Some(f) = self.text.line(13.0 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING) {
                unsafe { brush.SetColor(&fg) };
                self.text.draw(rt, &f, &nombre, D2D_RECT_F { left: l + 48.0 * s, right: caja.right - if nota.is_empty() { 12.0 } else { 196.0 } * s, ..caja }, brush);
            }
            if let Some(f) = self.text.line(11.5 * s, 500, DWRITE_TEXT_ALIGNMENT_TRAILING) {
                unsafe { brush.SetColor(&suave) };
                self.text.draw(rt, &f, &nota, D2D_RECT_F { left: caja.right - 188.0 * s, right: caja.right - 12.0 * s, ..caja }, brush);
            }
        }
        unsafe {
            rt.PopAxisAlignedClip();
            // Barra de desplazamiento: solo indica por dónde vas.
            let (alto, total) = (self.inicio_alto_lista(), self.ini.y_fila(usize::MAX));
            if total > alto {
                let largo = (alto * alto / total).max(24.0);
                let top = CUERPO + (alto - largo) * self.ini.scroll / (total - alto);
                let barra = D2D_RECT_F { left: r - 4.0 * s, top: top * s, right: r, bottom: (top + largo) * s };
                brush.SetColor(&ink(0.25));
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: barra, radiusX: 2.0 * s, radiusY: 2.0 * s }, brush);
            }
        }
    }
}

/// Las apps de escritorio sin AUMID vienen como `{carpeta conocida}\resto\app.exe`.
fn ruta_conocida(id: &str) -> Option<String> {
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    if !id.starts_with('{') {
        return id.contains(":\\").then(|| id.to_string());
    }
    let (guid, resto) = id[1..].split_once('}')?;
    let n = u128::from_str_radix(&guid.replace('-', ""), 16).ok()?;
    unsafe {
        let p = SHGetKnownFolderPath(&windows::core::GUID::from_u128(n), KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        Some(format!("{}{resto}", s?))
    }
}

/// Texto para una dirección web (`%20`…).
fn codificar(t: &str) -> String {
    t.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(n: &[&str]) -> Vec<App> {
        n.iter().map(|n| App { nombre: n.to_string(), abre: n.to_string(), busca: normalizar(n) }).collect()
    }

    #[test]
    fn busca_sin_acentos_y_por_orden() {
        let a = apps(&["Desinstalar Música", "Reproductor de música", "Música", "Visual Studio Code"]);
        let solo = |q: &str| buscar(q, &a, &[]).into_iter().filter_map(|f| if let Fila::App(i) = f { Some(i) } else { None }).collect::<Vec<_>>();
        assert_eq!(solo("MUSICA"), [2, 1, 0]);
        assert_eq!(solo("vsc"), [3]);
        assert_eq!(solo("studio c"), [3]);
        assert!(solo("nada").is_empty());
    }

    #[test]
    fn apagar_no_sale_por_accidente() {
        assert!(!buscar("ap", &[], &[]).iter().any(|f| matches!(f, Fila::Energia(_))));
        let f = buscar("apag", &apps(&["Apagado programado"]), &[]);
        assert_eq!(f[..2], [Fila::App(0), Fila::Energia(Energia::Apagar)]);
    }

    #[test]
    fn cuentas() {
        let c = |t: &str| calcular(t);
        assert_eq!(c("12*3,5").as_deref(), Some("42"));
        assert_eq!(c("2 + 3 x 4").as_deref(), Some("14"));
        assert_eq!(c("(1+2)^2/2").as_deref(), Some("4,5"));
        assert_eq!(c("200*15%").as_deref(), Some("30"));
        assert_eq!(c("-2^2").as_deref(), Some("-4"));
        assert_eq!(c("0,1+0,2").as_deref(), Some("0,3"));
        for no in ["7", "-5", "1/0", "2+", "7-zip", "c++", "", "(((1+2)"] {
            assert_eq!(c(no), None, "{no}");
        }
        assert_eq!(c(&"-(".repeat(90)), None);
    }

    #[test]
    fn letras_del_abecedario() {
        let f = alfabetico(&apps(&["7-Zip", "Álbum", "Azul", "Bloc"]));
        assert_eq!(f, [Fila::Letra('#'), Fila::App(0), Fila::Letra('A'), Fila::App(1), Fila::App(2), Fila::Letra('B'), Fila::App(3)]);
    }

    #[test]
    fn direcciones() {
        assert_eq!(codificar("año & más"), "a%C3%B1o%20%26%20m%C3%A1s");
    }
}
