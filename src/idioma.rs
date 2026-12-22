//! Idioma de lo que se ve. El programa está escrito en español; en inglés, cada texto se traduce
//! justo antes de dibujarlo (`gfx::Text`), buscándolo en esta lista.
//!
//! Así el resto del código no sabe nada de idiomas y en español no cuesta nada. Una frase que falte
//! sale en español. `{}` vale por lo que cambie (un número, el nombre de una app…). Lo que escribe el
//! usuario o viene de fuera (canciones, carpetas, ventanas) se dibuja con `draw_tal_cual`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

static INGLES: AtomicBool = AtomicBool::new(false);

/// `elegido`: "es", "en" o "auto" (el de Windows).
pub fn elegir(elegido: &str) {
    let en = match elegido {
        "es" => false,
        "en" => true,
        _ => {
            // Español, catalán, gallego y euskera: en español.
            let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3FF;
            ![0x0A, 0x03, 0x56, 0x2D].contains(&id)
        }
    };
    INGLES.store(en, Ordering::Relaxed);
}

pub fn ingles() -> bool {
    INGLES.load(Ordering::Relaxed)
}

const TEXTOS: &[(&str, &str)] = &[
    // Dock
    ("Inicio", "Start"),
    ("{} ventanas", "{} windows"),
    ("Actualizar a liquid-shell {}", "Update to liquid-shell {}"),
    ("Descargando la versión nueva…", "Downloading the new version…"),
    ("No se pudo actualizar", "Couldn't update"),
    ("Pulsa para reintentar", "Click to try again"),
    ("Sonando", "Playing"),
    ("En pausa", "Paused"),
    ("{} de {}", "{} of {}"),
    ("Pulsa para ir a {}", "Click to go to {}"),
    ("{} app en segundo plano", "{} background app"),
    ("{} apps en segundo plano", "{} background apps"),
    ("RAM: {} GB de {} GB ({} %)", "RAM: {} GB of {} GB ({} %)"),
    ("Claude: cargando…", "Claude: loading…"),
    ("Sesión  {} %", "Session  {} %"),
    ("Semana  {} %", "Week  {} %"),
    ("reinicia {}", "resets {}"),
    ("   llegas al 100 % a las {}", "   you'll reach 100 % at {}"),
    ("   llegas al 100 % el {}", "   you'll reach 100 % on {}"),
    ("Límites no disponibles: {}", "Limits not available: {}"),
    ("sesión", "session"),
    ("semana", "week"),
    ("Sesión 5 h", "5 h session"),
    ("5 h", "5 h"),
    ("Semana", "Week"),
    ("Sesión", "Session"),
    ("sem. {}", "week {}"),
    // Uso de Claude
    ("límites de las {}", "limits as of {}"),
    ("queda {} %", "{} % left"),
    ("Al ritmo actual llegas al 100 % el {}", "At this pace you'll reach 100 % on {}"),
    ("Al ritmo actual acabarás en torno al {} %", "At this pace you'll end up around {} %"),
    ("Aún sin datos para estimar el ritmo", "Not enough data to estimate the pace yet"),
    ("No disponible: {}", "Not available: {}"),
    ("Esta semana", "This week"),
    ("Límite de {}", "{} limit"),
    ("tokens hoy", "tokens today"),
    ("respuestas hoy", "replies today"),
    ("tokens semana", "tokens this week"),
    ("tokens 7 días", "tokens in 7 days"),
    ("Semana del plan", "Plan week"),
    ("Últimos 7 días", "Last 7 days"),
    ("Toda la semana", "Whole week"),
    ("Restablecimientos gratis", "Free resets"),
    ("Restablecimiento", "Reset"),
    ("Completo", "Full"),
    ("{} disponibles", "{} available"),
    ("caduca {}", "expires {}"),
    ("Créditos extra: sin datos", "Extra credits: no data"),
    ("Créditos extra: {}", "Extra credits: {}"),
    ("gastado {}", "spent {}"),
    ("tope mensual {}", "monthly cap {}"),
    ("saldo {}", "balance {}"),
    ("Se actualiza cada minuto", "Updates every minute"),
    ("consultar no gasta uso", "checking doesn't use up your limit"),
    ("Tramo en curso", "Current day"),
    ("desde {}", "from {}"),
    ("Detalle del día", "Day details"),
    ("Solo Claude Code de este PC", "Only Claude Code on this PC"),
    ("En qué proyectos", "By project"),
    ("Con qué modelos", "By model"),
    ("Sin actividad", "No activity"),
    ("Modelo", "Model"),
    ("Espacio temporal", "Temporary space"),
    ("sin conexión", "offline"),
    ("sin respuesta", "no reply"),
    ("se cortó la conexión", "the connection dropped"),
    ("no se encuentra el login de Claude Code", "Claude Code login not found"),
    ("login de Claude Code ilegible", "Claude Code login can't be read"),
    ("no hay token de renovación", "no refresh token"),
    ("renovación fallida", "refresh failed"),
    ("respuesta sin token", "reply without a token"),
    ("login sin datos", "empty login"),
    ("Anthropic respondió {} al renovar la sesión", "Anthropic answered {} when refreshing the session"),
    ("La sesión caducó: abre Claude Code para renovarla", "Session expired: open Claude Code to renew it"),
    ("sin sesión de Claude Code", "not signed in to Claude Code"),
    ("Anthropic respondió {}", "Anthropic answered {}"),
    ("respuesta ilegible", "unreadable reply"),
    ("la respuesta no trae porcentajes", "the reply has no percentages"),
    ("Abre Codex para renovar su sesión", "Open Codex to renew its session"),
    ("OpenAI respondió {}", "OpenAI answered {}"),
    ("sin límites", "no limits"),
    ("Sin sesión de Codex en este PC: entra con «codex login»", "Not signed in to Codex on this PC: run “codex login”"),
    ("Claude (otra cuenta)", "Claude (another account)"),
    ("Codex (otra cuenta)", "Codex (another account)"),
    ("Sesión iniciada", "Signed in"),
    ("Plan {}", "{} plan"),
    ("Gratis", "Free"),
    // Música y centro de control
    ("Sonando en {}", "Playing on {}"),
    ("Reproductor multimedia", "Media Player"),
    ("Centro de control", "Control centre"),
    ("Red", "Network"),
    ("Ethernet · conectado", "Ethernet · connected"),
    ("Sin conexión", "Offline"),
    ("Configuración", "Settings"),
    ("Ajustes de Windows", "Windows Settings"),
    ("No disponible", "Not available"),
    ("Desactivado", "Off"),
    ("Activado", "On"),
    ("Modo oscuro", "Dark mode"),
    ("Nada sonando", "Nothing playing"),
    ("Notificaciones", "Notifications"),
    ("Pantalla", "Display"),
    ("Sonido", "Sound"),
    ("Dispositivo", "Device"),
    ("Apps en segundo plano", "Background apps"),
    ("Ninguna app en segundo plano", "No background apps"),
    ("Clic: abrir", "Click: open"),
    ("clic derecho: opciones", "right-click: options"),
    // Productividad y sesiones
    ("Productividad", "Productivity"),
    ("espera tu permiso", "needs your permission"),
    ("hace {} min", "{} min ago"),
    ("ahora", "now"),
    ("ahora mismo", "just now"),
    ("te toca responder", "your turn"),
    ("trabajando", "working"),
    ("trabajando {}", "working {}"),
    ("terminó {}", "finished {}"),
    ("Te necesitan", "Waiting for you"),
    ("Nada pendiente: ninguna sesión espera por ti", "All clear: no session is waiting for you"),
    ("Trabajando", "Working"),
    ("Uso detallado", "Detailed usage"),
    ("Abrir Claude", "Open Claude"),
    // Menús
    ("Sin abrir", "Not open"),
    ("1 ventana abierta", "1 open window"),
    ("{} ventanas abiertas", "{} open windows"),
    ("Abrir", "Open"),
    ("Ventana nueva", "New window"),
    ("Quitar", "Unpin"),
    ("Fijar", "Pin"),
    ("Cerrar todas", "Close all"),
    ("Cerrar", "Close"),
    ("Ventanas abiertas", "Open windows"),
    ("Abrir uso en chatgpt.com", "Open usage on chatgpt.com"),
    ("Abrir uso en claude.ai", "Open usage on claude.ai"),
    ("Ver uso detallado", "See detailed usage"),
    ("Sistema", "System"),
    ("Administrador de tareas", "Task Manager"),
    ("Configuración del sistema", "System settings"),
    ("Música", "Music"),
    ("Pausar", "Pause"),
    ("Reproducir", "Play"),
    ("Siguiente", "Next"),
    ("Anterior", "Previous"),
    ("Abrir {}", "Open {}"),
    ("Escritorios", "Desktops"),
    ("Escritorio {}", "Desktop {}"),
    ("Ver todos", "See all"),
    ("Escritorio nuevo", "New desktop"),
    ("Cerrar este escritorio", "Close this desktop"),
    ("Bandeja del sistema", "System tray"),
    ("Ver iconos", "Show icons"),
    ("Wi-Fi, sonido y ajustes rápidos", "Wi-Fi, sound and quick settings"),
    ("Calendario y notificaciones de Windows", "Windows calendar and notifications"),
    ("Al pulsar, el calendario de liquid-shell", "Click opens liquid-shell's calendar"),
    ("Versión nueva de liquid-shell", "New liquid-shell version"),
    ("Ver novedades", "What's new"),
    ("Configuración de liquid-shell", "liquid-shell settings"),
    ("Salir de liquid-shell", "Quit liquid-shell"),
    ("Tareas", "Tasks"),
    ("Fijados", "Pinned"),
    ("Recientes", "Recent"),
    ("Carpetas recientes", "Recent folders"),
    ("Archivos recientes", "Recent files"),
    ("Frecuentes", "Frequent"),
    ("Cerrado recientemente", "Recently closed"),
    ("Minimizada", "Minimised"),
    ("Ventana", "Window"),
    ("Grupo", "Group"),
    ("Carpetas", "Folders"),
    ("Mover", "Move"),
    ("Copiar", "Copy"),
    ("Enlazar", "Link"),
    // Configuración
    ("Claude y cuentas", "Claude and accounts"),
    ("Color", "Colour"),
    ("Leer CPU y RAM cada", "Read CPU and RAM every"),
    ("Sin ellas todo cambia al instante y gasta algo menos", "Without them everything is instant and uses a bit less"),
    ("Conecta otra pantalla para elegir dónde sale", "Connect another display to choose where it goes"),
    ("Aún no hay ninguna en este PC: añade la tuya", "None on this PC yet: add yours"),
    ("{} h {} min", "{} h {} min"),
    ("Lo está usando otro programa", "Another program is using it"),
    ("También abre este menú", "Also opens this menu"),
    ("Abre este menú; con 1 a 9, una app", "Opens this menu; with 1 to 9, an app"),
    ("Botón de inicio", "Start button"),
    ("A la izquierda del dock", "On the left of the dock"),
    ("Menú de inicio propio", "Own start menu"),
    ("Apagado, abre el de Windows", "Off, it opens the Windows one"),
    ("Tecla Windows", "Windows key"),
    ("Atajo Alt + Espacio", "Alt + Space shortcut"),
    ("Carpetas en cascada", "Spring-loaded folders"),
    ("Al arrastrar un archivo sobre una", "When dragging a file over one"),
    ("Escritorios virtuales", "Virtual desktops"),
    ("Un botón, si tienes dos o más", "A button, if you have two or more"),
    ("Widgets del escritorio", "Desktop widgets"),
    ("Música, Claude y avisos arriba", "Music, Claude and alerts on top"),
    ("CPU y RAM", "CPU and RAM"),
    ("Anillos de uso en el dock", "Usage rings on the dock"),
    ("Uso, límites y sesiones", "Usage, limits and sessions"),
    ("Apartado de Productividad", "Productivity section"),
    ("Claude y su uso juntos, entre rayas", "Claude and its usage side by side"),
    ("Forma", "Shape"),
    ("Integrada", "Attached"),
    ("Flotante", "Floating"),
    ("Con una ventana maximizada", "With a maximised window"),
    ("Esconderse", "Hide"),
    ("Rayita", "Thin line"),
    ("Siempre visible", "Always visible"),
    ("Activa la Dynamic Island para elegir", "Turn on Dynamic Island to choose"),
    ("Sube y se esconde; acerca el ratón al borde para verla", "It slides away; move the mouse to the edge to see it"),
    ("Queda una rayita fina que se abre al pasar el ratón", "A thin line stays and opens under the mouse"),
    ("Se queda como siempre, aunque tape algo la ventana", "It stays put, even if it covers the window"),
    ("Consumo", "Resource use"),
    ("Animaciones suaves", "Smooth animations"),
    ("Lupa del dock", "Dock magnifier"),
    ("Los iconos crecen bajo el ratón", "Icons grow under the mouse"),
    ("Memoria", "Memory"),
    ("Media desde que arrancó: {} % de CPU", "Average since start: {} % CPU"),
    ("Nueva versión {}", "New version {}"),
    ("Mejoras y arreglos", "Improvements and fixes"),
    ("Actualizar", "Update"),
    ("Descargando… el instalador se abrirá solo", "Downloading… the installer will open by itself"),
    ("Reintentar", "Try again"),
    ("Toca para ver las novedades", "Click to see what's new"),
    ("No se pudo descargar. Revisa la conexión y vuelve a probar.", "Couldn't download it. Check your connection and try again."),
    ("La descarga llegó dañada y no se ha instalado nada. Vuelve a probar.", "The download was damaged and nothing was installed. Try again."),
    ("No se pudo guardar el instalador en la carpeta temporal.", "Couldn't save the installer to the temporary folder."),
    ("Se descargó, pero Windows no dejó abrir el instalador.", "It was downloaded, but Windows didn't let the installer open."),
    ("Sin conexión con GitHub. Prueba de nuevo en un rato.", "Can't reach GitHub. Try again in a while."),
    ("Apariencia", "Appearance"),
    ("Oscuro", "Dark"),
    ("Claro", "Light"),
    ("Automático", "Automatic"),
    ("1 pantalla", "1 display"),
    ("{} pantallas", "{} displays"),
    ("Pantallas", "Displays"),
    ("Todas", "All"),
    ("Principal", "Main"),
    ("Pantalla {}", "Display {}"),
    ("Isla", "Island"),
    ("Si el dock se esconde en una, se esconde en todas", "If the dock hides on one, it hides on all"),
    ("Claude desactivado", "Claude is off"),
    ("Un widget por cuenta", "One widget per account"),
    ("Cuentas", "Accounts"),
    ("principal", "main"),
    ("+ Cuenta de Claude", "+ Claude account"),
    ("+ Cuenta de Codex", "+ Codex account"),
    // Calendario
    ("Año Nuevo", "New Year's Day"),
    ("Reyes", "Epiphany"),
    ("Día del Trabajo", "Labour Day"),
    ("La Asunción", "Assumption Day"),
    ("Fiesta Nacional", "Spain's National Day"),
    ("Todos los Santos", "All Saints' Day"),
    ("Día de la Constitución", "Constitution Day"),
    ("La Inmaculada", "Immaculate Conception"),
    ("Navidad", "Christmas"),
    ("Viernes Santo", "Good Friday"),
    ("Hoy", "Today"),
    ("Mañana", "Tomorrow"),
    ("Ayer", "Yesterday"),
    ("Dentro de {} días", "In {} days"),
    ("Hace {} días", "{} days ago"),
    ("{}, mañana", "{}, tomorrow"),
    ("{}, en {} días", "{}, in {} days"),
    ("Semana {}", "Week {}"),
    ("semana {}", "week {}"),
    // Menú de inicio
    ("Bloquear", "Lock"),
    ("Suspender", "Sleep"),
    ("Reiniciar", "Restart"),
    ("Apagar", "Shut down"),
    ("bloquear", "lock"),
    ("suspender", "sleep"),
    ("reiniciar", "restart"),
    ("apagar", "shut down"),
    ("Descargas", "Downloads"),
    ("Documentos", "Documents"),
    ("Imágenes", "Pictures"),
    ("Escritorio", "Desktop"),
    ("Quitar de Inicio", "Unpin from Start"),
    ("Fijar en Inicio", "Pin to Start"),
    ("Fijar en el dock", "Pin to the dock"),
    ("Cortar", "Cut"),
    ("Pegar", "Paste"),
    ("Seleccionar todo", "Select all"),
    ("Busca apps y archivos, o escribe una cuenta", "Search apps and files, or type a sum"),
    ("Resultados", "Results"),
    ("Todas las apps", "All apps"),
    ("Fijadas", "Pinned"),
    ("Volver", "Back"),
    ("Pulsa otra vez para {}", "Click again to {}"),
    ("Clic derecho en una app de «Todas las apps» para fijarla aquí", "Right-click an app in “All apps” to pin it here"),
    ("Buscando tus archivos…", "Looking for your files…"),
    ("Aquí saldrán los últimos archivos que abras", "The last files you open will show up here"),
    ("Buscando tus apps…", "Looking for your apps…"),
    ("Windows no ha dado la lista de apps. Cierra el menú y vuelve a abrirlo.", "Windows didn't return the list of apps. Close the menu and open it again."),
    ("Intro otra vez para confirmar", "Enter again to confirm"),
    ("Equipo", "PC"),
    ("Intro para copiar", "Enter to copy"),
    ("Buscar «{}» en tus archivos", "Search “{}” in your files"),
    ("Buscar «{}» en la web", "Search “{}” on the web"),
    ("Bluetooth y dispositivos", "Bluetooth & devices"),
    ("Red e internet", "Network & internet"),
    ("Zona con cobertura inalámbrica", "Mobile hotspot"),
    ("Luz nocturna", "Night light"),
    ("Micrófono", "Microphone"),
    ("Cámara", "Camera"),
    ("Notificaciones de Windows", "Windows notifications"),
    ("Energía y suspensión", "Power & sleep"),
    ("Almacenamiento", "Storage"),
    ("Aplicaciones instaladas", "Installed apps"),
    ("Aplicaciones predeterminadas", "Default apps"),
    ("Aplicaciones de inicio", "Startup apps"),
    ("Fondo de pantalla", "Wallpaper"),
    ("Colores de Windows", "Windows colours"),
    ("Fecha y hora", "Date & time"),
    ("Idioma y región", "Language & region"),
    ("Ratón", "Mouse"),
    ("Impresoras y escáneres", "Printers & scanners"),
    ("Cuentas de Windows", "Sign-in options"),
    ("Información del sistema", "About this PC"),
    ("Modo de juego", "Game Mode"),
    // Isla
    ("Volumen", "Volume"),
    ("Silenciado", "Muted"),
    ("Rueda sobre el dock", "Wheel over the dock"),
    ("Sube y baja el volumen", "Changes the volume"),
    ("Copiado", "Copied"),
    ("{} ha terminado", "{} has finished"),
    ("{} ha terminado en {}", "{} has finished in {}"),
    ("{} espera tu permiso", "{} needs your permission"),
    ("{} espera tu permiso en {}", "{} needs your permission in {}"),
    ("Cámara en uso", "Camera in use"),
    ("Micrófono en uso", "Microphone in use"),
    ("{}: sesión agotada", "{}: session used up"),
    ("{}: sesión al {} %", "{}: session at {} %"),
    ("Sesión de Claude agotada", "Claude session used up"),
    ("Se reinicia {}", "Resets {}"),
    ("Pon música en Spotify o el navegador", "Play something on Spotify or your browser"),
    ("Micrófono: {}", "Microphone: {}"),
    ("Cámara: {}", "Camera: {}"),
    ("Copiados", "Copied"),
    ("Captura", "Screenshot"),
    ("Portapapeles", "Clipboard"),
    ("Borrar", "Clear"),
    ("Lo que copies aparecerá aquí (solo en memoria)", "What you copy will show up here (in memory only)"),
    // Widgets
    ("Pequeño", "Small"),
    ("Mediano", "Medium"),
    ("Grande", "Large"),
    ("Tamaño de este", "Size of this one"),
    ("Más opciones", "More options"),
    ("Sobre el fondo, debajo de tus ventanas", "On the wallpaper, under your windows"),
    ("Uso del PC", "PC usage"),
    ("Límites", "Limits"),
    ("Cristal", "Glass"),
    ("Transparente", "Clear"),
    ("Esmerilado", "Frosted"),
    ("Se ve tu fondo; las letras, en blanco o en negro según lo claro que sea", "Shows your wallpaper; the text turns white or black to suit it"),
    ("Tu fondo desenfocado; las letras, según lo claro que sea", "Your wallpaper, blurred; the text adapts to it"),
    ("Como los paneles; con el tema claro, blanco", "Like the panels; white with the light theme"),
    ("Enciende los efectos de transparencia de Windows para desenfocar", "Turn on Windows transparency effects to get the blur"),
    ("Arrástralos para moverlos y tira", "Drag them to move them, and pull"),
    ("de su esquina para el tamaño", "their corner to resize them"),
    ("Reloj", "Clock"),
    ("{} de {} GB", "{} of {} GB"),
    ("Sin datos todavía", "No data yet"),
    ("Apagado en Configuración", "Off in Settings"),
    ("Se renueva a las {}", "Resets at {}"),
    ("Se renueva el {}", "Resets on {}"),
    ("Ponerlos en columna", "Line them up"),
    ("Quitar los widgets", "Remove the widgets"),
    ("Idioma", "Language"),
];

/// Iniciales de los días, de domingo a sábado, en español y en inglés.
pub const INICIALES: [[&str; 7]; 2] = [["D", "L", "M", "X", "J", "V", "S"], ["S", "M", "T", "W", "T", "F", "S"]];

const DIAS: [(&str, &str); 7] = [
    ("lunes", "Monday"), ("martes", "Tuesday"), ("miércoles", "Wednesday"), ("jueves", "Thursday"), ("viernes", "Friday"), ("sábado", "Saturday"), ("domingo", "Sunday"),
];
const MESES: [(&str, &str); 12] = [
    ("enero", "January"), ("febrero", "February"), ("marzo", "March"), ("abril", "April"), ("mayo", "May"), ("junio", "June"),
    ("julio", "July"), ("agosto", "August"), ("septiembre", "September"), ("octubre", "October"), ("noviembre", "November"), ("diciembre", "December"),
];

/// Una fecha en palabras («martes, 22 de diciembre de 2026», «22 dic», «mar 14:00»). `None` si
/// hay algo que no sea de una fecha.
fn fecha(t: &str) -> Option<String> {
    let mut hay = false;
    let mut out: Vec<String> = Vec::new();
    for p in t.split_whitespace() {
        let (p, coma) = p.strip_suffix(',').map_or((p, ""), |p| (p, ","));
        if p == "de" && hay | out.iter().any(|o| o.starts_with(|c: char| c.is_ascii_digit())) {
            continue;
        }
        if p.chars().all(|c| c.is_ascii_digit() || ":-/→".contains(c)) {
            out.push(format!("{p}{coma}"));
            continue;
        }
        let m = p.to_lowercase();
        let entera = DIAS.iter().chain(&MESES).find(|x| x.0 == m).map(|x| x.1);
        let corta = || DIAS.iter().chain(&MESES).find(|x| x.0.chars().take(3).eq(m.chars())).map(|x| &x.1[..3]);
        out.push(format!("{}{coma}", entera.or_else(corta)?));
        hay = true;
    }
    hay.then(|| out.join(" "))
}

/// Si `t` encaja en la plantilla, lo que hay en cada hueco.
fn huecos<'a>(plantilla: &str, t: &'a str) -> Option<Vec<&'a str>> {
    let mut trozos = plantilla.split("{}");
    let mut resto = t.strip_prefix(trozos.next()?)?;
    let mut v = Vec::new();
    let mut trozos = trozos.peekable();
    while let Some(x) = trozos.next() {
        let hasta = if trozos.peek().is_none() {
            resto.ends_with(x).then(|| resto.len() - x.len())?
        } else {
            resto.find(x)?
        };
        if hasta == 0 {
            return None;
        }
        v.push(&resto[..hasta]);
        resto = &resto[hasta + x.len()..];
    }
    Some(v)
}

/// `entera`: solo si está tal cual en la lista (o es una fecha), sin probar plantillas.
fn frase(t: &str, entera: bool) -> Option<String> {
    if let Some(x) = TEXTOS.iter().find(|x| x.0 == t) {
        return Some(x.1.to_string());
    }
    if let Some(f) = fecha(t) {
        return Some(f);
    }
    if entera {
        return None;
    }
    // La plantilla con más texto propio es la que mejor encaja.
    let (_, v, en) = TEXTOS
        .iter()
        .filter(|x| x.0.contains("{}"))
        .filter_map(|x| huecos(x.0, t).map(|v| (x.0.len(), v, x.1)))
        .max_by_key(|x| x.0)?;
    let mut v = v.into_iter().map(|h| frase(h, true).unwrap_or_else(|| h.to_string()));
    let mut out = String::new();
    for (i, x) in en.split("{}").enumerate() {
        if i > 0 {
            out.push_str(&v.next().unwrap_or_default());
        }
        out.push_str(x);
    }
    Some(out)
}

fn linea(t: &str) -> String {
    if let Some(f) = frase(t, true) {
        return f;
    }
    // «Sesión  32 %  ·  reinicia 14:00»: cada parte por su lado.
    for sep in ["  ·  ", " · "] {
        if t.contains(sep) {
            return t.split(sep).map(linea).collect::<Vec<_>>().join(sep);
        }
    }
    frase(t, false).unwrap_or_else(|| t.to_string())
}

thread_local! {
    static HECHOS: RefCell<HashMap<String, Rc<str>>> = RefCell::new(HashMap::new());
}

/// El texto en inglés. Lo ya traducido se recuerda: se dibuja una y otra vez.
pub fn traducir(t: &str) -> Rc<str> {
    HECHOS.with(|h| {
        let mut h = h.borrow_mut();
        if let Some(x) = h.get(t) {
            return x.clone();
        }
        if h.len() > 1000 {
            h.clear();
        }
        let x: Rc<str> = t.split('\n').map(linea).collect::<Vec<_>>().join("\n").into();
        h.insert(t.to_string(), x.clone());
        x
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frases_huecos_y_partes() {
        let t = |x: &str| traducir(x).to_string();
        assert_eq!(t("Configuración"), "Settings");
        assert_eq!(t("Dentro de 9 días"), "In 9 days");
        assert_eq!(t("Navidad, en 3 días"), "Christmas, in 3 days");
        assert_eq!(t("Sesión  32 %  ·  reinicia mar 14:00\nSemana  5 %  ·  reinicia lun 09:00"), "Session  32 %  ·  resets Tue 14:00\nWeek  5 %  ·  resets Mon 09:00");
        assert_eq!(t("Claude ha terminado en liquid-shell"), "Claude has finished in liquid-shell");
        // Lo que no está se queda igual.
        assert_eq!(t("Visual Studio Code"), "Visual Studio Code");
        assert_eq!(t("Spotify"), "Spotify");
    }

    #[test]
    fn fechas() {
        assert_eq!(fecha("martes, 22 de diciembre de 2026").as_deref(), Some("Tuesday, 22 December 2026"));
        assert_eq!(fecha("22 dic").as_deref(), Some("22 Dec"));
        assert_eq!(fecha("Diciembre 2026").as_deref(), Some("December 2026"));
        assert_eq!((fecha("14:00"), fecha("de todo"), fecha("Mar Menor")), (None, None, None));
    }

    #[test]
    fn los_huecos_cuadran() {
        for (es, en) in TEXTOS {
            assert_eq!(es.matches("{}").count(), en.matches("{}").count(), "{es}");
        }
    }
}
