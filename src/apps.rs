//! Apps del dock: elementos fijados, ventanas abiertas, agrupación por app, abrir y enfocar.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, MAX_PATH, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY,
};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_FileDescription};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::UI::Shell::PropertiesSystem::{GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    IShellItem2, IShellLinkW, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY, ShellExecuteW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, EnumWindows, GWL_EXSTYLE, GWL_STYLE,
    GW_OWNER, GetClassNameW, GetForegroundWindow, GetPropW, GetWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    GetTopWindow, GetWindowTextW, GW_HWNDNEXT, KillTimer, PostMessageW, SC_RESTORE, SW_MINIMIZE, SetTimer, WM_CLOSE, WM_SYSCOMMAND, SW_SHOWNORMAL, SetForegroundWindow, ShowWindowAsync,
    SwitchToThisWindow,
    WS_CHILD, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w};

/// Cómo se identifica una app para agruparla.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AppKey {
    Aumid(String),
    Exe(String), // ruta del exe en minúsculas
}

#[derive(Clone, Debug)]
pub struct Pinned {
    pub name: String,
    /// Ruta del .lnk (para abrir) o `shell:AppsFolder\<aumid>`.
    pub launch: String,
    /// Lo que se usa para sacar el icono.
    pub icon_source: String,
    pub aumid: Option<String>,
    pub target_exe: Option<String>,
}

impl Pinned {
    pub fn matches(&self, key: &AppKey) -> bool {
        match key {
            AppKey::Aumid(a) => self.aumid.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(a)),
            AppKey::Exe(e) => self.target_exe.as_deref().is_some_and(|x| sin_version(x).eq_ignore_ascii_case(&sin_version(e)) || squirrel(x, e)),
        }
    }
}

/// Ruta de una app de la Store sin su versión: `...\WindowsApps\Claude_19.9903.1.0_x64__pzs8\app\claude.exe`
/// pasa a `...\WindowsApps\Claude__pzs8\app\claude.exe`. La carpeta cambia con cada actualización y,
/// comparando la ruta entera, la app fijada dejaba de reconocer su ventana y salía dos veces.
pub fn sin_version(exe: &str) -> String {
    const DIR: &str = "\\windowsapps\\";
    // to_ascii_lowercase conserva las posiciones (los acentos no cambian de tamaño).
    let Some(i) = exe.to_ascii_lowercase().find(DIR).map(|i| i + DIR.len()) else { return exe.to_string() };
    let (paquete, resto) = exe[i..].split_once('\\').unwrap_or((&exe[i..], ""));
    match (paquete.split_once('_'), paquete.rsplit_once("__")) {
        (Some((nombre, _)), Some((_, editor))) => format!("{}{nombre}__{editor}\\{resto}", &exe[..i]),
        _ => exe.to_string(),
    }
}

/// Apps instaladas con Squirrel (Discord, Slack, Teams clásico...): el acceso fijado apunta a
/// `<carpeta>\Discord.exe`, que solo lanza la versión real `<carpeta>\app-1.0.9273\Discord.exe`.
/// Son la misma app aunque las rutas no coincidan.
fn squirrel(fijado: &str, ventana: &str) -> bool {
    use std::path::Path;
    let (f, v) = (Path::new(fijado), Path::new(ventana));
    let nombre = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    let Some(app_dir) = v.parent() else { return false };
    let es_version = app_dir.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with("app-"));
    let misma_carpeta = match (app_dir.parent(), f.parent()) {
        (Some(a), Some(b)) => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
        _ => false,
    };
    es_version && misma_carpeta && nombre(f) == nombre(v)
}

#[derive(Clone, Debug)]
pub struct AppWindow {
    pub hwnd: HWND,
    pub key: AppKey,
    pub exe: Option<String>,
    /// Cuándo se vio por primera vez.
    pub vista: std::time::Instant,
}

// ---------------------------------------------------------------------------------------------
// Utilidades
// ---------------------------------------------------------------------------------------------

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn process_exe(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

pub fn window_exe(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    process_exe(pid)
}

fn store_string(store: &IPropertyStore, key: &windows::Win32::Foundation::PROPERTYKEY) -> Option<String> {
    unsafe {
        let v = store.GetValue(key).ok()?;
        let p = PropVariantToStringAlloc(&v).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.filter(|s| !s.is_empty())
    }
}

fn window_aumid(hwnd: HWND) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        store_string(&store, &PKEY_AppUserModel_ID)
    }
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut _ as _,
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
    }
}

// ---------------------------------------------------------------------------------------------
// Nombres (en el idioma de Windows)
// ---------------------------------------------------------------------------------------------

/// Nombre que muestra Windows para un .lnk, un .exe o `shell:AppsFolder\<aumid>`.
/// Para los .exe usa la descripción del archivo ("Administrador de tareas"), no el nombre del exe.
pub fn display_name(source: &str) -> Option<String> {
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(source), None).ok()?;
        if source.to_lowercase().ends_with(".exe") {
            if let Ok(p) = item.GetString(&PKEY_FileDescription) {
                let s = p.to_string().ok();
                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
                if let Some(s) = s.filter(|s| !s.trim().is_empty()) {
                    return Some(s.trim().to_string());
                }
            }
        }
        let p = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(|s| s.trim_end_matches(".exe").trim_end_matches(".lnk").to_string())
    }
}

pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}
// ---------------------------------------------------------------------------------------------
// Ventanas abiertas
// ---------------------------------------------------------------------------------------------

/// ¿Debe aparecer esta ventana en el dock? (reglas de la barra de tareas de Windows)
pub fn is_app_window(hwnd: HWND, own_pid: u32) -> bool {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return false;
        }
        if !GetPropW(hwnd, w!("ITaskList_Deleted")).is_invalid() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == own_pid {
            return false;
        }
        let class = class_name(hwnd);
        if class == "Windows.Internal.Shell.TabProxyWindow"
            || class == "Progman"
            || class == "WorkerW"
            || class == "Shell_TrayWnd"
            || class == "Shell_SecondaryTrayWnd"
            // Menú Inicio, Búsqueda, centro de notificaciones, teclado táctil...: ventanas propias
            // de Windows que se muestran sin ser apps (las apps de la Store van en
            // ApplicationFrameWindow). Sin esto, la tecla Windows añadía dos iconos al dock.
            || class == "Windows.UI.Core.CoreWindow"
            || class == "XamlExplorerHostIslandWindow"
        {
            return false;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_APPWINDOW.0 == 0 {
            if style & WS_CHILD.0 != 0
                || GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid())
                || ex & WS_EX_TOOLWINDOW.0 != 0
                || ex & WS_EX_NOACTIVATE.0 != 0
            {
                return false;
            }
        }
        GetWindowTextLengthW(hwnd) != 0 || class == "ApplicationFrameWindow"
    }
}

pub fn describe_window(hwnd: HWND) -> Option<AppWindow> {
    let exe = window_exe(hwnd);
    let key = match window_aumid(hwnd) {
        Some(a) => AppKey::Aumid(a),
        // Las ventanas del Explorador no declaran AUMID, pero el acceso anclado de Windows sí
        // (`Microsoft.Windows.Explorer`): sin esto, abrir una carpeta creaba un icono nuevo en
        // vez de marcar el Explorador anclado.
        None if exe.as_deref().is_some_and(|e| e.to_lowercase().ends_with("\\windows\\explorer.exe")) => {
            AppKey::Aumid("Microsoft.Windows.Explorer".into())
        }
        None => AppKey::Exe(exe.clone()?.to_lowercase()),
    };
    // Las apps de la Store se dibujan dentro de ApplicationFrameHost: sin AUMID no sirven.
    if matches!(&key, AppKey::Exe(e) if e.ends_with("\\applicationframehost.exe")) {
        return None;
    }
    Some(AppWindow { hwnd, key, exe, vista: std::time::Instant::now() })
}

pub fn enum_app_windows(own_pid: u32) -> Vec<AppWindow> {
    let mut hwnds: Vec<HWND> = Vec::new();
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let v = unsafe { &mut *(l.0 as *mut Vec<HWND>) };
        v.push(h);
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut hwnds as *mut _ as isize));
    }
    hwnds
        .into_iter()
        .filter(|&h| is_app_window(h, own_pid))
        .filter_map(describe_window)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Elementos fijados (barra de tareas de Windows)
// ---------------------------------------------------------------------------------------------

pub struct LnkInfo {
    pub target: Option<String>,
    aumid: Option<String>,
}

pub fn resolve_lnk(path: &Path) -> Option<LnkInfo> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = link.cast().ok()?;
        pf.Load(&HSTRING::from(path.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; MAX_PATH as usize];
        let target = link
            .GetPath(&mut buf, std::ptr::null_mut(), 0)
            .ok()
            .map(|_| {
                let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                String::from_utf16_lossy(&buf[..n])
            })
            .filter(|s| !s.is_empty());
        let aumid = SHCreateItemFromParsingName::<_, _, IShellItem2>(&HSTRING::from(path.as_os_str()), None)
            .ok()
            .and_then(|item| item.GetPropertyStore::<IPropertyStore>(GPS_DEFAULT).ok())
            .and_then(|store| store_string(&store, &PKEY_AppUserModel_ID));
        Some(LnkInfo { target, aumid })
    }
}

pub fn pinned_from_windows_taskbar() -> Vec<Pinned> {
    let dir = PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
        .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .map(|r| r.filter_map(|e| e.ok()).collect())
        .unwrap_or_default();
    entries.sort_by_key(|e| e.metadata().and_then(|m| m.created()).ok());
    let mut out = Vec::new();
    for e in entries {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()).map(|x| x.eq_ignore_ascii_case("lnk")) != Some(true) {
            continue;
        }
        let name = display_name(&path.to_string_lossy())
            .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        let info = resolve_lnk(&path);
        let target_exe = info
            .as_ref()
            .and_then(|i| i.target.clone())
            .filter(|t| t.to_lowercase().ends_with(".exe"))
            .map(|t| t.to_lowercase());
        let aumid = info.and_then(|i| i.aumid);
        let path_s = path.to_string_lossy().into_owned();
        out.push(Pinned {
            name,
            launch: path_s.clone(),
            icon_source: path_s,
            aumid,
            target_exe,
        });
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Acciones
// ---------------------------------------------------------------------------------------------

/// Abre algo a través del propio Explorador de Windows (`IShellDispatch2::ShellExecute` en la
/// vista del escritorio). Así el programa nace hijo de explorer.exe, con permisos normales,
/// aunque liquid-shell se esté ejecutando como administrador.
fn launch_via_explorer(target: &str, args: &str) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, IDispatch, IServiceProvider};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{
        IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SID_STopLevelBrowser,
        SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
    };
    use windows::core::BSTR;
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let loc = VARIANT::from(0i32); // CSIDL_DESKTOP
        let mut hwnd = 0i32;
        let disp: IDispatch = windows.FindWindowSW(&loc, &VARIANT::default(), SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
        let sp: IServiceProvider = disp.cast()?;
        let browser: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        let bg: IDispatch = view.GetItemObject(SVGIO_BACKGROUND)?;
        let folder: IShellFolderViewDual = bg.cast()?;
        let app: IShellDispatch2 = folder.Application()?.cast()?;
        app.ShellExecute(
            &BSTR::from(target),
            &VARIANT::from(BSTR::from(args)),
            &VARIANT::from(BSTR::new()),
            &VARIANT::from(BSTR::from("open")),
            &VARIANT::from(1i32), // SW_SHOWNORMAL
        )
    }
}

/// Un .exe de una app de la Store (`...\WindowsApps\Paquete_ver_arq__editor\app.exe`) no se
/// puede abrir directamente: hay que abrir su AUMID (`Familia!IdApp`, sacado del manifiesto).
pub fn store_aumid(exe: &str) -> Option<String> {
    let lower = exe.to_lowercase();
    let idx = lower.find("\\windowsapps\\")?;
    let rest = &exe[idx + "\\windowsapps\\".len()..];
    let pkg = rest.split('\\').next()?; // SpotifyAB.SpotifyMusic_1.313.2972.0_x64__zpdnekdrzrea0
    let name = pkg.split('_').next()?;
    let publisher = pkg.rsplit("__").next()?;
    let manifest = std::fs::read_to_string(Path::new(&exe[..idx + "\\windowsapps\\".len()]).join(pkg).join("AppxManifest.xml")).ok()?;
    // Si hay varias aplicaciones, la que lanza este .exe; si no, la primera.
    let file = Path::new(exe).file_name()?.to_string_lossy().to_lowercase();
    let mut first = None;
    for chunk in manifest.split("<Application ").skip(1) {
        let head = chunk.split('>').next().unwrap_or("");
        let attr = |k: &str| head.split(&format!("{k}=\"")).nth(1).and_then(|v| v.split('"').next()).map(String::from);
        let Some(id) = attr("Id") else { continue };
        if first.is_none() {
            first = Some(id.clone());
        }
        if attr("Executable").is_some_and(|e| e.to_lowercase().ends_with(&file)) {
            return Some(format!("{name}_{publisher}!{id}"));
        }
    }
    first.map(|id| format!("{name}_{publisher}!{id}"))
}

pub fn launch(target: &str) {
    if target.to_lowercase().ends_with(".exe") {
        if let Some(aumid) = store_aumid(target) {
            return launch(&format!("shell:AppsFolder\\{aumid}"));
        }
    }
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if launch_via_explorer(target, "").is_ok() {
            return;
        }
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(target),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Abre un programa con argumentos, sin permisos de administrador (a través de Explorer).
pub fn launch_with(file: &str, args: &str) {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if launch_via_explorer(file, args).is_ok() {
            return;
        }
        ShellExecuteW(None, w!("open"), &HSTRING::from(file), &HSTRING::from(args), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn wait_foreground(hwnd: HWND) -> bool {
    for _ in 0..10 {
        if unsafe { GetForegroundWindow() } == hwnd {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}

/// ¿Es una ventana de la herramienta de capturas (Impr Pant, Win+Mayús+S, Recortes)?
pub fn is_capture_tool(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let exe = window_exe(hwnd).unwrap_or_default().to_lowercase();
    exe.ends_with("\\screenclippinghost.exe") || exe.ends_with("\\snippingtool.exe") || exe.ends_with("\\screensketch.exe")
}

/// Pulsa una combinación de teclas (p. ej. Win+A): baja todas y las suelta en orden inverso.
pub fn hotkey(keys: &[VIRTUAL_KEY]) {
    // Las flechas y la tecla Windows son «extendidas»: sin decirlo, Windows toma las flechas por las
    // del teclado numérico, no reconoce la combinación y abre su menú Inicio.
    let mk = |vk: VIRTUAL_KEY, up: bool| {
        let ext = if (0x21..=0x28).contains(&vk.0) || vk.0 == 0x5B { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
        let flags = if up { ext | KEYEVENTF_KEYUP } else { ext };
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, dwExtraInfo: crate::tecla_win::NUESTRA, ..Default::default() } } }
    };
    let mut inputs: Vec<INPUT> = keys.iter().map(|&k| mk(k, false)).collect();
    inputs.extend(keys.iter().rev().map(|&k| mk(k, true)));
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

/// La que está más arriba de `wins` (la usada más recientemente). Al pulsar su icono, Windows trae
/// esa, no la última que se abrió.
pub fn mas_reciente(wins: &[HWND]) -> Option<HWND> {
    if wins.len() > 1 {
        unsafe {
            let mut h = GetTopWindow(None).unwrap_or_default();
            for _ in 0..4000 {
                if h.is_invalid() {
                    break;
                }
                if wins.contains(&h) {
                    return Some(h);
                }
                h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
            }
        }
    }
    wins.last().copied()
}

/// Ventana minimizada que se está restaurando y aún no tiene el foco.
#[derive(Clone, Copy)]
struct Restaurando {
    hwnd: HWND,
    timer: usize,
    desde: std::time::Instant,
}

thread_local! {
    static RESTAURANDO: std::cell::Cell<Option<Restaurando>> = const { std::cell::Cell::new(None) };
}

unsafe extern "system" fn restaurar_timer(_: HWND, _: u32, _: usize, _: u32) {
    seguir_restauracion();
}

/// Deja de esperar a la ventana que se estaba restaurando.
fn olvidar_restauracion() {
    if let Some(r) = RESTAURANDO.take() {
        unsafe {
            let _ = KillTimer(None, r.timer);
        }
    }
}

/// Segunda parte de `focus` con una ventana minimizada: cuando deja de estarlo y no ha tomado el
/// foco ella sola, se le da. La llaman un temporizador corto y los avisos de Windows.
pub fn seguir_restauracion() {
    let Some(r) = RESTAURANDO.get() else { return };
    unsafe {
        let ahora = GetForegroundWindow();
        let espera = r.desde.elapsed();
        if ahora == r.hwnd && !IsIconic(r.hwnd).as_bool() || !IsWindow(Some(r.hwnd)).as_bool() {
            return olvidar_restauracion();
        }
        // Un margen para que la app se active sola al restaurarse; si sigue minimizada, hasta 1 s.
        if IsIconic(r.hwnd).as_bool() && espera.as_millis() < 1000 || espera.as_millis() < 60 {
            return;
        }
    }
    olvidar_restauracion();
    traer(r.hwnd);
}

/// Lleva una ventana al frente de forma fiable (Windows limita `SetForegroundWindow`).
///
/// Minimizada: se restaura como la barra de tareas (SC_RESTORE, sin esperar) y se le da permiso para
/// ponerse delante ella misma. Antes se le daba el foco cuando todavía estaba minimizada; quedaba
/// delante sin haberse activado del todo, y es la sospecha del cursor invisible en la segunda
/// pantalla (se arreglaba con un clic, que es justo lo que activa la ventana).
pub fn focus(hwnd: HWND) {
    olvidar_restauracion();
    unsafe {
        if !IsIconic(hwnd).as_bool() {
            return traer(hwnd);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        if PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0)).is_err() {
            return traer(hwnd);
        }
        let timer = SetTimer(None, 0, 30, Some(restaurar_timer));
        if timer == 0 {
            return traer(hwnd);
        }
        RESTAURANDO.set(Some(Restaurando { hwnd, timer, desde: std::time::Instant::now() }));
    }
}

/// Pone delante una ventana que ya está a la vista.
fn traer(hwnd: HWND) {
    unsafe {
        // El clic en el dock es entrada nuestra, así que Windows nos deja dar el foco: si
        // SetForegroundWindow dice que sí, no hace falta nada más.
        if SetForegroundWindow(hwnd).as_bool() || wait_foreground(hwnd) {
            return;
        }
        // Último recurso (ventanas de administrador, como el Administrador de tareas). Sin el modo
        // Alt+Tab (`false`): ese modo dejaba el cursor invisible en la otra pantalla hasta hacer clic.
        // Tampoco se usa AttachThreadInput ni se simulan teclas: ambos escondían el cursor.
        SwitchToThisWindow(hwnd, false);
    }
}

pub fn minimize(hwnd: HWND) {
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
    }
}

pub fn close(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_de_la_store_actualizada() {
        let p = Pinned {
            name: "Claude".into(),
            launch: String::new(),
            icon_source: String::new(),
            aumid: None,
            target_exe: Some(r"c:\program files\windowsapps\claude_19.9903.1.0_x64__pzs8\app\claude.exe".into()),
        };
        let ventana = |r: &str| p.matches(&AppKey::Exe(r.into()));
        assert!(ventana(r"c:\program files\windowsapps\claude_19.39161.4.0_x64__pzs8\app\claude.exe"));
        assert!(!ventana(r"c:\program files\windowsapps\claude_19.39161.4.0_x64__otro\app\claude.exe"));
        assert!(!ventana(r"c:\program files\windowsapps\spotify_1.0_x64__pzs8\spotify.exe"));
        assert_eq!(sin_version(r"C:\Años\app.exe"), r"C:\Años\app.exe");
    }

    #[test]
    fn squirrel_es_la_misma_app() {
        let fijado = r"C:\Users\ana\AppData\Local\Discord\Discord.exe";
        assert!(squirrel(fijado, r"c:\users\ana\appdata\local\discord\app-1.0.9273\discord.exe"));
        assert!(!squirrel(fijado, r"c:\users\ana\appdata\local\slack\app-4.1.0\slack.exe"));
        assert!(!squirrel(fijado, r"c:\users\ana\appdata\local\discord\otra\discord.exe"));
    }
}
