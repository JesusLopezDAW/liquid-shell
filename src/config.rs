//! Apps fijadas en el dock, guardadas en `%APPDATA%\liquid-shell\fijadas.txt`.
//!
//! Una línea por app: `abrir|icono|aumid|exe|nombre` (campos vacíos si no hay).
//! La primera vez se copian las apps fijadas en la barra de tareas de Windows.

use std::path::PathBuf;

use crate::apps::{self, Pinned};

/// Carpeta de configuración. La primera vez copia la de la versión antigua (`%APPDATA%\\vidrio`).
fn dir() -> PathBuf {
    let base = PathBuf::from(std::env::var("APPDATA").unwrap_or_default());
    let dir = base.join("liquid-shell");
    let old = base.join("vidrio");
    if !dir.exists() && old.exists() {
        let _ = std::fs::create_dir_all(&dir);
        for f in ["fijadas.txt", "orden.txt"] {
            let _ = std::fs::copy(old.join(f), dir.join(f));
        }
    }
    dir
}

/// Archivo suelto de la carpeta de configuración (vacío si no existe).
pub fn leer_archivo(nombre: &str) -> String {
    std::fs::read_to_string(dir().join(nombre)).unwrap_or_default()
}

pub fn escribir_archivo(nombre: &str, txt: &str) {
    guardar_archivo(&dir().join(nombre), txt);
}

fn path() -> PathBuf {
    dir().join("fijadas.txt")
}

fn opt(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_string())
}

pub fn load_pins() -> Vec<Pinned> {
    match std::fs::read_to_string(path()) {
        Ok(text) => text
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split('|').collect();
                (f.len() >= 5).then(|| Pinned {
                    launch: f[0].to_string(),
                    icon_source: f[1].to_string(),
                    aumid: opt(f[2]),
                    target_exe: opt(f[3]),
                    name: f[4].to_string(),
                })
            })
            .collect(),
        Err(_) => {
            let pins = apps::pinned_from_windows_taskbar();
            save_pins(&pins);
            pins
        }
    }
}

/// Guarda un archivo sin riesgo de dejarlo a medias: se escribe aparte y se cambia de golpe. Si el
/// PC se apagaba justo entonces, se perdían las apps fijadas o su orden.
pub fn guardar_archivo(p: &std::path::Path, text: &str) {
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = p.with_extension("txt.tmp");
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, p).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

pub fn save_pins(pins: &[Pinned]) {
    let text: String = pins
        .iter()
        .map(|x| {
            format!(
                "{}|{}|{}|{}|{}\n",
                x.launch,
                x.icon_source,
                x.aumid.clone().unwrap_or_default(),
                x.target_exe.clone().unwrap_or_default(),
                x.name.replace('|', " ")
            )
        })
        .collect();
    guardar_archivo(&path(), &text);
}

/// Orden de los iconos del dock (elegido arrastrando), en `orden.txt`: una clave por línea.
fn order_path() -> PathBuf {
    path().with_file_name("orden.txt")
}

pub fn load_order() -> Vec<String> {
    std::fs::read_to_string(order_path())
        .map(|t| t.lines().filter(|l| !l.is_empty()).map(apps::sin_version).collect())
        .unwrap_or_default()
}

pub fn save_order(order: &[String]) {
    guardar_archivo(&order_path(), &order.join("\n"));
}

/// Apps fijadas en el menú de inicio, en `inicio.txt`: `lo que se abre<tab>nombre` por línea.
/// `None` si aún no se ha cambiado nada (salen las fijadas del dock).
pub fn load_inicio() -> Option<Vec<(String, String)>> {
    let t = std::fs::read_to_string(path().with_file_name("inicio.txt")).ok()?;
    Some(t.lines().filter_map(|l| l.split_once('\t')).map(|(a, n)| (a.to_string(), n.to_string())).collect())
}

pub fn save_inicio(fijas: &[(String, String)]) {
    let text: String = fijas.iter().map(|(a, n)| format!("{a}\t{}\n", n.replace(['\t', '\n'], " "))).collect();
    guardar_archivo(&path().with_file_name("inicio.txt"), &text);
}

// ---------------------------------------------------------------------------------------------
// Ajustes (panel de Configuración), en `ajustes.txt`: una línea `clave=valor` por opción.
// Lo que falte o no se entienda toma el valor por defecto, que es como funcionaba antes.
// ---------------------------------------------------------------------------------------------

/// Qué hace la isla cuando hay una ventana maximizada delante.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IslaMax {
    /// Se esconde hacia arriba y sale al llevar el ratón al borde.
    Esconder,
    /// Se queda una rayita fina.
    Rayita,
    /// Se queda compacta, como sin ventanas.
    Visible,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tema {
    Oscuro,
    Claro,
    /// Sigue el modo de las apps de Windows.
    Auto,
}

#[derive(Clone, Debug)]
pub struct Ajustes {
    /// Botón de inicio en el dock, a la izquierda del todo.
    pub inicio: bool,
    /// Al pulsarlo, el menú de liquid-shell; si no, el de Windows.
    pub inicio_propio: bool,
    /// Alt+Espacio abre el menú de inicio propio.
    pub atajo: bool,
    /// La tecla Windows, pulsada sola, abre el menú de inicio propio.
    pub tecla_win: bool,
    /// Al parar un archivo arrastrado sobre una carpeta, menú con sus subcarpetas.
    pub cascada: bool,
    /// Con dos o más escritorios virtuales, su botón en el dock.
    pub escritorios: bool,
    /// El reloj abre nuestro calendario; si no, el de Windows con las notificaciones.
    pub calendario: bool,
    pub isla: bool,
    pub sistema: bool,
    pub claude: bool,
    /// Claude (la app y su uso) en un apartado propio del dock: "Productividad".
    pub productividad: bool,
    pub isla_max: IslaMax,
    /// Isla separada del borde de arriba (flotante) o pegada a él como un notch (integrada).
    pub isla_flotante: bool,
    pub tema: Tema,
    /// Color de acento: posición en `gfx::ACENTOS`.
    pub acento: usize,
    /// Posición en `IDIOMAS`.
    pub idioma: usize,
    /// Widgets del escritorio (cuáles y dónde, en `widgets.txt`).
    pub widgets: bool,
    /// De qué están hechos: posición en `CRISTALES`.
    pub cristal: usize,
    /// La rueda del ratón sobre el dock o la isla cambia el volumen.
    pub rueda: bool,
    pub animaciones: bool,
    pub lupa: bool,
    /// Cada cuántos segundos se leen CPU y RAM.
    pub refresco: u32,
    /// En qué pantalla salen el dock y la Dynamic Island: 0 = en todas, 1 = la principal,
    /// 2, 3... = las demás en el orden de Windows.
    pub dock_pantalla: u8,
    pub isla_pantalla: u8,
}

impl Default for Ajustes {
    fn default() -> Self {
        Self { inicio: true, inicio_propio: true, atajo: false, tecla_win: true, cascada: true, escritorios: true, calendario: true, isla: true, sistema: true, claude: true, productividad: false, isla_max: IslaMax::Esconder, isla_flotante: false, tema: Tema::Oscuro, acento: 0, idioma: 0, widgets: false, cristal: 0, rueda: true, animaciones: true, lupa: true, refresco: 2, dock_pantalla: 0, isla_pantalla: 0 }
    }
}

/// `todas`, `principal` o el número de pantalla.
fn pantalla(v: &str) -> u8 {
    match v {
        "todas" => 0,
        "principal" => 1,
        n => n.parse().unwrap_or(0),
    }
}

fn pantalla_txt(n: u8) -> String {
    match n {
        0 => "todas".into(),
        1 => "principal".into(),
        n => n.to_string(),
    }
}

fn ajustes_path() -> PathBuf {
    dir().join("ajustes.txt")
}

pub fn load_ajustes() -> Ajustes {
    std::fs::read_to_string(ajustes_path()).map(|t| leer_ajustes(&t)).unwrap_or_default()
}

/// Cristal de los widgets: deja ver el fondo tal cual, lo desenfoca o es como el de los paneles.
pub const CRISTALES: [&str; 3] = ["transparente", "esmerilado", "oscuro"];
/// Idiomas: el de Windows, español o inglés (ver `idioma`).
pub const IDIOMAS: [&str; 3] = ["auto", "es", "en"];

fn leer_ajustes(text: &str) -> Ajustes {
    let mut a = Ajustes::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        let on = v == "si";
        match k {
            "inicio" => a.inicio = on,
            "inicio_propio" => a.inicio_propio = on,
            "atajo_inicio" => a.atajo = on,
            "tecla_windows" => a.tecla_win = on,
            "cascada" => a.cascada = on,
            "escritorios" => a.escritorios = on,
            "calendario_propio" => a.calendario = on,
            "isla" => a.isla = on,
            "cpu_ram" => a.sistema = on,
            "claude" => a.claude = on,
            "productividad" => a.productividad = on,
            "idioma" => a.idioma = IDIOMAS.iter().position(|i| *i == v).unwrap_or(0),
            "rueda_volumen" => a.rueda = on,
            "widgets" => a.widgets = on,
            "widgets_cristal" => a.cristal = CRISTALES.iter().position(|c| *c == v).unwrap_or(0),
            "animaciones" => a.animaciones = on,
            "lupa" => a.lupa = on,
            "isla_forma" => a.isla_flotante = v == "flotante",
            "isla_maximizada" => {
                a.isla_max = match v {
                    "rayita" => IslaMax::Rayita,
                    "visible" => IslaMax::Visible,
                    _ => IslaMax::Esconder,
                }
            }
            "tema" => {
                a.tema = match v {
                    "claro" => Tema::Claro,
                    "auto" => Tema::Auto,
                    _ => Tema::Oscuro,
                }
            }
            "acento" => a.acento = v.parse().ok().filter(|n| *n < crate::gfx::ACENTOS.len()).unwrap_or(0),
            "dock_pantallas" => a.dock_pantalla = pantalla(v),
            "isla_pantallas" => a.isla_pantalla = pantalla(v),
            "refresco" => a.refresco = v.parse().ok().filter(|n| [2, 5, 10].contains(n)).unwrap_or(2),
            _ => {}
        }
    }
    a
}

pub fn save_ajustes(a: &Ajustes) {
    guardar_archivo(&ajustes_path(), &ajustes_txt(a));
}

fn ajustes_txt(a: &Ajustes) -> String {
    let b = |x: bool| if x { "si" } else { "no" };
    format!(
        "inicio={}\ninicio_propio={}\natajo_inicio={}\ntecla_windows={}\ncascada={}\nescritorios={}\ncalendario_propio={}\nisla={}\nisla_forma={}\ncpu_ram={}\nclaude={}\nproductividad={}\nisla_maximizada={}\ntema={}\nacento={}\nidioma={}\nwidgets={}\nwidgets_cristal={}\nrueda_volumen={}\nanimaciones={}\nlupa={}\nrefresco={}\ndock_pantallas={}\nisla_pantallas={}\n",
        b(a.inicio),
        b(a.inicio_propio),
        b(a.atajo),
        b(a.tecla_win),
        b(a.cascada),
        b(a.escritorios),
        b(a.calendario),
        b(a.isla),
        if a.isla_flotante { "flotante" } else { "integrada" },
        b(a.sistema),
        b(a.claude),
        b(a.productividad),
        match a.isla_max {
            IslaMax::Esconder => "esconder",
            IslaMax::Rayita => "rayita",
            IslaMax::Visible => "visible",
        },
        match a.tema {
            Tema::Oscuro => "oscuro",
            Tema::Claro => "claro",
            Tema::Auto => "auto",
        },
        a.acento,
        IDIOMAS[a.idioma],
        b(a.widgets),
        CRISTALES[a.cristal],
        b(a.rueda),
        b(a.animaciones),
        b(a.lupa),
        a.refresco,
        pantalla_txt(a.dock_pantalla),
        pantalla_txt(a.isla_pantalla)
    )
}

/// ¿Windows está en modo claro para las apps?
pub fn windows_light() -> bool {
    personalizacion(windows::core::w!("AppsUseLightTheme")) == Some(1)
}

/// ¿Tiene encendidos los «Efectos de transparencia»? Sin ellos no hay desenfoque: lo de detrás sale
/// de un color liso.
pub fn transparencia() -> bool {
    personalizacion(windows::core::w!("EnableTransparency")) != Some(0)
}

fn personalizacion(valor: windows::core::PCWSTR) -> Option<u32> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;
    let mut v = 0u32;
    let mut n = 4u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            valor,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as _),
            Some(&mut n),
        )
    };
    ok.is_ok().then_some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ajustes_ida_y_vuelta() {
        let a = Ajustes { isla: false, isla_max: IslaMax::Rayita, isla_flotante: true, tema: Tema::Auto, refresco: 5, dock_pantalla: 1, isla_pantalla: 3, cristal: 2, ..Default::default() };
        let b = leer_ajustes(&ajustes_txt(&a));
        assert_eq!(ajustes_txt(&a), ajustes_txt(&b));
        assert!(!b.isla && b.isla_flotante && b.refresco == 5 && b.isla_pantalla == 3 && b.cristal == 2);
    }

    #[test]
    fn ajustes_raros_toman_el_valor_por_defecto() {
        let a = leer_ajustes("refresco=0\nacento=99\ntema=morado\nsin igual\notra=cosa\n");
        assert_eq!((a.refresco, a.acento), (2, 0));
        assert!(a.tema == Tema::Oscuro && a.isla);
    }
}
