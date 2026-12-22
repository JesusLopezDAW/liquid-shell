//! Carpetas en cascada: al parar un archivo arrastrado sobre una carpeta del escritorio o del
//! Explorador, se abre a su lado un menú con sus subcarpetas, y cada una abre las suyas. Se suelta
//! donde se quiera sin abrir ni una ventana.
//!
//! Va en dos partes, porque liquid-shell corre como administrador y Windows no deja arrastrar desde
//! un programa normal (el Explorador) hasta uno con más permisos:
//!
//! - **El dock** solo se entera de que empieza un arrastre (WinEvent, sin sondeo) y, si el ratón pasa
//!   por el escritorio o por el Explorador, abre el ayudante.
//! - **El ayudante** es este mismo programa con `--cascada`, sin permisos de administrador. Enseña los
//!   menús, recibe el archivo y se cierra al soltar: en reposo no gasta nada.
//!
//! Copiar, mover, deshacer y los avisos de «ya existe» los hace el propio Explorador: el ayudante le
//! pasa el archivo a la carpeta elegida (`IDropTarget` de la carpeta) como si se soltara en ella.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows::UI::Color;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, POINTL, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_ROUNDED_RECT, ID2D1RenderTarget};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::Graphics::Imaging::IWICBitmapSource;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDataObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Shell::{BHID_SFUIObject, IShellItem, SHCreateItemFromParsingName, SHCreateThreadRef, SHSetThreadRef};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;
use windows::core::{HSTRING, IUnknown, Interface, PCWSTR, Ref, implement, w};

use crate::gfx::{self, Text, color, ink};
use crate::glasswin::{Comp, GlassWindow};

// ---------------------------------------------------------------------------------------------
// En el dock: enterarse del arrastre y abrir el ayudante
// ---------------------------------------------------------------------------------------------

/// Cada cuánto se mira por dónde va el ratón, solo mientras dura un arrastre.
pub const CADA: u32 = 100;

thread_local! {
    /// Arrastre en curso: dónde empezó y desde cuándo está sobre carpetas.
    static ARRASTRE: Cell<Option<(POINT, Option<Instant>)>> = const { Cell::new(None) };
    /// En este arrastre ya se ha abierto el ayudante, que sigue solo hasta que se suelta.
    static ABIERTO: Cell<bool> = const { Cell::new(false) };
}

/// ¿Esta ventana anuncia un arrastre de archivos? La primera es la que captura el ratón durante
/// cualquier `DoDragDrop`; la otra, la imagen que acompaña al puntero.
pub fn es_arrastre(clase: &str) -> bool {
    matches!(clase, "CLIPBRDWNDCLASS" | "SysDragImage")
}

fn cursor() -> POINT {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

/// Botón izquierdo o derecho pulsado (con los dos se puede arrastrar).
fn pulsado() -> bool {
    unsafe { GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0 }
}

/// Empieza un arrastre. Devuelve `true` si hay que vigilarlo (y no se estaba haciendo ya).
pub fn empieza() -> bool {
    if ARRASTRE.get().is_some() || !pulsado() {
        return false;
    }
    ARRASTRE.set(Some((cursor(), None)));
    ABIERTO.set(false);
    true
}

/// Un paso de la vigilancia. Devuelve `false` al soltar. Con `carpetas` apagado solo dice si el
/// arrastre sigue (lo usa el dock para sus iconos).
pub fn vigilar(carpetas: bool) -> bool {
    let Some((inicio, desde)) = ARRASTRE.get() else { return false };
    if !pulsado() {
        ARRASTRE.set(None);
        return false;
    }
    if !carpetas || ABIERTO.get() {
        return true;
    }
    if raiz_en(cursor()).is_none() {
        ARRASTRE.set(Some((inicio, None)));
        return true;
    }
    let desde = desde.unwrap_or_else(Instant::now);
    ARRASTRE.set(Some((inicio, Some(desde))));
    // Un momento encima, para no abrir nada en los arrastres que solo pasan de largo.
    if desde.elapsed() < Duration::from_millis(150) {
        return true;
    }
    ABIERTO.set(true);
    // Abrir un proceso cuesta unos milisegundos: fuera del hilo de la interfaz.
    std::thread::spawn(move || {
        let _ = abrir_ayudante(inicio);
    });
    true
}

/// Ventana del escritorio o del Explorador bajo el punto.
fn raiz_en(p: POINT) -> Option<(HWND, bool)> {
    let h = unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) };
    match crate::apps::class_name(h).as_str() {
        "Progman" | "WorkerW" => Some((h, true)),
        "CabinetWClass" => Some((h, false)),
        _ => None,
    }
}

/// Abre este programa con `--cascada` y los permisos del Explorador, no los nuestros.
fn abrir_ayudante(inicio: POINT) -> windows::core::Result<()> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{DuplicateTokenEx, SecurityImpersonation, TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY, TokenPrimary};
    use windows::Win32::System::Threading::{
        CREATE_PROCESS_LOGON_FLAGS, CreateProcessWithTokenW, OpenProcess, OpenProcessToken, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
    };
    use windows::core::PWSTR;
    let yo = std::env::current_exe().map_err(|_| windows::core::Error::empty())?;
    let args = format!("--cascada {} {}", inicio.x, inicio.y);
    if !unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() } {
        let _ = std::process::Command::new(yo).args(args.split(' ')).spawn();
        return Ok(());
    }
    /// Cierra el identificador al salir, también si algo falla a medias.
    struct Cerrar(HANDLE);
    impl Drop for Cerrar {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        let proceso = Cerrar(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
        let mut t = HANDLE::default();
        OpenProcessToken(proceso.0, TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, &mut t)?;
        let t = Cerrar(t);
        let mut normal = HANDLE::default();
        DuplicateTokenEx(t.0, TOKEN_ALL_ACCESS, None, SecurityImpersonation, TokenPrimary, &mut normal)?;
        let normal = Cerrar(normal);
        let mut orden: Vec<u16> = format!("\"{}\" {args}\0", yo.display()).encode_utf16().collect();
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        CreateProcessWithTokenW(
            normal.0,
            CREATE_PROCESS_LOGON_FLAGS(0),
            &HSTRING::from(yo.as_os_str()),
            Some(PWSTR(orden.as_mut_ptr())),
            PROCESS_CREATION_FLAGS(0),
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        )?;
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Ayudante: buscar carpetas (en otro hilo: el Explorador está ocupado con el arrastre y un disco de
// red puede tardar)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
struct Fila {
    nombre: String,
    ruta: PathBuf,
    /// Tiene subcarpetas.
    hijos: bool,
}

enum Pregunta {
    /// ¿Qué carpeta hay bajo este punto?
    Bajo(POINT),
    /// Subcarpetas de `ruta`; `de` es la vez que se preguntó, para descartar respuestas viejas.
    Listar { de: u32, ruta: PathBuf },
}

enum Respuesta {
    Carpeta { ruta: PathBuf, caja: RECT },
    Lista { de: u32, filas: Vec<Fila> },
}

static RESPUESTAS: Mutex<Vec<Respuesta>> = Mutex::new(Vec::new());

/// Diario para averiguar por qué no sale un menú: se escribe solo si el archivo ya existe
/// (`%TEMP%\liquid-shell-cascada.log`). Apunta pasos, nunca nombres de carpetas ni de ventanas.
fn apuntar(que: &str) {
    use std::io::Write;
    let ruta = std::env::temp_dir().join("liquid-shell-cascada.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(ruta) {
        let _ = writeln!(f, "{que}");
    }
}

fn buscador(rx: Receiver<Pregunta>, inicio: POINT) {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let uia: Option<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok() };
    for p in rx {
        let r = match p {
            Pregunta::Bajo(p) => {
                let antes = Instant::now();
                let r = uia.as_ref().and_then(|u| carpeta_en(u, p, inicio));
                apuntar(&format!("carpeta bajo el ratón: {} ({} ms)", if r.is_some() { "sí" } else { "no" }, antes.elapsed().as_millis()));
                r.map(|(ruta, caja)| Respuesta::Carpeta { ruta, caja })
            }
            Pregunta::Listar { de, ruta } => Some(Respuesta::Lista { de, filas: subcarpetas(&ruta) }),
        };
        if let (Some(r), Ok(mut v)) = (r, RESPUESTAS.lock()) {
            v.push(r);
        }
    }
}

/// La carpeta del escritorio o del Explorador que hay bajo el punto, y lo que ocupa en pantalla.
fn carpeta_en(uia: &windows::Win32::UI::Accessibility::IUIAutomation, p: POINT, inicio: POINT) -> Option<(PathBuf, RECT)> {
    use windows::Win32::UI::Accessibility::{IUIAutomationSelectionItemPattern, UIA_ListItemControlTypeId, UIA_SelectionItemPatternId};
    let (ventana, escritorio) = raiz_en(p)?;
    unsafe {
        // Bajo el ratón puede estar el dibujo o el nombre: se sube hasta el elemento de la lista.
        let sube = uia.ControlViewWalker().ok()?;
        let mut e = uia.ElementFromPoint(p).ok()?;
        for paso in 0..6 {
            let tipo = e.CurrentControlType().ok()?;
            apuntar(&format!("  elemento {paso}: tipo {}", tipo.0));
            if tipo == UIA_ListItemControlTypeId {
                let caja = e.CurrentBoundingRectangle().ok()?;
                // Lo que se arrastra sigue ahí debajo al empezar: no es un destino. No basta con el
                // sitio: el aviso puede llegar con el ratón ya encima de la carpeta de al lado.
                let elegido = e
                    .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
                    .and_then(|s| s.CurrentIsSelected())
                    .is_ok_and(|b| b.as_bool());
                if elegido && dentro(&caja, inicio) {
                    apuntar("  es lo que se arrastra");
                    return None;
                }
                let nombre = e.CurrentName().ok()?.to_string();
                let bases = if escritorio { escritorios() } else { carpeta_abierta(ventana).into_iter().collect() };
                apuntar(&format!("  bases: {}", bases.len()));
                return bases.iter().find_map(|b| hija(b, &nombre)).map(|r| (r, caja));
            }
            e = sube.GetParentElement(&e).ok()?;
        }
    }
    None
}

/// El escritorio son dos carpetas: la del usuario y la común.
fn escritorios() -> Vec<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_PublicDesktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    [FOLDERID_Desktop, FOLDERID_PublicDesktop]
        .iter()
        .filter_map(|id| unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let r = p.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(p.0 as _));
            r
        })
        .collect()
}

/// Carpeta abierta en una ventana del Explorador (en su pestaña activa).
fn carpeta_abierta(ventana: HWND) -> Option<PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, IServiceProvider};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{IShellBrowser, IShellWindows, IWebBrowser2, SID_STopLevelBrowser, ShellWindows};
    unsafe {
        // Cada pestaña es una ventana hija; la activa es la primera.
        let pestana = FindWindowExW(Some(ventana), None, w!("ShellTabWindowClass"), None).ok();
        let lista: IShellWindows = match CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER) {
            Ok(l) => l,
            Err(e) => {
                apuntar(&format!("  sin lista de ventanas: {}", e.code().0));
                return None;
            }
        };
        let n = lista.Count().ok()?;
        apuntar(&format!("  ventanas del Explorador: {n}; pestaña: {}", pestana.is_some()));
        for i in 0..n {
            let Ok(d) = lista.Item(&VARIANT::from(i)) else { continue };
            let Ok(w) = d.cast::<IWebBrowser2>() else { continue };
            if w.HWND().ok().is_none_or(|h| h.0 != ventana.0 as isize) {
                continue;
            }
            // Todas las pestañas dan la misma ventana: la activa se reconoce por la suya.
            let suya = d
                .cast::<IServiceProvider>()
                .and_then(|s| s.QueryService::<IShellBrowser>(&SID_STopLevelBrowser))
                .and_then(|b| b.GetWindow());
            apuntar(&format!("  pestaña {i}: {:?}", suya.as_ref().map(|h| Some(*h) == pestana || *h == ventana).map_err(|e| e.code().0)));
            let vale = match suya {
                Ok(h) => Some(h) == pestana || h == ventana,
                // Durante un arrastre el Explorador no contesta a esto: con varias pestañas, la activa
                // es la que se llama igual.
                Err(_) => {
                    FindWindowExW(Some(ventana), pestana, w!("ShellTabWindowClass"), None).is_err()
                        || pestana.is_some_and(|h| w.LocationName().is_ok_and(|n| n == crate::apps::window_title(h)))
                }
            };
            if !vale {
                continue;
            }
            let ruta = w.LocationURL().ok().and_then(|u| ruta_de(&u));
            apuntar(&format!("  con ruta: {}", ruta.is_some()));
            return ruta;
        }
    }
    None
}

/// `file:///C:/Mis%20cosas` como ruta. Sitios que no son carpetas (Inicio, Este equipo) no dan ninguna.
fn ruta_de(url: &windows::core::BSTR) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::PathCreateFromUrlW;
    if !url.to_string().starts_with("file:") {
        return None;
    }
    let mut v = [0u16; 2084];
    let mut n = v.len() as u32;
    unsafe { PathCreateFromUrlW(&HSTRING::from(url.to_string()), windows::core::PWSTR(v.as_mut_ptr()), &mut n, 0).ok()? };
    (n > 0).then(|| PathBuf::from(String::from_utf16_lossy(&v[..n as usize])))
}

const OCULTO: u32 = 0x2;
const DIRECTORIO: u32 = 0x10;
/// Con uno de estos atributos la carpeta puede tener otro nombre a la vista («Descargas» es `Downloads`).
const PERSONALIZADA: u32 = 0x1 | 0x4;

fn carpetas_de(base: &Path) -> impl Iterator<Item = (PathBuf, u32)> + use<> {
    use std::os::windows::fs::MetadataExt;
    std::fs::read_dir(base).into_iter().flatten().flatten().filter_map(|e| {
        let a = e.metadata().ok()?.file_attributes();
        (a & DIRECTORIO != 0 && a & OCULTO == 0).then(|| (e.path(), a))
    })
}

/// Subcarpeta de `base` que se ve con ese nombre.
fn hija(base: &Path, nombre: &str) -> Option<PathBuf> {
    // Un nombre con barras se saldría de la carpeta.
    if nombre.is_empty() || nombre.contains(['\\', '/', ':']) {
        return None;
    }
    let r = base.join(nombre);
    if r.is_dir() {
        return Some(r);
    }
    carpetas_de(base).filter(|(_, a)| a & PERSONALIZADA != 0).find(|(r, _)| a_la_vista(r).as_deref() == Some(nombre)).map(|(r, _)| r)
}

/// Nombre con el que Windows enseña una carpeta.
fn a_la_vista(r: &Path) -> Option<String> {
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{SHFILEINFOW, SHGFI_DISPLAYNAME, SHGetFileInfoW};
    let mut i = SHFILEINFOW::default();
    let ok = unsafe { SHGetFileInfoW(&HSTRING::from(r.as_os_str()), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut i), size_of::<SHFILEINFOW>() as u32, SHGFI_DISPLAYNAME) };
    let n = i.szDisplayName.iter().position(|c| *c == 0)?;
    (ok != 0 && n > 0).then(|| String::from_utf16_lossy(&i.szDisplayName[..n]))
}

fn subcarpetas(base: &Path) -> Vec<Fila> {
    let mut v: Vec<Fila> = carpetas_de(base)
        .map(|(ruta, a)| {
            let disco = ruta.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let nombre = if a & PERSONALIZADA != 0 { a_la_vista(&ruta).unwrap_or(disco) } else { disco };
            Fila { hijos: carpetas_de(&ruta).next().is_some(), nombre, ruta }
        })
        .collect();
    // El mismo orden que el Explorador: «2» antes que «10».
    v.sort_by(|a, b| unsafe { windows::Win32::UI::Shell::StrCmpLogicalW(&HSTRING::from(&a.nombre), &HSTRING::from(&b.nombre)) }.cmp(&0));
    v
}

// ---------------------------------------------------------------------------------------------
// Ayudante: los menús
// ---------------------------------------------------------------------------------------------

const CLASE: PCWSTR = w!("LiquidShellCascada");
const PAD: f32 = 8.0;
const FILA: f32 = 36.0;
const RADIO: f32 = 18.0;
/// Aire entre un menú y el siguiente.
const HUECO: f32 = 4.0;
/// Sitio para «Mover» o «Copiar» a la derecha de la fila donde caería el archivo.
const ACCION: f32 = 44.0;
/// Alto de las flechas de arriba y abajo cuando no caben todas las carpetas.
const FLECHA: f32 = 20.0;
const MAX_FILAS: usize = 12;
const ANCHO: (f32, f32) = (192.0, 360.0);

const LATIDO: u32 = 30;
/// Parado sobre una carpeta: lo que tarda en abrirse el primer menú y los siguientes.
const ESPERA_RAIZ: Duration = Duration::from_millis(350);
const ESPERA_FILA: Duration = Duration::from_millis(220);
/// Fuera de los menús, lo que tardan en cerrarse.
const ESPERA_FUERA: Duration = Duration::from_millis(500);
const CADA_FILA: Duration = Duration::from_millis(110);

/// Menú y fila de los que cuelga otro menú (`None` = del icono de la carpeta).
type DeFila = Option<(usize, usize)>;

struct Nivel {
    hwnd: HWND,
    glass: GlassWindow,
    caja: RECT,
    filas: Vec<Fila>,
    /// Primera fila a la vista y cuántas caben.
    primera: usize,
    caben: usize,
    encima: Option<usize>,
    /// Fila cuyas subcarpetas están abiertas en el menú siguiente.
    abierta: Option<usize>,
    a_la_izquierda: bool,
}

impl Nivel {
    fn desborda(&self) -> bool {
        self.caben < self.filas.len()
    }
}

/// Qué hay bajo el ratón.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sobre {
    Nada,
    /// El icono de la carpeta que abrió el primer menú.
    Raiz,
    Fila(usize, usize),
    /// Flecha de arriba (`true`) o de abajo.
    Flecha(usize, bool),
    /// Un hueco de un menú.
    Menu(usize),
}

struct Estado {
    comp: Comp,
    text: Text,
    icono: Option<IWICBitmapSource>,
    destino: IDropTarget,
    preguntar: Sender<Pregunta>,
    raiz: Option<(PathBuf, RECT)>,
    niveles: Vec<Nivel>,
    escala: f32,
    sobre: Sobre,
    desde: Instant,
    hecho: bool,
    fuera: Option<Instant>,
    /// Dónde está parado el ratón, desde cuándo y si ya se ha preguntado por ese sitio.
    parado: (POINT, Instant, bool),
    /// Lista pedida: su número, dónde colgará el menú y de qué fila.
    pedida: Option<(u32, RECT, DeFila)>,
    vez: u32,
    /// Lo que se haría al soltar, tal como está pintado.
    accion: &'static str,
}

thread_local! {
    /// Lo que dice la carpeta que haría al soltar en ella (vacío, si no lo admite).
    static ACCION_AHORA: Cell<&'static str> = const { Cell::new("") };
    static ESTADO: RefCell<Option<Estado>> = const { RefCell::new(None) };
    static SUELTA: RefCell<Suelta> = RefCell::new(Suelta::default());
    static SOLTANDO: Cell<bool> = const { Cell::new(false) };
    /// Cuándo se soltó el archivo en una carpeta.
    static SOLTADO: Cell<Option<Instant>> = const { Cell::new(None) };
    static SIN_BOTON: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn dentro(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

/// Sitio de un menú junto a `ancla`: a la derecha si cabe y, si no, a la izquierda. Una vez que la
/// cascada va hacia un lado, sigue por él mientras quepa. Devuelve también hacia dónde va.
fn situar(ancla: RECT, w: i32, h: i32, zona: RECT, a_la_izquierda: bool, (hueco, margen): (i32, i32)) -> (i32, i32, bool) {
    let (der, izq) = (ancla.right + hueco, ancla.left - w - hueco);
    let (cabe_der, cabe_izq) = (der + w <= zona.right, izq >= zona.left);
    let izquierda = if a_la_izquierda { cabe_izq || !cabe_der } else { !cabe_der && cabe_izq };
    let x = gfx::acotar(if izquierda { izq } else { der }, zona.left, zona.right - w);
    (x, gfx::acotar(ancla.top - margen, zona.top, zona.bottom - h), izquierda)
}

/// En la vista de detalles la carpeta es una fila de lado a lado: el menú sale junto al ratón, no en
/// la otra punta de la ventana.
fn junto_al_raton(caja: RECT, p: POINT, s: f32) -> RECT {
    if (caja.right - caja.left) as f32 <= 240.0 * s {
        return caja;
    }
    let hueco = (48.0 * s) as i32;
    RECT { left: caja.left.max(p.x - hueco), right: caja.right.min(p.x + hueco), ..caja }
}

/// Cristal de los menús: más ligero que el de los paneles, porque se ven varios seguidos y los
/// bordes de luz, uno al lado de otro, pesaban demasiado.
fn cristal(rt: &ID2D1RenderTarget, w: f32, h: f32, s: f32) {
    let caja = |m: f32| D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: m, top: m, right: w - m, bottom: h - m },
        radiusX: RADIO * s - m,
        radiusY: RADIO * s - m,
    };
    let (arriba, abajo) = (Vector2 { X: 0.0, Y: 0.0 }, Vector2 { X: 0.0, Y: h });
    let blanco = |a: f32| color(1.0, 1.0, 1.0, a);
    unsafe {
        if let Some(b) = gfx::linear(rt, arriba, abajo, &[(0.0, blanco(0.12)), (1.0, blanco(0.05))]) {
            rt.FillRoundedRectangle(&caja(0.0), &b);
        }
        if let Some(b) = gfx::linear(rt, arriba, abajo, &[(0.0, blanco(0.38)), (0.4, blanco(0.16)), (1.0, blanco(0.12))]) {
            rt.DrawRoundedRectangle(&caja(0.5 * s), &b, s, None);
        }
    }
}

fn zona_y_escala(p: POINT) -> (RECT, f32) {
    unsafe {
        let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut mi);
        let (mut dx, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcWork, dx as f32 / 96.0)
    }
}

impl Estado {
    fn sobre(&self, p: POINT) -> Sobre {
        // El último menú está encima de los anteriores.
        for (n, v) in self.niveles.iter().enumerate().rev() {
            if !dentro(&v.caja, p) {
                continue;
            }
            let y = (p.y - v.caja.top) as f32 / self.escala;
            let alto = (v.caja.bottom - v.caja.top) as f32 / self.escala;
            let arriba = if v.desborda() { FLECHA } else { PAD };
            if v.desborda() && y < FLECHA {
                return Sobre::Flecha(n, true);
            }
            if v.desborda() && y >= alto - FLECHA {
                return Sobre::Flecha(n, false);
            }
            let i = v.primera + ((y - arriba).max(0.0) / FILA) as usize;
            return if y >= arriba && i < v.primera + v.caben { Sobre::Fila(n, i) } else { Sobre::Menu(n) };
        }
        match &self.raiz {
            Some((_, r)) if dentro(r, p) => Sobre::Raiz,
            _ => Sobre::Nada,
        }
    }

    /// Cierra los menús a partir del nivel `n`.
    fn cerrar_desde(&mut self, n: usize) {
        for v in self.niveles.drain(n.min(self.niveles.len())..) {
            let h = v.hwnd;
            drop(v);
            unsafe {
                let _ = RevokeDragDrop(h);
                let _ = DestroyWindow(h);
            }
        }
        self.pedida = None;
        if let Some(v) = self.niveles.last_mut() {
            v.abierta = None;
        }
        if n == 0 {
            self.raiz = None;
        }
    }

    fn pedir(&mut self, ruta: PathBuf, ancla: RECT, de: DeFila) {
        self.vez += 1;
        self.pedida = Some((self.vez, ancla, de));
        let _ = self.preguntar.send(Pregunta::Listar { de: self.vez, ruta });
    }

    fn abrir(&mut self, filas: Vec<Fila>, ancla: RECT, de: DeFila) -> windows::core::Result<()> {
        let (zona, s) = zona_y_escala(POINT { x: ancla.left, y: ancla.top });
        self.escala = s;
        let mut ancho = ANCHO.0;
        if let Some(f) = self.text.line(13.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING) {
            for x in &filas {
                ancho = ancho.max(self.text.measure_tal_cual(&f, &x.nombre, 1000.0).0 + PAD * 2.0 + 40.0 + ACCION + 28.0);
            }
        }
        let w = (ancho.min(ANCHO.1) * s).round() as i32;
        let sitio = (((zona.bottom - zona.top) as f32 / s - FLECHA * 2.0) / FILA) as usize;
        let caben = filas.len().min(MAX_FILAS).min(sitio.max(1));
        let extremos = if caben < filas.len() { FLECHA } else { PAD } * 2.0;
        let h = ((caben as f32 * FILA + extremos) * s).round() as i32;
        let hacia = self.niveles.last().is_some_and(|v| v.a_la_izquierda);
        let (x, y, a_la_izquierda) = situar(ancla, w, h, zona, hacia, ((HUECO * s).round() as i32, (PAD * s).round() as i32));
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
                CLASE,
                w!("Carpetas"),
                WS_POPUP,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let mut glass = GlassWindow::new(&self.comp, hwnd, Color { A: 165, R: 24, G: 24, B: 30 })?;
            glass.resize(w, h, RADIO * s)?;
            RegisterDragDrop(hwnd, &self.destino)?;
            if let Some((n, i)) = de {
                self.niveles[n].abierta = Some(i);
                self.pintar(n);
            }
            let caja = RECT { left: x, top: y, right: x + w, bottom: y + h };
            self.niveles.push(Nivel { hwnd, glass, caja, filas, primera: 0, caben, encima: None, abierta: None, a_la_izquierda });
            let n = self.niveles.len() - 1;
            self.pintar(n);
            self.niveles[n].glass.aparecer();
            SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
        }
        Ok(())
    }

    fn pintar(&mut self, n: usize) {
        let Some(v) = self.niveles.get(n) else { return };
        let Ok(dc) = v.glass.begin() else { return };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let s = self.escala;
        let (pw, ph) = v.glass.size();
        let (pw, ph) = (pw as f32, ph as f32);
        unsafe {
            rt.Clear(Some(&color(0.0, 0.0, 0.0, 0.0)));
            cristal(&rt, pw, ph, s);
            let Ok(brush) = rt.CreateSolidColorBrush(&ink(1.0), None) else { return };
            let icono = self.icono.as_ref().and_then(|i| rt.CreateBitmapFromWicBitmap(i, None).ok());
            let texto = self.text.line(13.0 * s, 500, DWRITE_TEXT_ALIGNMENT_LEADING);
            let fuerte = self.text.line(13.0 * s, 600, DWRITE_TEXT_ALIGNMENT_LEADING);
            let pequeno = self.text.line(11.0 * s, 600, DWRITE_TEXT_ALIGNMENT_TRAILING);
            let simbolo = self.text.icons(10.0 * s);
            let arriba = if v.desborda() { FLECHA } else { PAD } * s;
            for (k, f) in v.filas.iter().enumerate().skip(v.primera).take(v.caben) {
                let y = arriba + (k - v.primera) as f32 * FILA * s;
                let r = D2D_RECT_F { left: PAD * s, top: y + s, right: pw - PAD * s, bottom: y + (FILA - 1.0) * s };
                let destino = v.encima == Some(k);
                let camino = v.abierta == Some(k);
                // Donde caería el archivo, cristal del color de acento con su borde; en gris, el camino recorrido.
                let cae = destino && !self.accion.is_empty();
                let radio = (RADIO - PAD) * s;
                if destino || camino {
                    brush.SetColor(&if cae { gfx::acento(0.32) } else { ink(0.12) });
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radio, radiusY: radio }, &brush);
                }
                if cae {
                    brush.SetColor(&gfx::acento_fino(0.75));
                    let m = 0.5 * s;
                    let borde = D2D_RECT_F { left: r.left + m, top: r.top + m, right: r.right - m, bottom: r.bottom - m };
                    rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: borde, radiusX: radio - m, radiusY: radio - m }, &brush, s, None);
                }
                // Con un camino abierto, las demás carpetas se apagan un poco.
                let fuerza = if destino || camino || v.abierta.is_none() { 1.0 } else { 0.62 };
                if let Some(b) = &icono {
                    let lado = (22.0 * s).round();
                    let (x, y) = ((r.left + 8.0 * s).round(), ((r.top + r.bottom - lado) / 2.0).round());
                    let sitio = D2D_RECT_F { left: x, top: y, right: x + lado, bottom: y + lado };
                    dc.DrawBitmap(b, Some(&sitio), fuerza, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                }
                brush.SetColor(&ink(fuerza));
                if let Some(t) = if destino || camino { &fuerte } else { &texto } {
                    let fin = 28.0 + if cae { ACCION } else { 0.0 };
                    self.text.draw_tal_cual(&rt, t, &f.nombre, D2D_RECT_F { left: r.left + 40.0 * s, right: r.right - fin * s, ..r }, &brush);
                }
                if let (true, Some(t)) = (cae, &pequeno) {
                    let fin = if f.hijos { 28.0 } else { 12.0 };
                    brush.SetColor(&gfx::acento_fino(1.0));
                    self.text.draw(&rt, t, self.accion, D2D_RECT_F { left: r.right - (fin + ACCION) * s, right: r.right - fin * s, ..r }, &brush);
                }
                if let (true, Some(t)) = (f.hijos, &simbolo) {
                    brush.SetColor(&ink(if camino || destino { 0.9 } else { 0.4 }));
                    self.text.draw(&rt, t, "\u{E76C}", D2D_RECT_F { left: r.right - 26.0 * s, ..r }, &brush);
                }
            }
            if let (true, Some(t)) = (v.desborda(), &simbolo) {
                let quedan = [v.primera > 0, v.primera + v.caben < v.filas.len()];
                for (hay, g, top) in [(quedan[0], "\u{E70E}", 0.0), (quedan[1], "\u{E70D}", ph - FLECHA * s)] {
                    brush.SetColor(&ink(if hay { 0.8 } else { 0.2 }));
                    self.text.draw(&rt, t, g, D2D_RECT_F { left: 0.0, top, right: pw, bottom: top + FLECHA * s }, &brush);
                }
            }
        }
    }

    /// Carpeta donde caería el archivo.
    fn destino_en(&self, p: POINT) -> Option<(HWND, PathBuf)> {
        match self.sobre(p) {
            Sobre::Fila(n, i) => Some((self.niveles[n].hwnd, self.niveles[n].filas[i].ruta.clone())),
            _ => None,
        }
    }

    fn respuestas(&mut self) {
        let lista = RESPUESTAS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
        for r in lista {
            match r {
                Respuesta::Carpeta { ruta, caja } => {
                    // El ratón ha podido irse mientras se buscaba.
                    let otra = self.raiz.as_ref().is_none_or(|(r, _)| *r != ruta);
                    if otra && dentro(&caja, cursor()) {
                        self.cerrar_desde(0);
                        self.raiz = Some((ruta.clone(), caja));
                        self.pedir(ruta, junto_al_raton(caja, cursor(), zona_y_escala(cursor()).1), None);
                    }
                }
                Respuesta::Lista { de, filas } => {
                    let Some((_, ancla, fila)) = self.pedida.take_if(|p| p.0 == de) else { continue };
                    if !filas.is_empty() {
                        let _ = self.abrir(filas, ancla, fila);
                    }
                }
            }
        }
    }

    fn latido(&mut self) {
        self.respuestas();
        let p = cursor();
        let ahora = Instant::now();
        let sobre = self.sobre(p);
        if sobre != self.sobre {
            self.sobre = sobre;
            self.desde = ahora;
            self.hecho = false;
            for n in 0..self.niveles.len() {
                let encima = match sobre {
                    Sobre::Fila(m, i) if m == n => Some(i),
                    _ => None,
                };
                if self.niveles[n].encima != encima {
                    self.niveles[n].encima = encima;
                    self.pintar(n);
                }
            }
        }
        let accion = ACCION_AHORA.get();
        if accion != self.accion {
            self.accion = accion;
            if let Sobre::Fila(n, _) = sobre {
                self.pintar(n);
            }
        }
        match sobre {
            Sobre::Fila(n, i) if !self.hecho && self.desde.elapsed() >= ESPERA_FILA => {
                self.hecho = true;
                if self.niveles[n].abierta != Some(i) {
                    self.cerrar_desde(n + 1);
                    self.pintar(n);
                    let v = &self.niveles[n];
                    let f = v.filas[i].clone();
                    if f.hijos {
                        let y = v.caja.top + ((if v.desborda() { FLECHA } else { PAD } + (i - v.primera) as f32 * FILA) * self.escala) as i32;
                        self.pedir(f.ruta, RECT { top: y, ..v.caja }, Some((n, i)));
                    }
                }
            }
            Sobre::Flecha(n, sube) if self.desde.elapsed() >= CADA_FILA => {
                self.desde = ahora;
                let v = &self.niveles[n];
                let tope = v.filas.len() - v.caben;
                let nueva = if sube { v.primera.saturating_sub(1) } else { (v.primera + 1).min(tope) };
                if nueva != v.primera {
                    // El menú siguiente colgaba de una fila que ya se ha movido.
                    self.cerrar_desde(n + 1);
                    self.niveles[n].primera = nueva;
                    self.pintar(n);
                }
            }
            _ => {}
        }
        // Fuera de todo: se espera un poco, por si solo se ha cortado por la esquina.
        if sobre != Sobre::Nada {
            self.fuera = None;
        } else if self.raiz.is_some() && self.fuera.get_or_insert(ahora).elapsed() > ESPERA_FUERA {
            self.fuera = None;
            self.cerrar_desde(0);
        }
        // Parado sobre otra cosa: ¿es una carpeta?
        let (q, desde, preguntado) = self.parado;
        if sobre != Sobre::Nada || (p.x - q.x).abs() > 6 || (p.y - q.y).abs() > 6 {
            self.parado = (p, ahora, false);
        } else if !preguntado && desde.elapsed() >= ESPERA_RAIZ {
            self.parado.2 = true;
            if raiz_en(p).is_some() {
                let _ = self.preguntar.send(Pregunta::Bajo(p));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Ayudante: recibir el archivo
// ---------------------------------------------------------------------------------------------

/// Lo que se está arrastrando y la carpeta a la que se le está ofreciendo.
#[derive(Default)]
struct Suelta {
    datos: Option<IDataObject>,
    carpeta: Option<(PathBuf, IDropTarget)>,
}

#[implement(IDropTarget)]
struct Destino;

fn receptor(ruta: &Path) -> windows::core::Result<IDropTarget> {
    unsafe {
        let i: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(ruta.as_os_str()), None)?;
        i.BindToHandler(None, &BHID_SFUIObject)
    }
}

/// Ofrece el archivo a la carpeta que haya bajo el ratón y deja en `efecto` lo que haría con él.
///
/// Aquí no se pide la imagen del archivo que Windows lleva junto al puntero (`IDropTargetHelper`):
/// tapaba el nombre de la carpeta de destino. Lo que se va a hacer lo dice la propia fila.
fn ofrecer(teclas: MODIFIERKEYS_FLAGS, pt: POINT, efecto: *mut DROPEFFECT) {
    preguntar_carpeta(teclas, pt, efecto);
    // Windows da el puntero siempre; aun así, sin él no hay nada que decir.
    let e = unsafe { efecto.as_ref() }.map_or(0, |e| e.0);
    ACCION_AHORA.set(match e {
        e if e & DROPEFFECT_MOVE.0 != 0 => "Mover",
        e if e & DROPEFFECT_COPY.0 != 0 => "Copiar",
        e if e & DROPEFFECT_LINK.0 != 0 => "Enlazar",
        _ => "",
    });
}

/// Las llamadas a Windows van con todo suelto: pueden volver a entrar aquí.
fn preguntar_carpeta(teclas: MODIFIERKEYS_FLAGS, pt: POINT, efecto: *mut DROPEFFECT) {
    let ruta = ESTADO.with(|e| e.try_borrow().ok().and_then(|e| e.as_ref().and_then(|e| e.destino_en(pt)))).map(|d| d.1);
    let ptl = POINTL { x: pt.x, y: pt.y };
    let (datos, antes) = SUELTA.with_borrow(|s| (s.datos.clone(), s.carpeta.clone()));
    unsafe {
        if let (Some(r), Some((q, d))) = (&ruta, &antes) {
            if r == q {
                if d.DragOver(teclas, ptl, efecto).is_err() {
                    *efecto = DROPEFFECT_NONE;
                }
                return;
            }
        }
        if let Some((_, d)) = antes {
            let _ = d.DragLeave();
        }
        let nueva = ruta.and_then(|r| {
            let d = receptor(&r).ok()?;
            d.DragEnter(datos.as_ref()?, teclas, ptl, efecto).ok()?;
            Some((r, d))
        });
        if nueva.is_none() {
            *efecto = DROPEFFECT_NONE;
        }
        SUELTA.with_borrow_mut(|s| s.carpeta = nueva);
    }
}

impl IDropTarget_Impl for Destino_Impl {
    fn DragEnter(&self, datos: Ref<IDataObject>, teclas: MODIFIERKEYS_FLAGS, pt: &POINTL, efecto: *mut DROPEFFECT) -> windows::core::Result<()> {
        let p = POINT { x: pt.x, y: pt.y };
        SUELTA.with_borrow_mut(|s| s.datos = datos.cloned());
        ofrecer(teclas, p, efecto);
        Ok(())
    }

    fn DragOver(&self, teclas: MODIFIERKEYS_FLAGS, pt: &POINTL, efecto: *mut DROPEFFECT) -> windows::core::Result<()> {
        ofrecer(teclas, POINT { x: pt.x, y: pt.y }, efecto);
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        let carpeta = SUELTA.with_borrow_mut(|s| {
            s.datos = None;
            s.carpeta.take()
        });
        ACCION_AHORA.set("");
        if let Some((_, d)) = carpeta {
            let _ = unsafe { d.DragLeave() };
        }
        Ok(())
    }

    fn Drop(&self, datos: Ref<IDataObject>, teclas: MODIFIERKEYS_FLAGS, pt: &POINTL, efecto: *mut DROPEFFECT) -> windows::core::Result<()> {
        SOLTANDO.set(true);
        // Al soltar puede salir una pregunta de Windows («ya existe»): los menús no la tapan.
        ESTADO.with(|e| {
            if let Ok(e) = e.try_borrow() {
                for v in e.iter().flat_map(|e| &e.niveles) {
                    let _ = unsafe { ShowWindow(v.hwnd, SW_HIDE) };
                }
            }
        });
        let carpeta = SUELTA.with_borrow_mut(|s| {
            s.datos = None;
            s.carpeta.take()
        });
        let r = unsafe {
            match carpeta {
                Some((_, c)) => c.Drop(datos.as_ref(), teclas, *pt, efecto),
                None => {
                    *efecto = DROPEFFECT_NONE;
                    Ok(())
                }
            }
        };
        SOLTANDO.set(false);
        SOLTADO.set(Some(Instant::now()));
        r
    }
}

// ---------------------------------------------------------------------------------------------
// Ayudante: arranque
// ---------------------------------------------------------------------------------------------

/// Copias en marcha del Explorador que aún usan este proceso (ver `SHCreateThreadRef`).
static EN_USO: AtomicI32 = AtomicI32::new(0);
/// Las que hay sin ninguna copia: las nuestras.
static PROPIAS: AtomicI32 = AtomicI32::new(0);
/// Tras soltar, lo que se espera como poco: la copia empieza en otro hilo un momento después.
const ESPERA_COPIA: Duration = Duration::from_secs(3);

windows::core::link!("shcore.dll" "system" fn SetProcessReference(punk: *mut c_void));

unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_TIMER {
            tic();
            return LRESULT(0);
        }
        DefWindowProcW(h, m, w, l)
    }
}

fn tic() {
    if SOLTANDO.get() {
        return;
    }
    let libre = EN_USO.load(Ordering::SeqCst) <= PROPIAS.load(Ordering::SeqCst) && SOLTADO.get().is_none_or(|t| t.elapsed() >= ESPERA_COPIA);
    let escape = unsafe { GetAsyncKeyState(0x1B) } < 0;
    if SOLTADO.get().is_some() || escape {
        ESTADO.with(|e| {
            if let Ok(mut e) = e.try_borrow_mut() {
                e.iter_mut().for_each(|e| e.cerrar_desde(0));
            }
        });
        if libre {
            unsafe { PostQuitMessage(0) };
        }
        return;
    }
    if !pulsado() {
        // El aviso de que se ha soltado aquí llega un momento después de levantar el botón.
        if SIN_BOTON.get().is_none() {
            SIN_BOTON.set(Some(Instant::now()));
        }
        if SIN_BOTON.get().is_some_and(|t| t.elapsed() > Duration::from_millis(600)) {
            unsafe { PostQuitMessage(0) };
        }
        return;
    }
    SIN_BOTON.set(None);
    ESTADO.with(|e| {
        if let Ok(mut e) = e.try_borrow_mut() {
            e.iter_mut().for_each(Estado::latido);
        }
    });
}

/// `liquid-shell --cascada x y`: vive lo que dura el arrastre que empezó en ese punto.
pub fn ayudante(inicio: POINT) -> windows::core::Result<()> {
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)?;
        // Las copias largas siguen en otro hilo del Explorador dentro de este proceso: con esto se
        // sabe cuándo acaban, para no cerrarlo a medias.
        let mut propia: Option<IUnknown> = None;
        SHCreateThreadRef(EN_USO.as_ptr(), &mut propia)?;
        if let Some(p) = &propia {
            // El Explorador pide una u otra según lo que copie; sin la del hilo, el proceso se cerraba
            // antes de que el archivo llegara a moverse.
            SetProcessReference(p.as_raw());
            SHSetThreadRef(p)?;
        }
        PROPIAS.store(EN_USO.load(Ordering::SeqCst), Ordering::SeqCst);
        let cfg = crate::config::load_ajustes();
        gfx::set_light(match cfg.tema {
            crate::config::Tema::Claro => true,
            crate::config::Tema::Oscuro => false,
            crate::config::Tema::Auto => crate::config::windows_light(),
        });
        gfx::set_acento(gfx::ACENTOS[cfg.acento]);
        crate::idioma::elegir(crate::config::IDIOMAS[cfg.idioma]);
        crate::glasswin::animar(cfg.animaciones);

        let hinst = GetModuleHandleW(None)?;
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc_),
            hInstance: hinst.into(),
            lpszClassName: CLASE,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        let reloj = CreateWindowExW(WINDOW_EX_STYLE(0), CLASE, w!(""), WS_POPUP, 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(hinst.into()), None)?;
        let (tx, rx) = channel();
        std::thread::spawn(move || buscador(rx, inicio));
        let ahora = Instant::now();
        let estado = Estado {
            comp: Comp::new()?,
            text: Text::new()?,
            icono: icono_carpeta(),
            destino: Destino.into(),
            preguntar: tx,
            raiz: None,
            niveles: Vec::new(),
            escala: 1.0,
            sobre: Sobre::Nada,
            desde: ahora,
            hecho: false,
            fuera: None,
            parado: (cursor(), ahora, false),
            pedida: None,
            vez: 0,
            accion: "",
        };
        ESTADO.with(|e| *e.borrow_mut() = Some(estado));
        SetTimer(Some(reloj), 1, LATIDO, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Igual que el dock: salir sin esperar a que la composición se suelte en su orden.
        let _ = windows::Win32::System::Threading::TerminateProcess(windows::Win32::System::Threading::GetCurrentProcess(), 0);
    }
    Ok(())
}

/// El dibujo de carpeta de Windows.
fn icono_carpeta() -> Option<IWICBitmapSource> {
    use windows::Win32::UI::Shell::{SHGSI_ICON, SHGetStockIconInfo, SHSTOCKICONINFO, SIID_FOLDER};
    unsafe {
        let mut i = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
        SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICON, &mut i).ok()?;
        let b = crate::icons::IconCache::new().ok()?.de_hicon(i.hIcon);
        let _ = DestroyIcon(i.hIcon);
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_cascada_cabe_en_la_pantalla() {
        let zona = RECT { left: 0, top: 0, right: 1000, bottom: 700 };
        let caja = |left, top, right, bottom| RECT { left, top, right, bottom };
        // Cabe a la derecha; en el borde derecho, a la izquierda (como el escritorio de Mac).
        assert_eq!(situar(caja(10, 50, 90, 130), 200, 150, zona, false, (0, 6)), (90, 44, false));
        assert_eq!(situar(caja(900, 50, 980, 130), 200, 150, zona, false, (0, 6)), (700, 44, true));
        // Sigue hacia la izquierda mientras quepa y luego vuelve.
        assert_eq!(situar(caja(700, 80, 900, 200), 200, 150, zona, true, (0, 6)), (500, 74, true));
        assert_eq!(situar(caja(100, 80, 300, 200), 200, 150, zona, true, (0, 6)), (300, 74, false));
        // Una fila ancha se queda en un trozo alrededor del ratón; un icono, como está.
        let p = POINT { x: 300, y: 60 };
        assert_eq!(junto_al_raton(caja(100, 50, 900, 74), p, 1.0), caja(252, 50, 348, 74));
        assert_eq!(junto_al_raton(caja(280, 20, 360, 100), p, 1.0), caja(280, 20, 360, 100));
        // Abajo del todo sube lo justo.
        assert_eq!(situar(caja(10, 650, 90, 700), 200, 150, zona, false, (0, 6)).1, 550);
    }

    #[test]
    fn ruta_de_una_ventana_del_explorador() {
        assert_eq!(ruta_de(&"file:///C:/Mis%20cosas/Año".into()), Some(PathBuf::from(r"C:\Mis cosas\Año")));
        assert_eq!(ruta_de(&"file://servidor/fotos".into()), Some(PathBuf::from(r"\\servidor\fotos")));
        assert_eq!(ruta_de(&"".into()), None);
        assert_eq!(ruta_de(&"::{679F85CB-0220-4080-B29B-5540CC05AAB6}".into()), None);
    }

    #[test]
    fn subcarpetas_en_orden_y_con_hijas() {
        let base = std::env::temp_dir().join(format!("liquid-shell-cascada-{}", std::process::id()));
        for d in ["2", "10", "1/dentro"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::fs::write(base.join("archivo.txt"), "x").unwrap();
        let v = subcarpetas(&base);
        assert_eq!(v.iter().map(|f| (f.nombre.as_str(), f.hijos)).collect::<Vec<_>>(), [("1", true), ("2", false), ("10", false)]);
        assert_eq!(hija(&base, "2"), Some(base.join("2")));
        assert!(hija(&base, "archivo.txt").is_none() && hija(&base, "..\\otra").is_none());
        std::fs::remove_dir_all(base).unwrap();
    }
}
