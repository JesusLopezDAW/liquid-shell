//! Listas de accesos de las apps (las «Jump Lists» de la barra de Windows): lo reciente de cada
//! app y lo que fijes en el menú del dock.
//!
//! - Recientes automáticos (documentos que Windows apunta por app): `IApplicationDocumentLists`
//!   con el AUMID de la app.
//! - Listas propias de la app (VS Code: carpetas y proyectos recientes; Chrome: pestañas…): los
//!   archivos `%APPDATA%\Microsoft\Windows\Recent\CustomDestinations\*.customDestinations-ms`.
//!   Windows no da una forma de leerlos, así que se interpretan: categorías con accesos directos
//!   guardados como objetos COM. Cada archivo se asigna a la app cuyo .exe abren sus accesos.
//! - Fijados: los guarda liquid-shell en `%APPDATA%\liquid-shell\fijados_menu.txt` y se quedan.
//!
//! Solo se lee al abrir el menú: nada corre en reposo.

use std::path::PathBuf;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistStream, STREAM_SEEK_CUR};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    ADLT_RECENT, ApplicationDocumentLists, IApplicationDocumentLists, IShellItem, IShellLinkW, SHCreateMemStream,
    SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY,
};
use windows::core::{GUID, HSTRING, Interface};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JItem {
    pub title: String,
    pub file: String,
    pub args: String,
}

impl JItem {
    pub fn launch(&self) {
        if self.args.is_empty() {
            crate::apps::launch(&self.file);
        } else {
            crate::apps::launch_with(&self.file, &self.args);
        }
    }

    fn key(&self) -> String {
        format!("{}|{}", self.file.to_lowercase(), self.args)
    }
}

fn pwstr(p: windows::core::PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _)) };
    s
}

fn item_from_shellitem(it: &IShellItem) -> Option<JItem> {
    unsafe {
        let title = pwstr(it.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?);
        let path = pwstr(it.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?);
        (!path.is_empty()).then(|| JItem { title, file: path, args: String::new() })
    }
}

/// Algunas apps no guardan el texto sino dónde está ("@C:\...\app.exe,-123"): se traduce.
fn texto_recurso(t: String) -> String {
    if !t.starts_with('@') {
        return t;
    }
    let mut buf = [0u16; 512];
    unsafe {
        if windows::Win32::UI::Shell::SHLoadIndirectString(&HSTRING::from(t.as_str()), &mut buf, None).is_err() {
            return String::new();
        }
    }
    let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
    String::from_utf16_lossy(&buf[..n])
}

fn title_of(link: &IShellLinkW) -> String {
    unsafe {
        if let Ok(ps) = link.cast::<IPropertyStore>() {
            if let Ok(v) = ps.GetValue(&windows::Win32::Storage::EnhancedStorage::PKEY_Title) {
                let t = v.to_string();
                if !t.is_empty() {
                    return texto_recurso(t);
                }
            }
        }
        let mut buf = [0u16; 512];
        if link.GetDescription(&mut buf).is_ok() {
            let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
            let t = String::from_utf16_lossy(&buf[..n]);
            if !t.is_empty() {
                return texto_recurso(t);
            }
        }
        String::new()
    }
}

fn item_from_link(link: &IShellLinkW) -> Option<JItem> {
    unsafe {
        let mut p = [0u16; 1024];
        let _ = link.GetPath(&mut p, std::ptr::null_mut(), 0);
        let n = p.iter().position(|c| *c == 0).unwrap_or(0);
        let file = String::from_utf16_lossy(&p[..n]);
        let mut a = [0u16; 2048];
        let _ = link.GetArguments(&mut a);
        let n = a.iter().position(|c| *c == 0).unwrap_or(0);
        let args = String::from_utf16_lossy(&a[..n]);
        if file.is_empty() {
            return None; // separadores de la lista
        }
        let mut title = title_of(link);
        if title.is_empty() {
            title = std::path::Path::new(&file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        Some(JItem { title, file, args })
    }
}

/// Recientes que Windows apunta para la app con este AUMID.
fn automatic(aumid: &str, max: usize) -> Vec<JItem> {
    let mut out = Vec::new();
    unsafe {
        let Ok(adl) = CoCreateInstance::<_, IApplicationDocumentLists>(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER) else { return out };
        if adl.SetAppID(&HSTRING::from(aumid)).is_err() {
            return out;
        }
        let Ok(arr) = adl.GetList::<windows::Win32::UI::Shell::Common::IObjectArray>(ADLT_RECENT, max as u32) else { return out };
        let n = arr.GetCount().unwrap_or(0);
        for i in 0..n {
            if let Ok(it) = arr.GetAt::<IShellItem>(i) {
                out.extend(item_from_shellitem(&it));
            } else if let Ok(l) = arr.GetAt::<IShellLinkW>(i) {
                out.extend(item_from_link(&l));
            }
        }
    }
    out
}

/// Nombre de la sección de tareas (acciones de la app: ventana privada, nota nueva...).
pub const TAREAS: &str = "Tareas";
/// Cuántas tareas se enseñan como mucho.
const MAX_TAREAS: usize = 5;

/// Una lista propia (.customDestinations-ms): (categoría, accesos).
fn parse_custom(data: &[u8]) -> Vec<(String, Vec<JItem>)> {
    let rd32 = |p: usize| data.get(p..p + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut out = Vec::new();
    let Some(ncat) = rd32(4) else { return out };
    let mut pos = 12usize;
    for _ in 0..ncat.min(32) {
        let Some(kind) = rd32(pos) else { break };
        pos += 4;
        let (name, count) = match kind {
            0 => {
                let Some(b) = data.get(pos..pos + 2) else { break };
                let len = u16::from_le_bytes([b[0], b[1]]) as usize;
                pos += 2;
                let Some(raw) = data.get(pos..pos + len * 2) else { break };
                let name = String::from_utf16_lossy(&raw.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
                pos += len * 2;
                let Some(n) = rd32(pos) else { break };
                pos += 4;
                (Some(name), n)
            }
            1 => {
                pos += 4; // categoría conocida (frecuentes / recientes de Windows): sin entradas aquí
                (None, 0)
            }
            2 => {
                let Some(n) = rd32(pos) else { break };
                pos += 4;
                (Some(TAREAS.to_string()), n)
            }
            _ => break,
        };
        let mut items = Vec::new();
        for _ in 0..count.min(64) {
            let Some(g) = data.get(pos..pos + 16) else { return out };
            pos += 16;
            let Some(stream) = (unsafe { SHCreateMemStream(Some(&data[pos..])) }) else { return out };
            let loaded = unsafe {
                CoCreateInstance::<_, IPersistStream>(&clsid_of(g), None, CLSCTX_INPROC_SERVER).ok().and_then(|ps| {
                    ps.Load(&stream).ok()?;
                    Some(ps)
                })
            };
            let Some(ps) = loaded else { return out };
            let mut cur = 0u64;
            if unsafe { stream.Seek(0, STREAM_SEEK_CUR, Some(&mut cur)) }.is_err() {
                return out;
            }
            pos += cur as usize;
            if name.is_some() {
                if let Ok(l) = ps.cast::<IShellLinkW>() {
                    items.extend(item_from_link(&l));
                } else if let Ok(si) = ps.cast::<IShellItem>() {
                    items.extend(item_from_shellitem(&si));
                }
            }
        }
        // Pie de cada categoría: 0xBABFFBAB.
        if rd32(pos) == Some(0xBABF_FBAB) {
            pos += 4;
        }
        if let Some(n) = name {
            if !items.is_empty() {
                out.push((traducir(&n), items));
            }
        }
    }
    out
}

fn clsid_of(g: &[u8]) -> GUID {
    GUID {
        data1: u32::from_le_bytes([g[0], g[1], g[2], g[3]]),
        data2: u16::from_le_bytes([g[4], g[5]]),
        data3: u16::from_le_bytes([g[6], g[7]]),
        data4: [g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]],
    }
}

/// Listas propias de la app que abre `exe`.
fn custom_for_exe(exe: &str) -> Vec<(String, Vec<JItem>)> {
    let dir = PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Recent\CustomDestinations");
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let exe_l = crate::apps::sin_version(&exe.to_lowercase());
    for e in rd.flatten() {
        let Ok(data) = std::fs::read(e.path()) else { continue };
        let cats = parse_custom(&data);
        if cats.iter().flat_map(|(_, v)| v).any(|i| crate::apps::sin_version(&i.file.to_lowercase()) == exe_l) {
            return cats;
        }
    }
    Vec::new()
}

// ---------------------------------------------------------------------------------------------
// Fijados del menú
// ---------------------------------------------------------------------------------------------

fn pins_path() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join(r"liquid-shell\fijados_menu.txt")
}

fn load_all_pins() -> Vec<(String, JItem)> {
    std::fs::read_to_string(pins_path())
        .map(|t| {
            t.lines()
                .filter_map(|l| {
                    let f: Vec<&str> = l.splitn(4, '\t').collect();
                    (f.len() == 4).then(|| (crate::apps::sin_version(f[0]), JItem { title: f[1].into(), file: f[2].into(), args: f[3].into() }))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn pins(app: &str) -> Vec<JItem> {
    load_all_pins().into_iter().filter(|(a, _)| a == app).map(|(_, i)| i).collect()
}

/// Fija o quita un elemento del menú de la app `app`.
pub fn toggle_pin(app: &str, item: &JItem) {
    let mut all = load_all_pins();
    let k = item.key();
    if let Some(i) = all.iter().position(|(a, it)| a == app && it.key() == k) {
        all.remove(i);
    } else {
        all.push((app.to_string(), item.clone()));
    }
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let text: String = all.iter().map(|(a, i)| format!("{}\t{}\t{}\t{}\n", clean(a), clean(&i.title), clean(&i.file), clean(&i.args))).collect();
    let p = pins_path();
    crate::config::guardar_archivo(&p, &text);
}

/// Secciones del menú de una app: (título, elementos, fijado). Fijados primero; luego lo reciente
/// (sin repetir lo fijado), como mucho `max` en total.
pub fn sections(app: &str, aumid: Option<&str>, exe: Option<&str>, max: usize) -> Vec<(String, Vec<JItem>, bool)> {
    let pinned = pins(app);
    let mut out = Vec::new();
    let mut left = max.saturating_sub(pinned.len().min(max));
    let keys: Vec<String> = pinned.iter().map(|i| i.key()).collect();
    if !pinned.is_empty() {
        out.push(("Fijados".to_string(), pinned.into_iter().take(max).collect(), true));
    }
    let mut lists: Vec<(String, Vec<JItem>)> = Vec::new();
    if let Some(e) = exe {
        lists.extend(custom_for_exe(e));
    }
    // Las tareas van al final, como en Windows, y no quitan sitio a lo reciente.
    let (tareas, mut lists): (Vec<_>, Vec<_>) = lists.into_iter().partition(|(n, _)| n == TAREAS);
    if lists.is_empty() {
        if let Some(a) = aumid {
            let r = automatic(a, max);
            if !r.is_empty() {
                lists.push(("Recientes".into(), r));
            }
        }
    }
    for (name, items) in lists {
        if left == 0 {
            break;
        }
        let items: Vec<JItem> = items.into_iter().filter(|i| !keys.contains(&i.key())).take(left).collect();
        left -= items.len();
        if !items.is_empty() {
            out.push((name, items, false));
        }
    }
    let tareas: Vec<JItem> = tareas.into_iter().flat_map(|(_, v)| v).filter(|i| !keys.contains(&i.key())).take(MAX_TAREAS).collect();
    if !tareas.is_empty() {
        out.push((TAREAS.to_string(), tareas, false));
    }
    out
}

/// Algunas apps (las de Electron, como VS Code) ponen los nombres de sus listas en inglés.
fn traducir(n: &str) -> String {
    match n.to_lowercase().as_str() {
        "recent folders" => "Carpetas recientes".into(),
        "recent files" => "Archivos recientes".into(),
        "recent" => "Recientes".into(),
        "frequent" => "Frecuentes".into(),
        "pinned" => "Fijados".into(),
        "recently closed" => "Cerrado recientemente".into(),
        "tasks" => "Tareas".into(),
        _ => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listas_rotas_no_bloquean() {
        assert!(parse_custom(&[]).is_empty());
        assert!(parse_custom(&[2, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 0]).is_empty());
        // Categoría con un nombre más largo que el archivo.
        assert!(parse_custom(&[2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 65, 0]).is_empty());
    }

    #[test]
    fn nombres_en_espanol() {
        assert_eq!(traducir("Recent Folders"), "Carpetas recientes");
        assert_eq!(traducir("Tasks"), TAREAS);
        assert_eq!(traducir("Más visitados"), "Más visitados");
    }
}
