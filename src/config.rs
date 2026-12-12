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

pub fn save_pins(pins: &[Pinned]) {
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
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
    let _ = std::fs::write(p, text);
}

/// Orden de los iconos del dock (elegido arrastrando), en `orden.txt`: una clave por línea.
fn order_path() -> PathBuf {
    path().with_file_name("orden.txt")
}

pub fn load_order() -> Vec<String> {
    std::fs::read_to_string(order_path())
        .map(|t| t.lines().filter(|l| !l.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

pub fn save_order(order: &[String]) {
    let p = order_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(p, order.join("\n"));
}
