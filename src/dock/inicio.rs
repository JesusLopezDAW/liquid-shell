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
use windows::Win32::UI::WindowsAndMessaging::{GetCaretBlinkTime, GetWindowRect, KillTimer, PostMessageW, SetForegroundWindow, SetTimer, WM_CHAR, WM_KEYDOWN, WM_MOUSEWHEEL};
use windows::core::Interface;
use windows_numerics::Vector2;

use super::{Dock, Hit, PANEL_RADIUS, PanelKind};
use crate::apps::{self, Pinned};
use crate::campo::Campo;
use crate::gfx::{self, color, hex, ink};
use crate::menu::{self, Entry};
use super::buscador::{AJUSTES, convertir};

/// Las apps y los recientes ya están leídos, o quedan iconos por cargar.
pub const WM_INICIO: u32 = 0x8000 + 15;
/// Parpadeo del cursor del buscador (solo con el menú abierto).
pub const TIMER_CURSOR: usize = 13;
/// Parpadeos sin tocar nada antes de quedarse fijo, para no redibujar por gusto.
const PARPADEOS: u32 = 40;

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
/// Donde empieza el texto dentro del buscador.
const CAMPO_X: f32 = 44.0;
/// Como mucho cuatro filas de fijadas.
const MAX_FIJAS: usize = COLS * 4;
const MAX_DOCS: usize = 6;

pub const CMD_INI: usize = 2000;
const CMD_ABRIR: usize = CMD_INI;
const CMD_FIJAR: usize = CMD_INI + 1;
const CMD_QUITAR: usize = CMD_INI + 2;
const CMD_AL_DOCK: usize = CMD_INI + 3;
// Menú del buscador
const CMD_CORTAR: usize = CMD_INI + 4;
const CMD_COPIAR: usize = CMD_INI + 5;
const CMD_PEGAR: usize = CMD_INI + 6;
const CMD_TODO: usize = CMD_INI + 7;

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

const FIN: usize = 0x23;
const PRINCIPIO: usize = 0x24;
const IZQUIERDA: usize = 0x25;
const ARRIBA: usize = 0x26;
const DERECHA: usize = 0x27;
const ABAJO: usize = 0x28;

/// Zonas pulsables del menú.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Zona {
    /// El buscador, y su botón de borrar.
    Campo,
    Limpiar,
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
    /// Página de la Configuración de Windows (posición en `AJUSTES`).
    Ajuste(usize),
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
    texto: Campo,
    /// Lo que el buscador está corrido a la izquierda si el texto no cabe (píxeles).
    corrido: f32,
    /// Seleccionando con el ratón.
    arrastrando: bool,
    /// Último doble clic: un tercero lo selecciona todo.
    doble: Option<Instant>,
    /// Dónde se apretó el botón: solo cuenta si se suelta en el mismo sitio.
    apretada: Option<Hit>,
    /// Primera mitad de un emoji (Windows los manda en dos veces).
    medio: Option<u16>,
    /// Veces que ha parpadeado el cursor; impar = apagado.
    parpadeo: u32,
    /// Casilla de la portada elegida con el teclado: primero las fijadas, luego los recientes.
    foco: Option<usize>,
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
        self.todas || !self.texto.texto().trim().is_empty()
    }

    fn rehacer_filas(&mut self) {
        let texto = self.texto.texto();
        self.foco = None;
        self.filas = if texto.trim().is_empty() {
            if self.todas { alfabetico(&self.apps) } else { Vec::new() }
        } else {
            buscar(&texto, &self.apps, &self.docs)
        };
        self.scroll = 0.0;
        self.sel = self.filas.iter().position(|f| !matches!(f, Fila::Letra(_))).unwrap_or(0);
    }

    fn es_fija(&self, abre: &str, nombre: &str) -> bool {
        self.fijas.iter().any(|(a, n)| a.eq_ignore_ascii_case(abre) || n == nombre)
    }

    /// Casillas de la portada (fijadas y recientes).
    fn casillas(&self) -> usize {
        self.fijas.len() + self.docs.len().min(MAX_DOCS)
    }

    /// Casilla a la que lleva una flecha en la portada; `None` = de vuelta al buscador.
    fn mover_foco(&self, tecla: usize) -> Option<usize> {
        let (f, n) = (self.fijas.len(), self.casillas());
        let Some(i) = self.foco else { return (n > 0).then_some(0) };
        match tecla {
            IZQUIERDA => Some(i.saturating_sub(1)),
            DERECHA => Some((i + 1).min(n - 1)),
            ARRIBA if i < f => i.checked_sub(COLS),
            ARRIBA if i >= f + 2 => Some(i - 2),
            // De los recientes a la última fila de fijadas, a la misma altura.
            ARRIBA => f.checked_sub(1).map(|u| (u / COLS * COLS + (i - f) * COLS / 2).min(u)),
            _ if i >= f => Some(if i + 2 < n { i + 2 } else { i }),
            _ if i / COLS < (f - 1) / COLS => Some((i + COLS).min(f - 1)),
            _ if n > f => Some((f + (i % COLS) * 2 / COLS).min(n - 1)),
            _ => Some(i),
        }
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
    if let Some(r) = calcular(texto).or_else(|| convertir(&q)) {
        out.push(Fila::Calculo(r));
    }
    out.extend(mejores(&q, apps.iter().map(|a| a.busca.as_str()), 8).into_iter().map(Fila::App));
    if q.len() > 2 {
        // Detrás de las apps: que un Intro rápido no apague el PC.
        out.extend(Energia::TODAS.into_iter().filter(|e| normalizar(e.nombre()).starts_with(&q) || crate::idioma::ingles() && crate::idioma::traducir(e.nombre()).to_lowercase().starts_with(&q)).map(Fila::Energia));
    }
    if q.len() > 2 {
        // Por el nombre, o porque alguna de sus palabras empieza así. Pocas: son una ayuda.
        let encaja = |a: &(&str, &str, &str, char)| {
            let nombre = normalizar(a.0);
            puntuar(&q, &nombre).is_some_and(|p| p < 2)
                || normalizar(a.1).split(' ').any(|p| p.starts_with(&q))
                || crate::idioma::ingles() && puntuar(&q, &normalizar(&crate::idioma::traducir(a.0))).is_some_and(|p| p < 2)
        };
        out.extend(AJUSTES.iter().enumerate().filter(|(_, a)| encaja(a)).map(|(i, _)| Fila::Ajuste(i)).take(3));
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
        crate::panel::sobre_texto(false);
        if !self.inicio_visible() {
            let del_dock = || self.pinned.iter().map(|p| (p.launch.clone(), p.name.clone())).collect();
            let mut fijas = crate::config::load_inicio().unwrap_or_else(del_dock);
            fijas.truncate(MAX_FIJAS);
            let i = &mut self.ini;
            i.fijas = fijas;
            i.texto.reiniciar();
            i.corrido = 0.0;
            i.arrastrando = false;
            i.apretada = None;
            i.todas = false;
            i.confirmar = None;
            i.rehacer_filas();
            self.inicio_leer();
        }
        self.open_panel(PanelKind::Inicio, usize::MAX);
        self.inicio_despertar();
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
            // Que la lista no salte si ya estabas moviéndote por ella.
            let (sel, scroll, foco) = (i.sel, i.scroll, i.foco);
            let antes = i.filas.len();
            i.rehacer_filas();
            if i.filas.len() == antes {
                (i.sel, i.scroll) = (sel, scroll);
            }
            i.foco = foco.filter(|f| *f < i.casillas());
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
        use crate::panel::{CTRL, MAYUS};
        if self.calendario_tecla(msg, v) || !self.inicio_visible() {
            return;
        }
        if msg == WM_MOUSEWHEEL {
            let giro = v as isize as f32 / 120.0;
            if self.ini.lista() {
                self.inicio_desplazar(self.ini.scroll - giro * FILA_H * 3.0);
                self.draw_panel();
            }
            return;
        }
        let (mayus, ctrl, v) = (v & MAYUS != 0, v & CTRL != 0, v & 0xFFFF_FFFF);
        let confirmar = self.ini.confirmar.filter(|_| v == 0x0D);
        self.ini.confirmar = confirmar;
        let hecho = match msg {
            WM_CHAR => self.inicio_letra(v, mayus),
            WM_KEYDOWN => self.inicio_tecla(v, mayus, ctrl),
            _ => false,
        };
        if hecho && self.inicio_visible() {
            self.inicio_despertar();
            self.draw_panel();
        }
    }

    /// Letras y las combinaciones que Windows manda como letra (Ctrl+A = 1, Ctrl+C = 3…).
    fn inicio_letra(&mut self, v: usize, mayus: bool) -> bool {
        let antes = self.ini.texto.texto();
        let t = &mut self.ini.texto;
        match v {
            0x01 => t.todo(),
            0x03 => self.inicio_copiar(false),
            0x18 => self.inicio_copiar(true),
            0x16 => self.inicio_pegar(),
            0x1A => t.deshacer(mayus),
            0x19 => t.deshacer(true),
            0x0D => {
                self.inicio_intro();
                return false;
            }
            0x08 | 0x7F => {
                // Borrar sin nada escrito vuelve de «Todas las apps» a la portada.
                if !t.borrar(true, v == 0x7F) && t.vacio() && self.ini.todas {
                    self.ini.todas = false;
                    self.ini.rehacer_filas();
                }
            }
            0xD800..=0xDBFF => {
                self.ini.medio = Some(v as u16);
                return false;
            }
            0xDC00..=0xDFFF => {
                let Some(alto) = self.ini.medio.take() else { return false };
                t.escribir(&String::from_utf16_lossy(&[alto, v as u16]));
            }
            // Un espacio al principio no busca nada.
            0x20 if t.vacio() => return false,
            _ => match char::from_u32(v as u32).filter(|c| !c.is_control()) {
                Some(c) => t.escribir(c.encode_utf8(&mut [0; 4])),
                None => return false,
            },
        }
        self.inicio_si_cambia(&antes);
        true
    }

    /// Busca otra vez solo si el texto es otro: mover el cursor no toca la lista.
    fn inicio_si_cambia(&mut self, antes: &str) {
        if self.ini.texto.texto() != antes {
            self.ini.rehacer_filas();
        }
    }

    fn inicio_tecla(&mut self, v: usize, mayus: bool, ctrl: bool) -> bool {
        let antes = self.ini.texto.texto();
        let lista = self.ini.lista();
        let escrito = !self.ini.texto.vacio();
        let t = &mut self.ini.texto;
        match v {
            // Con algo escrito, Escape lo borra; el siguiente cierra el menú.
            0x1B => t.limpiar(),
            0x2E if mayus => self.inicio_copiar(true),
            0x2E => {
                t.borrar(false, ctrl);
            }
            0x2D if ctrl => self.inicio_copiar(false),
            0x2D if mayus => self.inicio_pegar(),
            // Tecla de menú y Mayús+F10: el clic derecho de lo elegido.
            0x5D => return self.inicio_menu_teclado(),
            0x79 if mayus => return self.inicio_menu_teclado(),
            0x09 if lista => self.inicio_mover(if mayus { -1 } else { 1 }),
            0x09 => {
                self.ini.foco = match (self.ini.foco, mayus) {
                    (Some(0), true) => None,
                    (_, true) => self.ini.foco.map(|i| i - 1),
                    (_, false) => self.ini.mover_foco(DERECHA),
                }
            }
            // En la portada, con una casilla elegida, las flechas se mueven por las casillas.
            IZQUIERDA | DERECHA if !lista && self.ini.foco.is_some() => self.ini.foco = self.ini.mover_foco(v),
            ARRIBA | ABAJO if !lista => {
                if v == ABAJO || self.ini.foco.is_some() {
                    self.ini.foco = self.ini.mover_foco(v);
                }
            }
            IZQUIERDA | DERECHA => t.flecha(v == IZQUIERDA, ctrl, mayus),
            PRINCIPIO | FIN if lista && (ctrl || !escrito) => self.inicio_mover(if v == PRINCIPIO { -100_000 } else { 100_000 }),
            PRINCIPIO => t.ir(0, mayus),
            FIN => t.ir(usize::MAX, mayus),
            ARRIBA => self.inicio_mover(-1),
            ABAJO => self.inicio_mover(1),
            0x21 if lista => self.inicio_mover(-8),
            0x22 if lista => self.inicio_mover(8),
            _ => return false,
        }
        self.inicio_si_cambia(&antes);
        true
    }

    fn inicio_copiar(&mut self, cortar: bool) {
        let t = self.ini.texto.seleccionado();
        // Cortar solo borra si la copia salió bien.
        if !t.is_empty() && super::island::write_clipboard(self.main_hwnd, &t) && cortar {
            let antes = self.ini.texto.texto();
            self.ini.texto.borrar(true, false);
            self.inicio_si_cambia(&antes);
        }
    }

    fn inicio_pegar(&mut self) {
        if let Some(t) = super::island::read_clipboard(self.main_hwnd) {
            let antes = self.ini.texto.texto();
            self.ini.texto.escribir(&t);
            self.inicio_si_cambia(&antes);
        }
    }

    /// Lo elegido con el teclado.
    fn inicio_elegida(&self) -> Option<Zona> {
        if self.ini.lista() {
            return (!self.ini.filas.is_empty()).then_some(Zona::Fila(self.ini.sel));
        }
        let (i, f) = (self.ini.foco?, self.ini.fijas.len());
        Some(if i < f { Zona::Fija(i) } else { Zona::Doc(i - f) })
    }

    fn inicio_menu_teclado(&mut self) -> bool {
        let Some(z) = self.inicio_elegida() else { return false };
        if let Some((r, _)) = self.hits.iter().find(|(_, h)| *h == Hit::Ini(z)).copied() {
            self.inicio_menu(z, ((r.left + r.right) / 2.0) as i32, ((r.top + r.bottom) / 2.0) as i32);
        }
        false
    }

    // Ratón en el buscador ---------------------------------------------------------------------

    pub(super) fn inicio_escribiendo(&self) -> bool {
        !self.ini.texto.vacio()
    }

    fn inicio_letra_campo(&mut self) -> Option<windows::Win32::Graphics::DirectWrite::IDWriteTextFormat> {
        self.text.line(14.5 * self.scale_dpi, 500, DWRITE_TEXT_ALIGNMENT_LEADING)
    }

    /// X (píxeles, desde el principio del texto) del hueco `n`.
    fn inicio_x(&mut self, n: usize) -> f32 {
        let t = self.ini.texto.hasta(n);
        match self.inicio_letra_campo() {
            Some(f) if !t.is_empty() => self.text.measure_tal_cual(&f, &t, 100_000.0).0,
            _ => 0.0,
        }
    }

    /// Hueco entre letras más cercano a una X de la ventana.
    fn inicio_hueco(&mut self, x: f32) -> usize {
        let x = x - (MARGEN + CAMPO_X) * self.scale_dpi + self.ini.corrido;
        let (mut a, mut b) = (0, self.ini.texto.len());
        while a < b {
            let m = (a + b) / 2;
            if (self.inicio_x(m) + self.inicio_x(m + 1)) / 2.0 < x { a = m + 1 } else { b = m }
        }
        a
    }

    pub(super) fn inicio_apretar(&mut self, h: Option<Hit>, x: f32, doble: bool) {
        self.ini.apretada = h;
        // Un doble clic no puede confirmar un apagado: la segunda pulsación tiene que ser aparte.
        if doble && matches!(h, Some(Hit::Ini(Zona::Energia(_)))) {
            self.ini.apretada = None;
        }
        if h != Some(Hit::Ini(Zona::Campo)) {
            return;
        }
        let n = self.inicio_hueco(x);
        let triple = !doble && self.ini.doble.take().is_some_and(|t| t.elapsed() < Duration::from_millis(500));
        if triple {
            self.ini.texto.todo();
        } else if doble {
            self.ini.texto.palabra(n);
            self.ini.doble = Some(Instant::now());
        } else {
            let mayus = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) } < 0;
            self.ini.texto.ir(n, mayus);
            self.ini.arrastrando = true;
        }
        self.ini.foco = None;
        self.inicio_despertar();
        self.draw_panel();
    }

    /// Con el botón apretado en el buscador, el ratón selecciona aunque se salga de él.
    pub(super) fn inicio_arrastrar(&mut self, x: f32) -> bool {
        if !self.ini.arrastrando {
            return false;
        }
        let n = self.inicio_hueco(x);
        if n != self.ini.texto.cursor() {
            self.ini.texto.ir(n, true);
            self.inicio_despertar();
            self.draw_panel();
        }
        true
    }

    /// ¿El clic vale? Al menú de inicio solo le cuentan los que empiezan y acaban en el mismo sitio.
    pub(super) fn inicio_soltar(&mut self, h: Option<Hit>) -> bool {
        let misma = self.ini.apretada.take() == h;
        !std::mem::take(&mut self.ini.arrastrando) && (misma || !matches!(h, Some(Hit::Ini(_))))
    }

    /// El cursor vuelve a verse y a parpadear al ritmo elegido en Windows.
    fn inicio_despertar(&mut self) {
        self.ini.parpadeo = 0;
        let ms = unsafe { GetCaretBlinkTime() };
        // 0 = fallo y u32::MAX = sin parpadeo en la configuración de Windows.
        if self.inicio_visible() && ms != 0 && ms != u32::MAX {
            unsafe {
                SetTimer(Some(self.main_hwnd), TIMER_CURSOR, ms, None);
            }
        }
    }

    pub fn inicio_parpadeo(&mut self) {
        self.ini.parpadeo += 1;
        if !self.inicio_visible() || self.ini.parpadeo >= PARPADEOS {
            self.ini.parpadeo = 0;
            unsafe {
                let _ = KillTimer(Some(self.main_hwnd), TIMER_CURSOR);
            }
        }
        if self.inicio_visible() {
            self.draw_panel();
        }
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
        if let Some(z) = self.inicio_elegida() {
            self.inicio_pulsar(z);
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
            Zona::Campo => {}
            Zona::Limpiar => {
                self.ini.texto.limpiar();
                self.ini.rehacer_filas();
                self.inicio_despertar();
                self.draw_panel();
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
                Some(Fila::Ajuste(i)) => self.inicio_abrir(AJUSTES[i].2),
                Some(Fila::Calculo(r)) => {
                    super::island::write_clipboard(self.main_hwnd, &r);
                    self.panel.hide();
                }
                Some(Fila::Archivos) => {
                    let q = codificar(self.ini.texto.texto().trim());
                    self.inicio_abrir(&format!("search-ms:query={q}"));
                }
                Some(Fila::Web) => {
                    let q = codificar(self.ini.texto.texto().trim());
                    self.inicio_abrir(&format!("https://www.google.com/search?q={q}"));
                }
                Some(Fila::Letra(_)) | None => {}
            },
        }
    }

    /// Clic derecho en una app: abrir, fijar o quitar.
    pub(super) fn inicio_menu(&mut self, z: Zona, x: i32, y: i32) {
        if matches!(z, Zona::Campo | Zona::Limpiar) {
            return self.inicio_menu_texto(x, y);
        }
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
        self.inicio_abrir_menu(e, x, y);
    }

    /// Clic derecho en el buscador, con las opciones que valen en ese momento.
    fn inicio_menu_texto(&mut self, x: i32, y: i32) {
        let fila = |id: usize, label: &str, glyph: char| Entry::Item { id, label: label.to_string(), check: false, danger: false, glyph: Some(glyph) };
        let mut e = Vec::new();
        if !self.ini.texto.seleccion().is_empty() {
            e.push(fila(CMD_CORTAR, "Cortar", '\u{E8C6}'));
            e.push(fila(CMD_COPIAR, "Copiar", '\u{E8C8}'));
        }
        e.push(fila(CMD_PEGAR, "Pegar", '\u{E77F}'));
        if !self.ini.texto.vacio() {
            e.push(fila(CMD_TODO, "Seleccionar todo", '\u{E8B3}'));
        }
        self.inicio_abrir_menu(e, x, y);
    }

    fn inicio_abrir_menu(&mut self, e: Vec<Entry>, x: i32, y: i32) {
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
        if (CMD_CORTAR..=CMD_TODO).contains(&id) {
            if !self.inicio_visible() {
                return;
            }
            unsafe {
                let _ = SetForegroundWindow(self.panel.hwnd);
            }
            match id {
                CMD_CORTAR => self.inicio_copiar(true),
                CMD_COPIAR => self.inicio_copiar(false),
                CMD_PEGAR => self.inicio_pegar(),
                _ => self.ini.texto.todo(),
            }
            self.inicio_despertar();
            return self.draw_panel();
        }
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

    /// Casilla elegida con el teclado.
    fn inicio_marca(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, radio: f32) {
        let rr = D2D1_ROUNDED_RECT { rect: r, radiusX: radio, radiusY: radio };
        unsafe {
            brush.SetColor(&ink(0.13));
            rt.FillRoundedRectangle(&rr, brush);
            brush.SetColor(&ink(0.35));
            rt.DrawRoundedRectangle(&rr, brush, 1.0 * self.scale_dpi, None);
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
        self.hits.push((caja, Hit::Ini(Zona::Campo)));
        let campo = D2D_RECT_F { left: l + CAMPO_X * s, right: r - 44.0 * s, ..caja };
        let texto = self.ini.texto.texto();
        let sel = self.ini.texto.seleccion();
        let cur = self.inicio_x(self.ini.texto.cursor());
        let ancho = self.inicio_x(usize::MAX);
        let (sel_a, sel_b) = (self.inicio_x(sel.start), self.inicio_x(sel.end));
        // Si no cabe, se corre lo justo para que el cursor se vea.
        let hueco = campo.right - campo.left - 3.0 * s;
        self.ini.corrido = self.ini.corrido.min(cur).max(cur - hueco).min((ancho - hueco).max(0.0)).max(0.0);
        let x0 = campo.left - self.ini.corrido;
        if let Some(f) = self.inicio_letra_campo() {
            unsafe {
                rt.PushAxisAlignedClip(&D2D_RECT_F { left: campo.left - 1.0 * s, ..campo }, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                if texto.is_empty() {
                    brush.SetColor(&ink(0.50));
                    self.text.draw(&rt, &f, "Busca apps y archivos, o escribe una cuenta", D2D_RECT_F { left: campo.left + 6.0 * s, ..campo }, &brush);
                }
                if !sel.is_empty() {
                    brush.SetColor(&gfx::acento(0.60));
                    let m = D2D_RECT_F { left: x0 + sel_a, top: caja.top + 9.0 * s, right: x0 + sel_b, bottom: caja.bottom - 9.0 * s };
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: m, radiusX: 3.0 * s, radiusY: 3.0 * s }, &brush);
                }
                brush.SetColor(&fg);
                self.text.draw_tal_cual(&rt, &f, &texto, D2D_RECT_F { left: x0, right: x0 + ancho + 8.0 * s, ..campo }, &brush);
                // Con una casilla elegida o algo seleccionado, sin cursor (como en Windows).
                if self.ini.parpadeo.is_multiple_of(2) && self.ini.foco.is_none() && sel.is_empty() {
                    let cx = x0 + cur;
                    brush.SetColor(&gfx::acento_fino(1.0));
                    rt.FillRectangle(&D2D_RECT_F { left: cx, top: caja.top + 11.0 * s, right: cx + 1.5 * s, bottom: caja.bottom - 11.0 * s }, &brush);
                }
                rt.PopAxisAlignedClip();
            }
        }
        if !texto.is_empty() {
            let (cx, cy) = (r - 22.0 * s, (caja.top + caja.bottom) / 2.0);
            let b = D2D_RECT_F { left: cx - 12.0 * s, top: cy - 12.0 * s, right: cx + 12.0 * s, bottom: cy + 12.0 * s };
            self.hits.push((b, Hit::Ini(Zona::Limpiar)));
            let encima = self.panel_hover == Some(Hit::Ini(Zona::Limpiar));
            unsafe {
                brush.SetColor(&ink(if encima { 0.24 } else { 0.12 }));
                rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: 11.0 * s, radiusY: 11.0 * s }, &brush);
                brush.SetColor(&ink(0.85));
            }
            self.glyph(&rt, &brush, '\u{E711}', b, 9.0 * s);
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
            if self.ini.foco == Some(n) {
                self.inicio_marca(rt, brush, celda, 12.0 * s);
            }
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
            if self.ini.foco == Some(fijas.len() + n) {
                self.inicio_marca(rt, brush, celda, 10.0 * s);
            }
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
            let q = self.ini.texto.texto().trim().to_string();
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
                Fila::Ajuste(i) => (AJUSTES[*i].0.to_string(), "Configuración".to_string(), Some((AJUSTES[*i].3, 0x6E6E78))),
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
    fn paginas_de_configuracion() {
        let f = |q: &str| buscar(q, &[], &[]).into_iter().filter_map(|f| if let Fila::Ajuste(i) = f { Some(AJUSTES[i].0) } else { None }).collect::<Vec<_>>();
        assert_eq!(f("auriculares"), ["Bluetooth y dispositivos"]);
        assert_eq!(f("camara"), ["Cámara"]);
        assert_eq!(f("desinstalar"), ["Aplicaciones instaladas"]);
        assert!(f("wi").is_empty() && f("a").len() <= 3);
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
    fn flechas_en_la_portada() {
        let doc = || Doc { nombre: String::new(), ruta: String::new(), busca: String::new() };
        let mut i = Inicio { fijas: vec![Default::default(); 8], docs: (0..9).map(|_| doc()).collect(), ..Default::default() };
        assert_eq!(i.mover_foco(ABAJO), Some(0));
        for (de, tecla, a) in [
            (0, ARRIBA, None),
            (0, ABAJO, Some(6)),
            (5, ABAJO, Some(7)),
            (7, ABAJO, Some(8)),
            (8, ABAJO, Some(10)),
            (13, ABAJO, Some(13)),
            (13, DERECHA, Some(13)),
            (9, ARRIBA, Some(7)),
            (8, ARRIBA, Some(6)),
            (0, IZQUIERDA, Some(0)),
        ] {
            i.foco = Some(de);
            assert_eq!(i.mover_foco(tecla), a, "de {de} con {tecla:#x}");
        }
        // Sin fijadas o sin nada tampoco se sale.
        i.fijas.clear();
        i.foco = Some(0);
        assert_eq!((i.mover_foco(ARRIBA), i.mover_foco(ABAJO)), (None, Some(2)));
        i.docs.clear();
        i.foco = None;
        assert_eq!(i.mover_foco(ABAJO), None);
    }

    #[test]
    fn direcciones() {
        assert_eq!(codificar("año & más"), "a%C3%B1o%20%26%20m%C3%A1s");
    }
}
