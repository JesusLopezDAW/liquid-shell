//! Actualizaciones automáticas desde GitHub Releases.
//!
//! Un hilo pregunta a GitHub por la última versión al arrancar (pasado un minuto, para no
//! competir con el arranque de Windows) y luego cada 6 horas: una petición pequeña, sin nada
//! más en marcha entre medias. Si hay una versión mayor, avisa al dock (`WM_ACTUALIZACION`),
//! que lo enseña en la isla y en Configuración. "Actualizar" descarga el instalador nuevo a
//! `%TEMP%` y lo abre; el instalador ya sabe cerrar la versión en marcha y sustituirla.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_ACTUALIZACION: u32 = 0x8000 + 12;
const REPO: &str = "JesusLopezDAW/liquid-shell";
const INSTALADOR: &str = "liquid-shell-setup.exe";

#[derive(Clone, Debug, Default)]
pub struct Nueva {
    pub version: String,
    /// Notas del parche (texto de la release, sin el Markdown más ruidoso).
    pub notas: String,
    pub url: String,
    /// Huella SHA-256 que publica GitHub del instalador (en hexadecimal; vacía si no la da).
    pub sha256: String,
}

#[derive(Clone, Debug, Default)]
pub enum Estado {
    #[default]
    AlDia,
    Disponible(Nueva),
    Descargando(String),
    /// Algo falló al descargar: el aviso amable con lo que se puede hacer.
    Error(String),
}

pub type Shared = Arc<Mutex<Estado>>;

/// "0.2.1" > "0.2.0"; acepta la "v" delante.
fn partes(v: &str) -> Vec<u32> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-']).take(3).map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn es_mayor(nueva: &str, actual: &str) -> bool {
    partes(nueva) > partes(actual)
}

fn limpiar_notas(md: &str) -> String {
    md.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .map(|l| l.trim().trim_start_matches(['-', '*']).trim().replace("**", "").replace('`', ""))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Pregunta a GitHub por la última versión publicada.
pub fn comprobar() -> Option<Nueva> {
    let path = format!("/repos/{REPO}/releases/latest");
    let r = crate::usage::https("GET", "api.github.com", &path, "User-Agent: liquid-shell\r\nAccept: application/vnd.github+json\r\n", None).ok()?;
    if r.status != 200 {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(&r.body).ok()?;
    let tag = v["tag_name"].as_str()?.to_string();
    let archivo = v["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(INSTALADOR))?;
    let url = archivo["browser_download_url"].as_str()?.to_string();
    let sha256 = archivo["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).unwrap_or_default().to_lowercase();
    Some(Nueva { version: tag.trim_start_matches(['v', 'V']).to_string(), notas: limpiar_notas(v["body"].as_str().unwrap_or_default()), url, sha256 })
}

pub fn spawn(hwnd: HWND, shared: Shared) {
    let h = hwnd.0 as isize;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(60));
        loop {
            if let Some(n) = comprobar().filter(|n| es_mayor(&n.version, env!("CARGO_PKG_VERSION"))) {
                if let Ok(mut g) = shared.lock() {
                    // No pisar una descarga en marcha.
                    if matches!(*g, Estado::AlDia | Estado::Disponible(_) | Estado::Error(_)) {
                        *g = Estado::Disponible(n);
                    }
                }
                unsafe {
                    let _ = PostMessageW(Some(HWND(h as _)), WM_ACTUALIZACION, WPARAM(0), LPARAM(0));
                }
            }
            std::thread::sleep(Duration::from_secs(6 * 3600));
        }
    });
}

/// Separa `https://host/ruta` en (host, ruta).
fn partir_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    Some((host.to_string(), format!("/{path}")))
}

/// SHA-256 en hexadecimal (con la criptografía de Windows).
fn huella(datos: &[u8]) -> Option<String> {
    use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut h = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, datos, &mut h).is_ok() }.then(|| h.iter().map(|b| format!("{b:02x}")).collect())
}

/// Descarga el instalador nuevo en otro hilo y lo abre. El dock se entera por `WM_ACTUALIZACION`.
pub fn instalar(hwnd: HWND, shared: Shared, n: Nueva) {
    if let Ok(mut g) = shared.lock() {
        *g = Estado::Descargando(n.version.clone());
    }
    let h = hwnd.0 as isize;
    std::thread::spawn(move || {
        let fin = |e: Estado| {
            if let Ok(mut g) = shared.lock() {
                *g = e;
            }
            unsafe {
                let _ = PostMessageW(Some(HWND(h as _)), WM_ACTUALIZACION, WPARAM(0), LPARAM(0));
            }
        };
        // GitHub redirige la descarga a su almacén; WinHTTP sigue la redirección solo.
        let bytes = partir_url(&n.url)
            .and_then(|(host, path)| crate::usage::https("GET", &host, &path, "User-Agent: liquid-shell\r\n", None).ok())
            .filter(|r| r.status == 200 && r.body.len() > 100_000)
            .map(|r| r.body);
        let Some(bytes) = bytes else {
            return fin(Estado::Error("No se pudo descargar. Revisa la conexión y vuelve a probar.".into()));
        };
        // Lo que se va a ejecutar como administrador tiene que ser justo lo publicado.
        if !n.sha256.is_empty() && huella(&bytes).as_deref() != Some(n.sha256.as_str()) {
            return fin(Estado::Error("La descarga llegó dañada y no se ha instalado nada. Vuelve a probar.".into()));
        }
        let dest = std::env::temp_dir().join(format!("liquid-shell-setup-{}.exe", n.version));
        if std::fs::write(&dest, &bytes).is_err() {
            return fin(Estado::Error("No se pudo guardar el instalador en la carpeta temporal.".into()));
        }
        // `--actualizar`: el instalador empieza solo, sin esperar a que pulses su botón.
        let ok = abrir_instalador(&dest);
        fin(if ok { Estado::Disponible(n) } else { Estado::Error("Se descargó, pero Windows no dejó abrir el instalador.".into()) });
    });
}

/// Abre el instalador fuera de liquid-shell. liquid-shell arranca con una tarea programada, y
/// Windows mete todo lo que lanza en el mismo "trabajo": al cerrar liquid-shell para sustituirlo,
/// se llevaba por delante al instalador a medias (y quedaba la barra de Windows). Se lanza
/// separado del trabajo y, si Windows no lo deja, a través del Explorador (pide permiso con UAC).
fn abrir_instalador(dest: &std::path::Path) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Un `cmd` suelto espera a que el instalador acabe y, pase lo que pase (si el instalador se
    // cerrara a medias), vuelve a arrancar liquid-shell: `--asegurar` no hace nada si ya está.
    let exe = std::env::current_exe().unwrap_or_default();
    let orden = format!("start \"\" /wait \"{}\" --actualizar & \"{}\" --asegurar", dest.display(), exe.display());
    let suelto = std::process::Command::new("cmd").arg("/c").raw_arg(&orden).creation_flags(CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW).spawn();
    if suelto.is_ok() {
        return true;
    }
    crate::apps::launch_with(&dest.to_string_lossy(), "--actualizar");
    true
}

/// "Reintentar" tras un error: vuelve a preguntar a GitHub en otro hilo.
pub fn reintentar(hwnd: HWND, shared: Shared) {
    if let Ok(mut g) = shared.lock() {
        *g = Estado::Descargando(String::new());
    }
    let h = hwnd.0 as isize;
    std::thread::spawn(move || {
        let e = match comprobar() {
            Some(n) if es_mayor(&n.version, env!("CARGO_PKG_VERSION")) => Estado::Disponible(n),
            Some(_) => Estado::AlDia,
            None => Estado::Error("Sin conexión con GitHub. Prueba de nuevo en un rato.".into()),
        };
        if let Ok(mut g) = shared.lock() {
            *g = e;
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(h as _)), WM_ACTUALIZACION, WPARAM(0), LPARAM(0));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versiones() {
        assert!(es_mayor("v0.2.10", "0.2.9"));
        assert!(es_mayor("0.3", "0.2.9"));
        assert!(!es_mayor("0.2.8", "0.2.8"));
        assert!(!es_mayor("basura", "0.2.8"));
    }

    #[test]
    fn notas_sin_markdown() {
        assert_eq!(limpiar_notas("# Título\n\n- **Uno** con `código`\n* Dos\n"), "Uno con código\nDos");
    }

    #[test]
    fn partes_de_la_direccion() {
        assert_eq!(partir_url("https://github.com/a/b.exe"), Some(("github.com".into(), "/a/b.exe".into())));
        assert_eq!(partir_url("http://github.com/a"), None);
    }

    #[test]
    fn huella_conocida() {
        assert_eq!(huella(b"abc").as_deref(), Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
    }
}
