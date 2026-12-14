//! Instalador de liquid-shell (by JESUS LOPEZ DEV).
//!
//! Un solo .exe que lleva dentro el programa ya compilado y los cursores. Instala en
//! `%LOCALAPPDATA%\Programs\liquid-shell`, deja liquid-shell arrancando con Windows (como
//! administrador, sin avisos), se registra en "Aplicaciones instaladas" y, si se quiere, pone los
//! cursores estilo Mac y desactiva Seelen UI. Con `--desinstalar` lo quita todo.

#![windows_subsystem = "windows"]

use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};
use windows_numerics::Vector2;

const APP: &str = "liquid-shell";
const PUBLISHER: &str = "JESUS LOPEZ DEV";
const REPO: &str = "https://github.com/JesusLopezDAW/liquid-shell";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const WM_STEP: u32 = 0x8000 + 1;
const WM_DONE: u32 = 0x8000 + 2;
const NO_WINDOW: u32 = 0x0800_0000;
/// Prefijo de los problemas conocidos (con solución): se muestran como aviso, no como fallo.
const AVISO: &str = "AVISO|";
/// Alto de la barra de título propia (lógicos).
const CAPTION: f32 = 34.0;
const TIMER_ANIM: usize = 1;

// El programa y los cursores van dentro del instalador.
static EXE: &[u8] = include_bytes!("../../target/release/liquid-shell.exe");
static CURSORES: [(&str, &[u8]); 5] = [
    ("flecha.cur", include_bytes!("../../assets/cursores/flecha.cur")),
    ("mano.cur", include_bytes!("../../assets/cursores/mano.cur")),
    ("texto.cur", include_bytes!("../../assets/cursores/texto.cur")),
    ("espera.ani", include_bytes!("../../assets/cursores/espera.ani")),
    ("segundo-plano.ani", include_bytes!("../../assets/cursores/segundo-plano.ani")),
];
const CURSOR_KEYS: [(&str, &str); 5] = [
    ("Arrow", "flecha.cur"),
    ("Hand", "mano.cur"),
    ("IBeam", "texto.cur"),
    ("Wait", "espera.ani"),
    ("AppStarting", "segundo-plano.ani"),
];

const STEPS: [&str; 6] = [
    "Cerrando la versión anterior",
    "Copiando archivos",
    "Arranque automático",
    "Ajustes",
    "Registrando en Aplicaciones",
    "Abriendo liquid-shell",
];
const UNSTEPS: [&str; 4] = ["Cerrando liquid-shell", "Quitando el arranque", "Devolviendo los cursores", "Borrando archivos"];

// ---------------------------------------------------------------------------------------------
// Utilidades del sistema
// ---------------------------------------------------------------------------------------------

fn install_dir() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("Programs").join(APP)
}

fn creds_exist() -> bool {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join(".claude").join(".credentials.json").exists()
}

/// Ejecuta un programa sin ventana y devuelve su salida.
fn run(cmd: &str, args: &[&str]) -> (bool, String) {
    match Command::new(cmd).args(args).creation_flags(NO_WINDOW).output() {
        Ok(o) => (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned()),
        Err(_) => (false, String::new()),
    }
}

fn open(target: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Escribe un valor creando la clave si no existe (RegSetKeyValueW no la crea).
fn reg_write(root: HKEY, sub: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) {
    unsafe {
        let mut k = HKEY::default();
        if RegCreateKeyExW(root, &HSTRING::from(sub), Some(0), PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut k, None).is_ok() {
            let _ = RegSetValueExW(k, &HSTRING::from(name), Some(0), kind, Some(data));
            let _ = RegCloseKey(k);
        }
    }
}

fn as_bytes(v: &[u16]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2) }
}

fn reg_set_str(root: HKEY, sub: &str, name: &str, value: &str) {
    reg_write(root, sub, name, REG_SZ, as_bytes(&wide(value)));
}

fn reg_set_expand(root: HKEY, sub: &str, name: &str, value: &str) {
    reg_write(root, sub, name, REG_EXPAND_SZ, as_bytes(&wide(value)));
}

fn reg_set_dword(root: HKEY, sub: &str, name: &str, value: u32) {
    reg_write(root, sub, name, REG_DWORD, &value.to_le_bytes());
}

fn reg_get_str(root: HKEY, sub: &str, name: &str) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(root, &HSTRING::from(sub), &HSTRING::from(name), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, None, Some(buf.as_mut_ptr() as _), Some(&mut size))
            .ok()
            .ok()?;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    Some(String::from_utf16_lossy(&buf[..n]))
}

fn apply_cursors() {
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, None, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    }
}

fn seelen_active() -> bool {
    let (ok, out) = run("schtasks", &["/query", "/tn", "\\Seelen\\Seelen UI Service", "/fo", "csv", "/nh"]);
    ok && !out.to_lowercase().contains("deshabilitad") && !out.to_lowercase().contains("disabled")
}

/// Cierra liquid-shell (y la versión antigua "Vidrio") de forma ordenada: así devuelve la barra
/// de tareas antes de sustituirlo.
fn close_running() {
    unsafe {
        for class in [w!("LiquidShellDock"), w!("VidrioDock")] {
            if let Ok(h) = FindWindowW(class, None) {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
    for _ in 0..30 {
        let alive = unsafe { FindWindowW(w!("LiquidShellDock"), None).is_ok() || FindWindowW(w!("VidrioDock"), None).is_ok() };
        if !alive {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    run("taskkill", &["/f", "/im", "liquid-shell.exe"]);
    run("taskkill", &["/f", "/im", "vidrio.exe"]);
    // Servicio de uso de Python de versiones anteriores.
    run("powershell", &["-NoProfile", "-Command", "Get-CimInstance Win32_Process | ? { $_.CommandLine -like '*usage_server.py*' } | % { Stop-Process -Id $_.ProcessId -Force }"]);
    for t in ["\\Vidrio\\Vidrio", "\\Vidrio\\Uso de Claude", "\\liquid-shell\\Uso de Claude"] {
        run("schtasks", &["/delete", "/tn", t, "/f"]);
    }
    if let Ok(rd) = std::fs::read_dir(PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Start Menu\Programs\Startup")) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("Claude usage") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// ¿Sigue vivo algún proceso con ese nombre?
fn process_alive(name: &str) -> bool {
    let (_, out) = run("tasklist", &["/fi", &format!("imagename eq {name}"), "/fo", "csv", "/nh"]);
    out.to_lowercase().contains(&name.to_lowercase())
}

/// Escribe un archivo que quizá está en uso: espera a que se libere y, si sigue bloqueado,
/// aparta el viejo con otro nombre (Windows deja renombrar un programa abierto) y escribe el nuevo.
fn write_replacing(path: &Path, data: &[u8]) -> std::io::Result<()> {
    for _ in 0..30 {
        if !process_alive("liquid-shell.exe") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let mut last = None;
    for _ in 0..10 {
        match std::fs::write(path, data) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    let old = path.with_extension("exe.old");
    let _ = std::fs::remove_file(&old);
    if std::fs::rename(path, &old).is_ok() {
        return std::fs::write(path, data);
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("archivo en uso")))
}

/// Texto para una URL (application/x-www-form-urlencoded).
fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Abre una issue nueva en GitHub con el fallo ya descrito (sin el nombre de usuario en las rutas).
fn report_issue(error: &str) {
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    let clean = if profile.is_empty() { error.to_string() } else { error.replace(&profile, "%USERPROFILE%") };
    let build = run("cmd", &["/c", "ver"]).1.trim().to_string();
    let body = format!(
        "**Qué pasó**\n\nEl instalador mostró: `{clean}`\n\n**Qué estaba haciendo**\n\n(cuéntalo aquí)\n\n**Versión**\n\n- liquid-shell {VERSION}\n- {build}\n"
    );
    let url = format!("{REPO}/issues/new?title={}&labels=bug&body={}", url_encode("Fallo al instalar"), url_encode(&body));
    open(&url);
}

/// Acceso directo del menú Inicio (para abrir liquid-shell a mano si se cierra).
fn start_menu_link() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Start Menu\Programs\liquid-shell.lnk")
}

fn create_shortcut(exe: &Path) {
    let link = start_menu_link();
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath='{}'; $s.WorkingDirectory='{}'; $s.Description='liquid-shell · by {PUBLISHER}'; $s.Save()",
        link.display(),
        exe.display(),
        exe.parent().map(|p| p.display().to_string()).unwrap_or_default()
    );
    run("powershell", &["-NoProfile", "-Command", &ps]);
}

fn task_xml(exe: &Path, user: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Author>{PUBLISHER}</Author><Description>Arranca liquid-shell al iniciar sesión.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{}</Command></Exec></Actions>
</Task>"#,
        exe.display()
    )
}

#[derive(Clone, Copy)]
struct Options {
    autostart: bool,
    cursors: bool,
    seelen: Option<bool>,
}

/// Diario de la última instalación en `%TEMP%\liquid-shell-instalacion.log`: si algo se corta a
/// medias, se sabe en qué paso.
/// Abierto por liquid-shell para actualizar: al acabar bien se cierra solo.
static AUTO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const TIMER_CERRAR: usize = 99;

fn registro(t: &str) {
    use std::io::Write;
    let p = std::env::temp_dir().join("liquid-shell-instalacion.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{s} v{VERSION} {t}");
    }
}

fn install(opts: Options, step: &dyn Fn(usize)) -> Result<(), String> {
    let dir = install_dir();
    step(0);
    close_running();

    step(1);
    std::fs::create_dir_all(dir.join("cursores")).map_err(|e| format!("No se pudo crear {}: {e}", dir.display()))?;
    let exe = dir.join("liquid-shell.exe");
    write_replacing(&exe, EXE).map_err(|e| {
        // Caso conocido: liquid-shell sigue abierto y Windows bloquea su archivo.
        if matches!(e.raw_os_error(), Some(5) | Some(32)) || e.kind() == std::io::ErrorKind::PermissionDenied {
            format!(
                "{AVISO}liquid-shell sigue abierto|No se ha podido cerrar a tiempo para sustituirlo. Ciérralo (clic derecho en el reloj del dock › Salir de liquid-shell) y pulsa Reintentar."
            )
        } else {
            format!("No se pudo copiar el programa: {e}")
        }
    })?;
    for (name, data) in CURSORES {
        let _ = std::fs::write(dir.join("cursores").join(name), data);
    }
    if let Ok(me) = std::env::current_exe() {
        let target = dir.join("liquid-shell-setup.exe");
        if me != target {
            let _ = std::fs::copy(&me, &target);
        }
    }

    step(2);
    let user = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
    if opts.autostart {
        let xml = dir.join("tarea.xml");
        // schtasks lee el XML en UTF-16.
        let mut bytes = vec![0xFF, 0xFE];
        for u in task_xml(&exe, &user).encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        std::fs::write(&xml, bytes).map_err(|e| e.to_string())?;
        let (ok, _) = run("schtasks", &["/create", "/tn", "\\liquid-shell\\liquid-shell", "/xml", &xml.to_string_lossy(), "/f"]);
        let _ = std::fs::remove_file(&xml);
        if !ok {
            return Err("No se pudo registrar el arranque automático.".into());
        }
    } else {
        run("schtasks", &["/delete", "/tn", "\\liquid-shell\\liquid-shell", "/f"]);
    }

    step(3);
    if opts.seelen == Some(true) {
        run("schtasks", &["/change", "/tn", "\\Seelen\\Seelen UI Service", "/disable"]);
        run("taskkill", &["/f", "/im", "seelen-ui.exe"]);
    }
    let cursors_key = r"Control Panel\Cursors";
    if opts.cursors {
        // Respaldo de los cursores de antes (si no eran ya los nuestros).
        let backup = dir.join("cursores").join("respaldo.txt");
        let current = reg_get_str(HKEY_CURRENT_USER, cursors_key, "Arrow").unwrap_or_default();
        if !backup.exists() && !current.to_lowercase().contains("flecha.cur") {
            let mut text = format!("(default)={}\n", reg_get_str(HKEY_CURRENT_USER, cursors_key, "").unwrap_or_default());
            for (k, _) in CURSOR_KEYS {
                text += &format!("{k}={}\n", reg_get_str(HKEY_CURRENT_USER, cursors_key, k).unwrap_or_default());
            }
            let _ = std::fs::write(&backup, text);
        }
        for (k, f) in CURSOR_KEYS {
            reg_set_expand(HKEY_CURRENT_USER, cursors_key, k, &dir.join("cursores").join(f).to_string_lossy());
        }
        reg_set_str(HKEY_CURRENT_USER, cursors_key, "", "liquid-shell (estilo Mac)");
        apply_cursors();
    }

    step(4);
    create_shortcut(&exe);
    let key = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\liquid-shell";
    let setup = dir.join("liquid-shell-setup.exe");
    reg_set_str(HKEY_CURRENT_USER, key, "DisplayName", "liquid-shell");
    reg_set_str(HKEY_CURRENT_USER, key, "DisplayVersion", VERSION);
    reg_set_str(HKEY_CURRENT_USER, key, "Publisher", PUBLISHER);
    reg_set_str(HKEY_CURRENT_USER, key, "DisplayIcon", &exe.to_string_lossy());
    reg_set_str(HKEY_CURRENT_USER, key, "InstallLocation", &dir.to_string_lossy());
    reg_set_str(HKEY_CURRENT_USER, key, "UninstallString", &format!("\"{}\" --desinstalar", setup.display()));
    reg_set_str(HKEY_CURRENT_USER, key, "URLInfoAbout", REPO);
    reg_set_str(HKEY_CURRENT_USER, key, "HelpLink", &format!("{REPO}/issues"));
    reg_set_dword(HKEY_CURRENT_USER, key, "NoModify", 1);
    reg_set_dword(HKEY_CURRENT_USER, key, "NoRepair", 1);
    reg_set_dword(HKEY_CURRENT_USER, key, "EstimatedSize", ((EXE.len() + 400_000) / 1024) as u32);

    step(5);
    if opts.autostart {
        run("schtasks", &["/run", "/tn", "\\liquid-shell\\liquid-shell"]);
    } else {
        open(&exe.to_string_lossy());
    }
    Ok(())
}

fn uninstall(step: &dyn Fn(usize)) -> Result<(), String> {
    let dir = install_dir();
    step(0);
    close_running();
    step(1);
    run("schtasks", &["/delete", "/tn", "\\liquid-shell\\liquid-shell", "/f"]);
    step(2);
    let backup = dir.join("cursores").join("respaldo.txt");
    if let Ok(text) = std::fs::read_to_string(&backup) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let name = if k == "(default)" { "" } else { k };
                reg_set_expand(HKEY_CURRENT_USER, r"Control Panel\Cursors", name, v);
            }
        }
        apply_cursors();
    }
    step(3);
    let _ = std::fs::remove_file(start_menu_link());
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\liquid-shell"));
    }
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                let _ = std::fs::remove_dir_all(&p);
            } else if !p.ends_with("liquid-shell-setup.exe") {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    // El propio instalador se borra cuando termine (no puede borrarse mientras corre).
    let cmd = format!("ping 127.0.0.1 -n 4 > nul & rmdir /s /q \"{}\"", dir.display());
    let _ = Command::new("cmd").args(["/c", &cmd]).creation_flags(NO_WINDOW).spawn();
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Interfaz
// ---------------------------------------------------------------------------------------------

#[derive(Clone, PartialEq)]
enum Screen {
    Welcome,
    Working,
    Done,
    Failed(String),
    ConfirmUninstall,
    Uninstalled,
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Toggle(usize),
    Install,
    Cancel,
    Close,
    Star,
    Ideas,
    Login,
    Uninstall,
    Report,
    Retry,
    Minimize,
}

struct App {
    hwnd: HWND,
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    screen: Screen,
    opts: Options,
    step: usize,
    uninstall_mode: bool,
    hits: Vec<(D2D_RECT_F, Hit)>,
    hover: Option<Hit>,
    scale: f32,
    /// liquid-shell estaba en marcha al abrir el instalador.
    running: bool,
    /// Versión ya instalada (si la hay).
    installed: Option<String>,
    /// Animaciones: interruptores, barra de progreso y aparición.
    anim: [f32; 3],
    progress: f32,
    fade: f32,
    /// La ventana es translúcida (acrílico de Windows detrás).
    glass: bool,
}

thread_local! {
    static APP_STATE: RefCell<Option<App>> = const { RefCell::new(None) };
    static ERR: RefCell<String> = const { RefCell::new(String::new()) };
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
}

fn contains(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

impl App {
    fn text(&self, rt: &ID2D1HwndRenderTarget, brush: &ID2D1SolidColorBrush, t: &str, r: D2D_RECT_F, size: f32, weight: i32, align: DWRITE_TEXT_ALIGNMENT, c: D2D1_COLOR_F) {
        unsafe {
            let Ok(f) = self.dw.CreateTextFormat(w!("Segoe UI Variable Display"), None, DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size * self.scale, w!("es-es")) else { return };
            let _ = f.SetTextAlignment(align);
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            brush.SetColor(&c);
            let wtxt: Vec<u16> = t.encode_utf16().collect();
            rt.DrawText(&wtxt, &f, &r, brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    fn rr(&self, rt: &ID2D1HwndRenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, radius: f32, c: D2D1_COLOR_F) {
        unsafe {
            brush.SetColor(&c);
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: radius * self.scale, radiusY: radius * self.scale }, brush);
        }
    }

    fn button(&mut self, rt: &ID2D1HwndRenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F, label: &str, h: Hit, primary: bool) {
        let hover = self.hover == Some(h);
        let c = if primary {
            if hover { rgba(255, 150, 105, 1.0) } else { rgba(232, 130, 90, 1.0) }
        } else {
            rgba(255, 255, 255, if hover { 0.16 } else { 0.08 })
        };
        self.rr(rt, brush, r, 12.0, c);
        self.text(rt, brush, label, r, 14.0, 600, DWRITE_TEXT_ALIGNMENT_CENTER, rgba(255, 255, 255, 1.0));
        self.hits.push((r, h));
    }

    /// Logotipo: icono de cristal + "liquid" (blanco, grueso) + "shell" (fino, degradado).
    fn logo(&self, rt: &ID2D1HwndRenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32) {
        let s = self.scale;
        unsafe {
            // Icono (el mismo dibujo que assets/icono.ico).
            let ic = D2D_RECT_F { left: x, top: y, right: x + 44.0 * s, bottom: y + 44.0 * s };
            self.rr(rt, brush, ic, 11.0, rgba(34, 35, 46, 1.0));
            brush.SetColor(&rgba(255, 255, 255, 0.22));
            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ic, radiusX: 11.0 * s, radiusY: 11.0 * s }, brush, 1.0 * s, None);
            let cx = x + 22.0 * s;
            self.rr(rt, brush, D2D_RECT_F { left: cx - 8.5 * s, top: y + 7.0 * s, right: cx + 8.5 * s, bottom: y + 13.0 * s }, 3.0, rgba(4, 4, 6, 1.0));
            brush.SetColor(&rgba(95, 214, 138, 1.0));
            rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + 5.5 * s, Y: y + 10.0 * s }, radiusX: 1.2 * s, radiusY: 1.2 * s }, brush);
            let dock = D2D_RECT_F { left: x + 7.0 * s, top: y + 27.0 * s, right: x + 37.0 * s, bottom: y + 37.0 * s };
            self.rr(rt, brush, dock, 5.0, rgba(255, 255, 255, 0.20));
            for (i, c) in [rgba(232, 130, 90, 1.0), rgba(122, 162, 247, 1.0), rgba(95, 214, 138, 1.0)].iter().enumerate() {
                let x0 = x + 10.0 * s + i as f32 * 8.5 * s;
                self.rr(rt, brush, D2D_RECT_F { left: x0, top: y + 29.0 * s, right: x0 + 6.5 * s, bottom: y + 35.0 * s }, 1.8, *c);
            }
            // Palabras
            let make = |weight: i32| {
                self.dw.CreateTextFormat(w!("Segoe UI Variable Display"), None, DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 34.0 * s, w!("es-es")).ok()
            };
            let (Some(bold), Some(light)) = (make(800), make(300)) else { return };
            let a: Vec<u16> = "liquid".encode_utf16().collect();
            let b: Vec<u16> = "shell".encode_utf16().collect();
            let tx = x + 56.0 * s;
            let Ok(la) = self.dw.CreateTextLayout(&a, &bold, 1000.0, 100.0) else { return };
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = la.GetMetrics(&mut m);
            let ty = y - 4.0 * s;
            brush.SetColor(&rgba(255, 255, 255, 1.0));
            rt.DrawTextLayout(Vector2 { X: tx, Y: ty }, &la, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            let Ok(lb) = self.dw.CreateTextLayout(&b, &light, 1000.0, 100.0) else { return };
            let mut mb = DWRITE_TEXT_METRICS::default();
            let _ = lb.GetMetrics(&mut mb);
            let bx = tx + m.widthIncludingTrailingWhitespace + 1.0 * s;
            let stops = [
                windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP { position: 0.0, color: rgba(255, 150, 105, 1.0) },
                windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP { position: 1.0, color: rgba(122, 162, 247, 1.0) },
            ];
            if let Ok(coll) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: bx, Y: ty },
                    endPoint: Vector2 { X: bx + mb.width, Y: ty + mb.height },
                };
                if let Ok(grad) = rt.CreateLinearGradientBrush(&props, None, &coll) {
                    rt.DrawTextLayout(Vector2 { X: bx, Y: ty }, &lb, &grad, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
            }
        }
    }

    /// Miniatura de liquid-shell: pantalla con la isla arriba y el dock abajo.
    fn preview(&self, rt: &ID2D1HwndRenderTarget, brush: &ID2D1SolidColorBrush, r: D2D_RECT_F) {
        let s = self.scale;
        unsafe {
            self.rr(rt, brush, r, 12.0, rgba(30, 34, 52, 1.0));
            // Fondo de escritorio: dos luces suaves.
            for (fx, fy, rad, c) in [(0.2, 0.25, 90.0, rgba(232, 130, 90, 0.10)), (0.85, 0.7, 100.0, rgba(122, 162, 247, 0.10))] {
                for k in 0..5 {
                    let f = 1.0 - k as f32 / 5.0;
                    brush.SetColor(&c);
                    let rr = rad * s * f;
                    rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: r.left + (r.right - r.left) * fx, Y: r.top + (r.bottom - r.top) * fy }, radiusX: rr, radiusY: rr }, brush);
                    rt.PopAxisAlignedClip();
                }
            }
            let cx = (r.left + r.right) / 2.0;
            // Isla
            self.rr(rt, brush, D2D_RECT_F { left: cx - 34.0 * s, top: r.top + 7.0 * s, right: cx + 34.0 * s, bottom: r.top + 19.0 * s }, 6.0, rgba(6, 6, 8, 1.0));
            brush.SetColor(&rgba(95, 214, 138, 1.0));
            rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: cx + 26.0 * s, Y: r.top + 13.0 * s }, radiusX: 2.2 * s, radiusY: 2.2 * s }, brush);
            // Dock
            let dw = 150.0 * s;
            let dock = D2D_RECT_F { left: cx - dw / 2.0, top: r.bottom - 30.0 * s, right: cx + dw / 2.0, bottom: r.bottom - 8.0 * s };
            self.rr(rt, brush, dock, 8.0, rgba(255, 255, 255, 0.16));
            let cols = [rgba(240, 185, 60, 1.0), rgba(66, 133, 244, 1.0), rgba(40, 140, 230, 1.0), rgba(232, 130, 90, 1.0), rgba(30, 215, 96, 1.0), rgba(95, 214, 138, 0.9), rgba(255, 255, 255, 0.85)];
            let n = cols.len() as f32;
            let step = (dw - 16.0 * s) / n;
            for (i, c) in cols.iter().enumerate() {
                let x0 = dock.left + 8.0 * s + step * i as f32 + 2.0 * s;
                self.rr(rt, brush, D2D_RECT_F { left: x0, top: dock.top + 4.0 * s, right: x0 + step - 4.0 * s, bottom: dock.bottom - 4.0 * s }, 3.5, *c);
            }
        }
    }

    /// Interruptor con animación (0 = apagado, 1 = encendido).
    fn switch(&self, rt: &ID2D1HwndRenderTarget, brush: &ID2D1SolidColorBrush, sw: D2D_RECT_F, t: f32) {
        let s = self.scale;
        let off = rgba(255, 255, 255, 0.18);
        let on = rgba(52, 199, 89, 1.0);
        let c = D2D1_COLOR_F { r: off.r + (on.r - off.r) * t, g: off.g + (on.g - off.g) * t, b: off.b + (on.b - off.b) * t, a: off.a + (on.a - off.a) * t };
        self.rr(rt, brush, sw, 13.0, c);
        let kx = sw.left + 13.0 * s + (sw.right - sw.left - 26.0 * s) * t;
        unsafe {
            brush.SetColor(&rgba(255, 255, 255, 1.0));
            rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: kx, Y: (sw.top + sw.bottom) / 2.0 }, radiusX: 10.5 * s, radiusY: 10.5 * s }, brush);
        }
    }

    /// Avanza las animaciones. Devuelve `true` si siguen moviéndose.
    fn animate(&mut self) -> bool {
        let targets = [self.opts.autostart, self.opts.cursors, self.opts.seelen.unwrap_or(false)];
        let mut moving = false;
        for (a, t) in self.anim.iter_mut().zip(targets) {
            let goal = if t { 1.0 } else { 0.0 };
            *a += (goal - *a) * 0.28;
            if (goal - *a).abs() < 0.01 {
                *a = goal;
            } else {
                moving = true;
            }
        }
        let steps = if self.uninstall_mode { UNSTEPS.len() } else { STEPS.len() } as f32;
        let goal = match self.screen {
            Screen::Working => (self.step as f32 + 0.6) / steps,
            Screen::Done | Screen::Uninstalled => 1.0,
            _ => 0.0,
        };
        self.progress += (goal - self.progress) * 0.18;
        if (goal - self.progress).abs() > 0.002 {
            moving = true;
        } else {
            self.progress = goal;
        }
        if self.fade < 1.0 {
            self.fade = (self.fade + 0.12).min(1.0);
            moving = true;
        }
        moving
    }

    fn paint(&mut self) {
        let Some(rt) = self.rt.clone() else { return };
        let s = self.scale;
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let (w, h) = (rc.right as f32, rc.bottom as f32);
        self.hits.clear();
        unsafe {
            rt.BeginDraw();
            // Fondo de cristal: velo oscuro translúcido sobre el acrílico de Windows (si la ventana
            // no admite transparencia, queda opaco y se ve igual de bien).
            rt.Clear(Some(&rgba(14, 14, 19, if self.glass { 0.78 } else { 1.0 })));
            let Ok(brush) = rt.CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None) else { return };
            // Luces de fondo (cristal)
            for (cx, cy, rad, c) in [(0.15, 0.0, 260.0, rgba(232, 130, 90, 0.16)), (0.95, 0.15, 230.0, rgba(122, 162, 247, 0.14)), (0.5, 1.05, 300.0, rgba(95, 214, 138, 0.06))] {
                for k in 0..6 {
                    let f = 1.0 - k as f32 / 6.0;
                    brush.SetColor(&D2D1_COLOR_F { a: c.a * 0.35, ..c });
                    let r = rad * s * f;
                    rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: w * cx, Y: h * cy }, radiusX: r, radiusY: r }, &brush);
                }
            }
            let pad = 36.0 * s;
            let (l, r) = (pad, w - pad);
            let white = rgba(255, 255, 255, 1.0);
            let muted = rgba(255, 255, 255, 0.60);
            let accent = rgba(232, 130, 90, 1.0);

            // Barra de título propia: nombre y botones de minimizar y cerrar.
            let cap_title = match (&self.screen, self.uninstall_mode) {
                (_, true) => "Desinstalar liquid-shell",
                _ if self.installed.is_some() => "Actualizar liquid-shell",
                _ => "Instalar liquid-shell",
            };
            self.text(&rt, &brush, cap_title, D2D_RECT_F { left: 18.0 * s, top: 0.0, right: w * 0.6, bottom: CAPTION * s }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, rgba(255, 255, 255, 0.55));
            for (i, (hit, glyph)) in [(Hit::Minimize, "\u{2013}"), (Hit::Close, "\u{2715}")].into_iter().enumerate() {
                let br = D2D_RECT_F { left: w - (2 - i) as f32 * 46.0 * s, top: 0.0, right: w - (1 - i) as f32 * 46.0 * s, bottom: CAPTION * s };
                if self.hover == Some(hit) {
                    brush.SetColor(&if hit == Hit::Close { rgba(232, 17, 35, 0.9) } else { rgba(255, 255, 255, 0.10) });
                    rt.FillRectangle(&br, &brush);
                }
                self.text(&rt, &brush, glyph, br, 12.0, 400, DWRITE_TEXT_ALIGNMENT_CENTER, white);
                self.hits.push((br, hit));
            }

            // Cabecera
            let top0 = CAPTION * s + 10.0 * s;
            self.logo(&rt, &brush, l, top0 + 2.0 * s);
            self.text(&rt, &brush, "Dock de cristal, Dynamic Island y", D2D_RECT_F { left: l, top: top0 + 46.0 * s, right: r, bottom: top0 + 66.0 * s }, 13.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            self.text(&rt, &brush, "centro de control para Windows 11", D2D_RECT_F { left: l, top: top0 + 64.0 * s, right: r, bottom: top0 + 84.0 * s }, 13.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
            self.text(&rt, &brush, "by JESUS LOPEZ DEV", D2D_RECT_F { left: l, top: top0 + 86.0 * s, right: r, bottom: top0 + 106.0 * s }, 12.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, accent);
            self.preview(&rt, &brush, D2D_RECT_F { left: r - 236.0 * s, top: top0 + 2.0 * s, right: r, bottom: top0 + 114.0 * s });

            let card = D2D_RECT_F { left: l, top: top0 + 128.0 * s, right: r, bottom: h - 96.0 * s };
            self.rr(&rt, &brush, card, 16.0, rgba(255, 255, 255, 0.06));
            let inner = D2D_RECT_F { left: card.left + 20.0 * s, top: card.top + 16.0 * s, right: card.right - 20.0 * s, bottom: card.bottom - 16.0 * s };
            let bottom_row = D2D_RECT_F { left: l, top: h - 76.0 * s, right: r, bottom: h - 32.0 * s };

            match self.screen.clone() {
                Screen::Welcome => {
                    let mut rows: Vec<(&str, &str, bool)> = vec![
                        ("Arrancar con Windows", "Recomendado: se abre solo al iniciar sesión, sin avisos", self.opts.autostart),
                        ("Cursores estilo Mac", "Flecha, mano y rueda de espera; se pueden quitar al desinstalar", self.opts.cursors),
                    ];
                    if let Some(v) = self.opts.seelen {
                        rows.push(("Desactivar Seelen UI", "Está activo y chocaría con liquid-shell", v));
                    }
                    let mut y = inner.top;
                    for (i, (title, sub, on)) in rows.iter().enumerate() {
                        let row = D2D_RECT_F { left: inner.left, top: y, right: inner.right, bottom: y + 52.0 * s };
                        self.hits.push((row, Hit::Toggle(i)));
                        self.text(&rt, &brush, title, D2D_RECT_F { bottom: y + 28.0 * s, ..row }, 15.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, white);
                        self.text(&rt, &brush, sub, D2D_RECT_F { top: y + 26.0 * s, right: row.right - 70.0 * s, ..row }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                        // Interruptor
                        let sw = D2D_RECT_F { left: row.right - 48.0 * s, top: y + 14.0 * s, right: row.right, bottom: y + 40.0 * s };
                        let _ = on;
                        self.switch(&rt, &brush, sw, self.anim[i.min(2)]);
                        y += 60.0 * s;
                    }
                    if self.running {
                        self.text(&rt, &brush, "liquid-shell está abierto: se cerrará un momento y volverá a abrirse solo.", D2D_RECT_F { top: inner.bottom - 62.0 * s, bottom: inner.bottom - 42.0 * s, ..inner }, 12.0, 600, DWRITE_TEXT_ALIGNMENT_LEADING, rgba(255, 179, 71, 1.0));
                    }
                    if let Some(old) = &self.installed {
                        let txt = if old.is_empty() {
                            format!("Se actualizará a la v{VERSION}")
                        } else if old == VERSION {
                            format!("Ya tienes la v{VERSION}: se reinstalará")
                        } else {
                            format!("Instalada v{old}  →  nueva v{VERSION}")
                        };
                        self.text(&rt, &brush, &txt, D2D_RECT_F { top: inner.bottom - 84.0 * s, bottom: inner.bottom - 64.0 * s, ..inner }, 12.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, rgba(122, 162, 247, 1.0));
                    }
                    let login = if creds_exist() { "Claude: sesión de Claude Code encontrada" } else { "Claude: al terminar podrás iniciar sesión para ver tus límites" };
                    self.text(&rt, &brush, login, D2D_RECT_F { top: inner.bottom - 40.0 * s, bottom: inner.bottom - 20.0 * s, ..inner }, 12.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                    self.text(&rt, &brush, &format!("Se instalará en {}", install_dir().display()), D2D_RECT_F { top: inner.bottom - 20.0 * s, ..inner }, 11.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, rgba(255, 255, 255, 0.40));
                    self.button(&rt, &brush, D2D_RECT_F { left: bottom_row.left, right: bottom_row.left + 130.0 * s, ..bottom_row }, "Cancelar", Hit::Cancel, false);
                    let installed = install_dir().join("liquid-shell.exe").exists();
                    self.button(&rt, &brush, D2D_RECT_F { left: bottom_row.right - 200.0 * s, ..bottom_row }, if installed { "Actualizar" } else { "Instalar" }, Hit::Install, true);
                }
                Screen::ConfirmUninstall => {
                    self.text(&rt, &brush, "¿Desinstalar liquid-shell?", D2D_RECT_F { bottom: inner.top + 40.0 * s, ..inner }, 20.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, white);
                    let lines = [
                        "Se quitará el arranque automático y se borrarán los archivos.",
                        "La barra de tareas de Windows y tus cursores vuelven a como estaban.",
                        "Tu configuración (apps fijadas y orden) se conserva por si vuelves.",
                    ];
                    let mut y = inner.top + 52.0 * s;
                    for t in lines {
                        self.text(&rt, &brush, t, D2D_RECT_F { top: y, bottom: y + 24.0 * s, ..inner }, 13.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                        y += 26.0 * s;
                    }
                    self.button(&rt, &brush, D2D_RECT_F { left: bottom_row.left, right: bottom_row.left + 130.0 * s, ..bottom_row }, "Cancelar", Hit::Cancel, false);
                    self.button(&rt, &brush, D2D_RECT_F { left: bottom_row.right - 200.0 * s, ..bottom_row }, "Desinstalar", Hit::Uninstall, true);
                }
                Screen::Working => {
                    let steps: &[&str] = if self.uninstall_mode { &UNSTEPS } else { &STEPS };
                    let title = if self.uninstall_mode { "Desinstalando…" } else { "Instalando…" };
                    self.text(&rt, &brush, title, D2D_RECT_F { bottom: inner.top + 36.0 * s, ..inner }, 20.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, white);
                    // Barra de progreso
                    let bar = D2D_RECT_F { left: inner.left, top: inner.top + 46.0 * s, right: inner.right, bottom: inner.top + 54.0 * s };
                    self.rr(&rt, &brush, bar, 4.0, rgba(255, 255, 255, 0.12));
                    let _ = steps.len();
                    self.rr(&rt, &brush, D2D_RECT_F { right: bar.left + (bar.right - bar.left) * self.progress.clamp(0.02, 1.0), ..bar }, 4.0, accent);
                    let mut y = inner.top + 70.0 * s;
                    for (i, t) in steps.iter().enumerate() {
                        let (mark, c) = if i < self.step { ("✓", rgba(95, 214, 138, 1.0)) } else if i == self.step { ("•", accent) } else { ("·", rgba(255, 255, 255, 0.35)) };
                        self.text(&rt, &brush, mark, D2D_RECT_F { left: inner.left, top: y, right: inner.left + 20.0 * s, bottom: y + 24.0 * s }, 14.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, c);
                        self.text(&rt, &brush, t, D2D_RECT_F { left: inner.left + 24.0 * s, top: y, right: inner.right, bottom: y + 24.0 * s }, 13.5, if i == self.step { 700 } else { 500 }, DWRITE_TEXT_ALIGNMENT_LEADING, if i <= self.step { white } else { muted });
                        y += 28.0 * s;
                    }
                }
                Screen::Done => {
                    self.text(&rt, &brush, "✓  ¡Listo! liquid-shell ya está en marcha", D2D_RECT_F { bottom: inner.top + 36.0 * s, ..inner }, 20.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, rgba(95, 214, 138, 1.0));
                    let tips = [
                        "Dock abajo: arrastra iconos para ordenarlos; clic derecho para fijar o cerrar.",
                        "Isla arriba: pasa el ratón para música, Claude, portapapeles y captura.",
                        "Elemento de Claude: productividad y uso detallado. Bandeja: centro de control.",
                        "Se desinstala desde Configuración › Aplicaciones, como cualquier programa.",
                    ];
                    let mut y = inner.top + 46.0 * s;
                    for t in tips {
                        self.text(&rt, &brush, t, D2D_RECT_F { top: y, bottom: y + 22.0 * s, ..inner }, 12.5, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                        y += 24.0 * s;
                    }
                    let row = D2D_RECT_F { left: inner.left, top: inner.bottom - 44.0 * s, right: inner.right, bottom: inner.bottom };
                    let third = (row.right - row.left - 16.0 * s) / 3.0;
                    let mut x = row.left;
                    if !creds_exist() {
                        self.button(&rt, &brush, D2D_RECT_F { left: x, right: x + third, ..row }, "Iniciar sesión en Claude", Hit::Login, false);
                        x += third + 8.0 * s;
                    }
                    self.button(&rt, &brush, D2D_RECT_F { left: x, right: x + third, ..row }, "★  Estrella en GitHub", Hit::Star, false);
                    x += third + 8.0 * s;
                    self.button(&rt, &brush, D2D_RECT_F { left: x, right: x + third, ..row }, "Proponer mejoras", Hit::Ideas, false);
                    self.button(&rt, &brush, D2D_RECT_F { left: bottom_row.right - 200.0 * s, ..bottom_row }, "Cerrar", Hit::Close, true);
                }
                Screen::Uninstalled => {
                    self.text(&rt, &brush, "liquid-shell se ha desinstalado", D2D_RECT_F { bottom: inner.top + 36.0 * s, ..inner }, 20.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, white);
                    self.text(&rt, &brush, "La barra de tareas de Windows vuelve a estar como antes. ¡Gracias por probarlo!", D2D_RECT_F { top: inner.top + 46.0 * s, bottom: inner.top + 70.0 * s, ..inner }, 13.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                    self.button(&rt, &brush, D2D_RECT_F { left: bottom_row.right - 200.0 * s, ..bottom_row }, "Cerrar", Hit::Close, true);
                }
                Screen::Failed(e) if e.starts_with(AVISO) => {
                    let rest = &e[AVISO.len()..];
                    let (title, msg) = rest.split_once('|').unwrap_or((rest, ""));
                    self.text(&rt, &brush, title, D2D_RECT_F { bottom: inner.top + 36.0 * s, ..inner }, 20.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, rgba(255, 179, 71, 1.0));
                    if let Ok(f) = self.dw.CreateTextFormat(w!("Segoe UI Variable Display"), None, DWRITE_FONT_WEIGHT(500), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 13.5 * s, w!("es-es")) {
                        brush.SetColor(&muted);
                        let wtxt: Vec<u16> = msg.encode_utf16().collect();
                        rt.DrawText(&wtxt, &f, &D2D_RECT_F { top: inner.top + 48.0 * s, ..inner }, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    self.button(&rt, &brush, D2D_RECT_F { left: bottom_row.left, right: bottom_row.left + 130.0 * s, ..bottom_row }, "Cerrar", Hit::Close, false);
                    self.button(&rt, &brush, D2D_RECT_F { left: bottom_row.right - 200.0 * s, ..bottom_row }, "Reintentar", Hit::Retry, true);
                }
                Screen::Failed(e) => {
                    self.text(&rt, &brush, "No se pudo completar", D2D_RECT_F { bottom: inner.top + 36.0 * s, ..inner }, 20.0, 700, DWRITE_TEXT_ALIGNMENT_LEADING, rgba(255, 107, 107, 1.0));
                    self.text(&rt, &brush, &e, D2D_RECT_F { top: inner.top + 46.0 * s, bottom: inner.top + 90.0 * s, ..inner }, 13.0, 500, DWRITE_TEXT_ALIGNMENT_LEADING, muted);
                    self.button(&rt, &brush, D2D_RECT_F { left: bottom_row.left, right: bottom_row.left + 200.0 * s, ..bottom_row }, "Avisar del fallo", Hit::Report, false);
                    self.button(&rt, &brush, D2D_RECT_F { left: bottom_row.right - 200.0 * s, ..bottom_row }, "Cerrar", Hit::Close, true);
                }
            }
            let _ = rt.EndDraw(None, None);
        }
    }

    fn start_work(&mut self) {
        self.screen = Screen::Working;
        self.step = 0;
        let hwnd = self.hwnd.0 as isize;
        let opts = self.opts;
        let un = self.uninstall_mode;
        std::thread::spawn(move || {
            let post = |m: u32, wp: usize, lp: isize| unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as _)), m, WPARAM(wp), LPARAM(lp));
            };
            let step = |i: usize| {
                registro(&format!("paso {i}"));
                post(WM_STEP, i, 0)
            };
            registro(if un { "desinstalar" } else { "instalar" });
            let r = if un { uninstall(&step) } else { install(opts, &step) };
            registro(&format!("fin: {r:?}"));
            match r {
                Ok(()) => post(WM_DONE, 0, 0),
                Err(e) => {
                    let p = Box::into_raw(Box::new(e));
                    post(WM_DONE, 1, p as isize);
                }
            }
        });
    }

    fn click(&mut self, x: f32, y: f32) {
        let Some(h) = self.hits.iter().rev().find(|(r, _)| contains(r, x, y)).map(|(_, h)| *h) else { return };
        self.act(h);
    }

    fn act(&mut self, h: Hit) {
        match h {
            Hit::Toggle(0) => self.opts.autostart = !self.opts.autostart,
            Hit::Toggle(1) => self.opts.cursors = !self.opts.cursors,
            Hit::Toggle(_) => self.opts.seelen = self.opts.seelen.map(|v| !v),
            Hit::Install | Hit::Uninstall | Hit::Retry => self.start_work(),
            Hit::Minimize => unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            Hit::Cancel | Hit::Close => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            Hit::Star => open(REPO),
            Hit::Ideas => open(&format!("{REPO}/issues")),
            Hit::Report => {
                if let Screen::Failed(e) = &self.screen {
                    report_issue(e);
                }
            }
            Hit::Login => {
                // Claude Code: si está instalado, se abre para hacer /login; si no, su página.
                let (has, _) = run("where", &["claude"]);
                if has {
                    let _ = Command::new("cmd").args(["/c", "start", "Claude Code", "cmd", "/k", "echo Escribe /login para iniciar sesion y luego /exit & claude"]).spawn();
                } else {
                    open("https://claude.com/product/claude-code");
                }
            }
        }
    }
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP_STATE.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let x = (lp.0 & 0xFFFF) as i16 as f32;
        let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
        match msg {
            // Sin la barra de título de Windows: el contenido ocupa toda la ventana (conserva
            // la sombra y las esquinas redondeadas de Windows 11).
            WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
            WM_NCHITTEST => {
                let mut wr = RECT::default();
                let _ = GetWindowRect(hwnd, &mut wr);
                let px = (lp.0 & 0xFFFF) as i16 as i32 - wr.left;
                let py = ((lp.0 >> 16) & 0xFFFF) as i16 as i32 - wr.top;
                let s = with_app(|a| a.scale).unwrap_or(1.0);
                let buttons = (wr.right - wr.left) - (92.0 * s) as i32;
                if py >= 0 && py < (CAPTION * s) as i32 && px < buttons {
                    LRESULT(HTCAPTION as isize)
                } else {
                    LRESULT(HTCLIENT as isize)
                }
            }
            WM_TIMER if wp.0 == TIMER_ANIM => {
                let moving = with_app(|a| a.animate()).unwrap_or(false);
                let _ = InvalidateRect(Some(hwnd), None, false);
                if !moving {
                    let _ = KillTimer(Some(hwnd), TIMER_ANIM);
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let key = wp.0 as u16;
                let action = with_app(|a| match (&a.screen, key) {
                    (Screen::Working, _) => None,
                    (Screen::Welcome, k) if k == VK_RETURN.0 => Some(Hit::Install),
                    (Screen::ConfirmUninstall, k) if k == VK_RETURN.0 => Some(Hit::Uninstall),
                    (_, k) if k == VK_RETURN.0 || k == VK_ESCAPE.0 => Some(Hit::Close),
                    _ => None,
                })
                .flatten();
                if let Some(h) = action {
                    with_app(|a| a.act(h));
                    let _ = SetTimer(Some(hwnd), TIMER_ANIM, 15, None);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                with_app(|a| a.paint());
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_SIZE => {
                with_app(|a| {
                    if let Some(rt) = &a.rt {
                        let _ = rt.Resize(&D2D_SIZE_U { width: (lp.0 & 0xFFFF) as u32, height: ((lp.0 >> 16) & 0xFFFF) as u32 });
                    }
                });
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let changed = with_app(|a| {
                    let h = a.hits.iter().rev().find(|(r, _)| contains(r, x, y)).map(|(_, h)| *h);
                    let c = h != a.hover;
                    a.hover = h;
                    c
                });
                if changed == Some(true) {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                let hand = with_app(|a| a.hover.is_some()).unwrap_or(false);
                SetCursor(LoadCursorW(None, if hand { IDC_HAND } else { IDC_ARROW }).ok());
                LRESULT(0)
            }
            WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => LRESULT(1),
            WM_LBUTTONUP => {
                with_app(|a| a.click(x, y));
                let _ = SetTimer(Some(hwnd), TIMER_ANIM, 15, None);
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_STEP => {
                with_app(|a| a.step = wp.0);
                let _ = SetTimer(Some(hwnd), TIMER_ANIM, 15, None);
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_DONE => {
                with_app(|a| {
                    a.screen = if wp.0 == 0 {
                        if a.uninstall_mode { Screen::Uninstalled } else { Screen::Done }
                    } else {
                        let e = *Box::from_raw(lp.0 as *mut String);
                        Screen::Failed(e)
                    };
                });
                let _ = SetTimer(Some(hwnd), TIMER_ANIM, 15, None);
                let _ = InvalidateRect(Some(hwnd), None, false);
                if wp.0 == 0 && AUTO.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = SetTimer(Some(hwnd), TIMER_CERRAR, 1800, None);
                }
                LRESULT(0)
            }
            WM_TIMER if wp.0 == TIMER_CERRAR => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn main() -> windows::core::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let uninstall_mode = args.iter().any(|a| a == "--desinstalar");
    // `--actualizar`: lo abre liquid-shell al pulsar "Actualizar"; empieza solo, con las opciones
    // de la instalación anterior.
    let auto_update = args.iter().any(|a| a == "--actualizar");
    unsafe {
        // Hace falta ser administrador para registrar el arranque elevado: se pide una vez.
        if !IsUserAnAdmin().as_bool() {
            let me = std::env::current_exe().unwrap_or_default();
            let params = if uninstall_mode { "--desinstalar" } else if auto_update { "--actualizar" } else { "" };
            let r = ShellExecuteW(None, w!("runas"), &HSTRING::from(me.as_os_str()), &HSTRING::from(params), PCWSTR::null(), SW_SHOWNORMAL);
            if r.0 as isize <= 32 {
                MessageBoxW(None, w!("Hace falta permiso de administrador para instalar liquid-shell."), w!("liquid-shell"), MB_ICONINFORMATION);
            }
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("LiquidShellSetup"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(Some(hinst.into()), PCWSTR(1 as _)).or_else(|_| LoadIconW(None, IDI_APPLICATION))?,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let title = if uninstall_mode {
            w!("Desinstalar liquid-shell")
        } else if install_dir().join("liquid-shell.exe").exists() {
            w!("Actualizar liquid-shell")
        } else {
            w!("Instalar liquid-shell")
        };
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("LiquidShellSetup"),
            title,
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            100,
            100,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        let on: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
        // Esquinas redondeadas y acrílico de Windows 11 detrás de toda la ventana.
        let round: i32 = 2;
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(33), &round as *const _ as _, 4);
        let acrylic: i32 = 3;
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(38), &acrylic as *const _ as _, 4);
        let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 });
        // Tamaño según la escala de la pantalla, centrado.
        let dpi = GetDpiForWindow(hwnd).max(96);
        let scale = dpi as f32 / 96.0;
        let (cw, ch) = ((660.0 * scale) as i32, (560.0 * scale) as i32);
        let mut r = RECT { left: 0, top: 0, right: cw, bottom: ch };
        let _ = AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, false, WINDOW_EX_STYLE::default(), dpi);
        let (ww, wh) = (r.right - r.left, r.bottom - r.top);
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let _ = SetWindowPos(hwnd, None, (sw - ww) / 2, (sh - wh) / 2, ww, wh, SWP_NOZORDER | SWP_FRAMECHANGED);

        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let props = |mode| D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: mode },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U { width: rc.right as u32, height: rc.bottom as u32 },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        // Con transparencia si se puede (se ve el acrílico); si no, opaco.
        let (rt, glass) = match d2d.CreateHwndRenderTarget(&props(D2D1_ALPHA_MODE_PREMULTIPLIED), &hprops) {
            Ok(rt) => (Some(rt), true),
            Err(_) => (d2d.CreateHwndRenderTarget(&props(D2D1_ALPHA_MODE_IGNORE), &hprops).ok(), false),
        };
        let installed = install_dir().join("liquid-shell.exe").exists().then(|| {
            reg_get_str(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Uninstall\liquid-shell", "DisplayVersion").unwrap_or_default()
        });
        // Recordar las opciones de la instalación anterior.
        let autostart = installed.is_none() || run("schtasks", &["/query", "/tn", "\\liquid-shell\\liquid-shell"]).0;
        let cursors = installed.is_none()
            || reg_get_str(HKEY_CURRENT_USER, r"Control Panel\Cursors", "Arrow").is_some_and(|a| a.to_lowercase().contains("flecha.cur"));
        let seelen = if uninstall_mode { None } else { seelen_active().then_some(true) };
        APP_STATE.with(|a| {
            *a.borrow_mut() = Some(App {
                hwnd,
                d2d,
                dw,
                rt,
                screen: if uninstall_mode { Screen::ConfirmUninstall } else { Screen::Welcome },
                opts: Options { autostart, cursors, seelen },
                step: 0,
                uninstall_mode,
                hits: Vec::new(),
                hover: None,
                scale,
                running: process_alive("liquid-shell.exe"),
                installed,
                anim: [autostart as u8 as f32, cursors as u8 as f32, seelen.unwrap_or(false) as u8 as f32],
                progress: 0.0,
                fade: 1.0,
                glass,
            })
        });
        let _ = ERR.with(|e| e.borrow().len());
        let _ = ShowWindow(hwnd, SW_SHOW);
        if auto_update && !uninstall_mode && install_dir().join("liquid-shell.exe").exists() {
            AUTO.store(true, std::sync::atomic::Ordering::Relaxed);
            with_app(|a| a.start_work());
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        with_app(|a| {
            let _ = &a.d2d;
        });
        registro("ventana cerrada");
        // Salir sin liberar Direct2D durante el cierre del proceso (fallaba con 0x87A).
        let _ = windows::Win32::System::Threading::TerminateProcess(windows::Win32::System::Threading::GetCurrentProcess(), 0);
    }
    Ok(())
}
