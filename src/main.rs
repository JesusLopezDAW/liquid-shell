//! liquid-shell: dock nativo de cristal para Windows 11.
//!
//! Un solo hilo de interfaz con bucle de mensajes. Los cambios de ventanas llegan por
//! `SetWinEventHook` (fuera de proceso) al mismo hilo, así que no hay sondeo continuo.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod actualizar;
mod apps;
mod audio;
mod campo;
mod cascada;
mod claude;
mod dock;
mod escritorios;
mod gfx;
mod glasswin;
mod config;
mod control;
mod cuenta;
mod cuentas;
mod cursor;
mod medidor;
mod fondo;
mod icons;
mod idioma;
mod jumplist;
mod linea;
mod media;
mod menu;
mod panel;
mod preview;
mod sysinfo;
mod taskbar;
mod tecla_win;
mod tooltip;
mod tray;
mod usage;

use std::cell::RefCell;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use dock::Dock;

thread_local! {
    static DOCK: RefCell<Option<Dock>> = const { RefCell::new(None) };
    /// Ventanas del dock a las que ya se pidió WM_MOUSELEAVE (una por pantalla).
    static TRACKING: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    static APLAZADOS: RefCell<Vec<Aplazado>> = const { RefCell::new(Vec::new()) };
}

static mut WM_TASKBAR_CREATED: u32 = 0;
static mut KEEP_TASKBAR: bool = false;
/// Ventana del dock de la pantalla principal (las de las demás pantallas no cierran el programa).
static mut MAIN: isize = 0;

const CLASS: PCWSTR = w!("LiquidShellDock");
/// Docks de las demás pantallas: otra clase para que `FindWindowW(CLASS)` dé siempre la principal.
const CLASS_PANTALLA: PCWSTR = w!("LiquidShellDockPantalla");

/// Crea la ventana del dock de otra pantalla, ya colocada en ella (así nace con su escala).
pub fn ventana_pantalla(x: i32, y: i32) -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
            CLASS_PANTALLA,
            w!("liquid-shell"),
            WS_POPUP,
            x,
            y,
            100,
            60,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .ok()
    }
}
/// Abre la Configuración (lo manda `liquid-shell --ajustes` a la instancia abierta).
const WM_OPEN_SETTINGS: u32 = 0x8000 + 9;

// Eventos de WinEvent que nos interesan.
const EV_FOREGROUND: u32 = 0x0003;
const EV_CAPTURESTART: u32 = 0x0008;
const EV_MINIMIZESTART: u32 = 0x0016;
const EV_MINIMIZEEND: u32 = 0x0017;
const EV_CREATE: u32 = 0x8000;
const EV_DESTROY: u32 = 0x8001;
const EV_SHOW: u32 = 0x8002;
const EV_HIDE: u32 = 0x8003;
const EV_LOCATIONCHANGE: u32 = 0x800B;
const EV_NAMECHANGE: u32 = 0x800C;
const EV_CLOAKED: u32 = 0x8017;
const EV_UNCLOAKED: u32 = 0x8018;

/// Avisos que llegaron con el dock a medias de otra cosa (ver `aplazar`).
enum Aplazado {
    /// Se vuelve a enviar tal cual.
    Mensaje(isize, u32, usize, isize),
    /// Hay que repintar esa ventana.
    Pintar(isize),
}

/// Aviso de ventana (WinEvent) aplazado: wParam = evento, lParam = ventana.
const WM_EVENTO: u32 = 0x8000 + 13;

/// Algunas llamadas a Windows (COM, mensajes a otras apps) atienden avisos mientras esperan, y esos
/// avisos vuelven a entrar aquí con el dock ya en uso. Antes se perdían: iconos de apps ya cerradas,
/// clics sin efecto, un dock sin repintar. Ahora se guardan y se procesan al terminar.
fn aplazar(a: Aplazado) {
    APLAZADOS.with(|c| {
        let mut c = c.borrow_mut();
        // Un tope por si algo se atasca; repintar una ventana, con una vez basta.
        let repetido = matches!(a, Aplazado::Pintar(h) if c.iter().any(|x| matches!(x, Aplazado::Pintar(k) if *k == h)));
        if !repetido && c.len() < 512 {
            c.push(a);
        }
    });
}

/// ¿Está el dock en uso ahora mismo (un aviso dentro de otro)?
fn ocupado() -> bool {
    DOCK.with(|d| d.try_borrow_mut().is_err())
}

/// Con el dock libre otra vez, vuelve a la cola lo que se aplazó.
fn soltar_aplazados() {
    let lista = APLAZADOS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    for a in lista {
        unsafe {
            match a {
                Aplazado::Mensaje(h, m, wp, lp) => {
                    let _ = PostMessageW(Some(HWND(h as _)), m, WPARAM(wp), LPARAM(lp));
                }
                Aplazado::Pintar(h) => {
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(HWND(h as _)), None, false);
                }
            }
        }
    }
}

/// Mensajes que no se pueden perder si llegan con el dock en uso. Los temporizadores se repiten
/// solos y el movimiento del ratón llega otra vez.
fn no_perder(msg: u32) -> bool {
    matches!(
        msg,
        claude::WM_CLAUDE
            | media::WM_MEDIA
            | activity::WM_ACTIVITY
            | actualizar::WM_ACTUALIZACION
            | control::WM_CONTROL
            | tray::WM_TRAY
            | escritorios::WM_ESCRITORIOS
            | panel::WM_PANEL_MOUSE
            | panel::WM_PANEL_TECLA
            | dock::WM_INICIO
            | dock::WM_ISLAND
            | dock::WM_WIDGET
            | menu::WM_MENU_CMD
            | WM_EVENTO
            | WM_OPEN_SETTINGS
            | WM_HOTKEY
            | WM_DISPLAYCHANGE
            | WM_DPICHANGED
            | WM_SETTINGCHANGE
            | WM_LBUTTONUP
            | WM_MBUTTONUP
            | WM_RBUTTONUP
            | 0x02A3 // WM_MOUSELEAVE
    )
}

/// Algo común a todas las pantallas; al acabar, las demás se ponen al día.
fn with_dock<R>(f: impl FnOnce(&mut Dock) -> R) -> Option<R> {
    let r = DOCK.with(|d| {
        d.try_borrow_mut().ok().and_then(|mut d| {
            d.as_mut().map(|d| {
                let r = f(d);
                d.sincronizar();
                r
            })
        })
    });
    if r.is_some() {
        soltar_aplazados();
    }
    r
}

/// La ventana de un dock se esconde: Windows puede no avisar de que el ratón ha salido, así que se
/// olvida para volver a pedir el aviso cuando reaparezca.
pub fn olvidar_raton(hwnd: HWND) {
    TRACKING.with(|t| t.borrow_mut().retain(|h| *h != hwnd.0 as isize));
}

/// Algo de la pantalla dueña de `hwnd` (su dock o su isla).
fn with_dock_en<R>(hwnd: HWND, f: impl FnOnce(&mut Dock) -> R) -> Option<R> {
    with_dock(|d| d.usar_ventana(hwnd).then(|| f(d))).flatten()
}

fn hi(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xFFFF) as i16 as i32
}

fn lo(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as i16 as i32
}

unsafe extern "system" fn win_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != 0 || id_child != 0 || hwnd.is_invalid() {
        return;
    }
    evento(event, hwnd);
}

fn evento(event: u32, hwnd: HWND) {
    // Empieza un arrastre de archivos: mientras dure, se mira por dónde va (carpetas en cascada).
    if matches!(event, EV_CAPTURESTART | EV_SHOW) && cascada::es_arrastre(&apps::class_name(hwnd)) {
        if DOCK.with(|d| d.try_borrow().is_ok_and(|d| d.as_ref().is_some_and(|d| !d.en_juego()))) && cascada::empieza() {
            unsafe { SetTimer(Some(HWND(MAIN as _)), dock::TIMER_CASCADA, cascada::CADA, None) };
        }
        return;
    }
    if event == EV_CAPTURESTART {
        return;
    }
    if event == EV_MINIMIZEEND || event == EV_FOREGROUND {
        apps::seguir_restauracion();
    }
    if ocupado() {
        // Los cambios de posición se repiten solos (y hay una pasada de repaso); el resto, luego.
        if event != EV_LOCATIONCHANGE {
            aplazar(Aplazado::Mensaje(unsafe { MAIN }, WM_EVENTO, event as usize, hwnd.0 as isize));
        }
        return;
    }
    match event {
        EV_FOREGROUND | EV_MINIMIZESTART | EV_MINIMIZEEND => {
            with_dock(|d| {
                if event != EV_FOREGROUND {
                    d.window_changed(hwnd, true);
                }
                d.update_overlap_todas();
                if event == EV_FOREGROUND {
                    d.widgets_debajo();
                    d.widgets_al_dia(false);
                }
            });
        }
        EV_LOCATIONCHANGE => {
            with_dock(|d| {
                if hwnd == d.foreground {
                    // Ráfagas (juegos, arrastrar ventanas): se agrupan en una comprobación.
                    d.programar_overlap(50);
                }
            });
        }
        EV_SHOW if !unsafe { KEEP_TASKBAR } && taskbar::is_taskbar_class(&apps::class_name(hwnd)) => {
            taskbar::hide();
        }
        EV_NAMECHANGE => {
            with_dock(|d| d.titulo_cambiado(hwnd));
        }
        EV_CREATE | EV_SHOW | EV_UNCLOAKED => {
            with_dock(|d| d.window_changed(hwnd, true));
        }
        EV_DESTROY | EV_HIDE | EV_CLOAKED => {
            with_dock(|d| {
                d.window_changed(hwnd, event != EV_DESTROY);
                d.update_overlap_todas();
            });
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_TASKBAR_CREATED && msg != 0 {
            if !KEEP_TASKBAR {
                taskbar::hide();
            }
            return LRESULT(0);
        }
        let main = HWND(MAIN as _);
        if ocupado() {
            if msg == WM_PAINT {
                aplazar(Aplazado::Pintar(hwnd.0 as isize));
            } else if no_perder(msg) {
                // El lParam de WM_SETTINGCHANGE y WM_DPICHANGED apunta a datos que ya no valdrán.
                let lp = if matches!(msg, WM_SETTINGCHANGE | WM_DPICHANGED) { 0 } else { lp.0 };
                aplazar(Aplazado::Mensaje(hwnd.0 as isize, msg, wp.0, lp));
                return LRESULT(0);
            }
        }
        match msg {
            WM_EVENTO => {
                evento(wp.0 as u32, HWND(lp.0 as _));
                LRESULT(0)
            }
            WM_PAINT => {
                if with_dock_en(hwnd, |d| d.paint()).is_none() {
                    let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
                    windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
                    let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            // Datos comunes (llegan a la ventana principal): una vez para todas las pantallas.
            claude::WM_CLAUDE => {
                with_dock(|d| d.claude_updated_todas());
                LRESULT(0)
            }
            media::WM_MEDIA => {
                with_dock(|d| d.media_updated_todas());
                LRESULT(0)
            }
            activity::WM_ACTIVITY => {
                with_dock(|d| d.activity_changed_todas());
                LRESULT(0)
            }
            actualizar::WM_ACTUALIZACION => {
                with_dock(|d| {
                    d.usar_panel();
                    d.actualizacion()
                });
                LRESULT(0)
            }
            control::WM_CONTROL => {
                with_dock(|d| {
                    d.usar_panel();
                    d.control_updated()
                });
                LRESULT(0)
            }
            escritorios::WM_ESCRITORIOS => {
                with_dock(|d| d.escritorios_cambiaron());
                LRESULT(0)
            }
            tray::WM_TRAY => {
                with_dock(|d| {
                    d.usar_panel();
                    d.tray_updated()
                });
                LRESULT(0)
            }
            // El panel y el menú son uno solo: sus clics van a la pantalla donde se abrieron.
            panel::WM_PANEL_MOUSE => {
                with_dock(|d| {
                    d.usar_panel();
                    d.panel_mouse(wp.0 as u32, lo(lp), hi(lp))
                });
                LRESULT(0)
            }
            panel::WM_PANEL_TECLA => {
                with_dock(|d| {
                    d.usar_panel();
                    d.panel_tecla(lp.0 as u32, wp.0)
                });
                LRESULT(0)
            }
            dock::WM_INICIO => {
                with_dock(|d| {
                    d.usar_panel();
                    d.inicio_datos()
                });
                LRESULT(0)
            }
            dock::WM_WIDGET => {
                with_dock(|d| d.widget_aviso(wp.0, HWND(lp.0 as _)));
                LRESULT(0)
            }
            dock::WM_ISLAND => {
                if wp.0 == 0x031D {
                    // WM_CLIPBOARDUPDATE: lo escucha la isla principal y se reparte.
                    with_dock(|d| d.portapapeles_todas());
                } else {
                    with_dock_en(hwnd, |d| d.island_mouse(wp.0 as u32, lp));
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                with_dock_en(hwnd, |d| d.capture_lost());
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                TRACKING.with(|t| {
                    if !t.borrow().contains(&(hwnd.0 as isize)) {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        t.borrow_mut().push(hwnd.0 as isize);
                    }
                });
                with_dock_en(hwnd, |d| d.mouse_move(lo(lp), hi(lp), wp.0 & 0x0001 != 0));
                LRESULT(0)
            }
            0x02A3 /* WM_MOUSELEAVE */ => {
                TRACKING.with(|t| t.borrow_mut().retain(|h| *h != hwnd.0 as isize));
                with_dock_en(hwnd, |d| {
                    d.mouse_leave();
                    d.update_overlap();
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                with_dock_en(hwnd, |d| d.mouse_down(lo(lp)));
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                with_dock_en(hwnd, |d| d.mouse_up(lo(lp)));
                LRESULT(0)
            }
            WM_MBUTTONUP => {
                with_dock_en(hwnd, |d| d.mouse_medio(lo(lp)));
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                with_dock_en(hwnd, |d| d.rueda(((wp.0 >> 16) & 0xFFFF) as i16 as i32));
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                with_dock_en(hwnd, |d| d.context_menu(lo(lp)));
                LRESULT(0)
            }
            menu::WM_MENU_CMD => {
                let salir = with_dock(|d| {
                    d.usar_menu();
                    d.menu_command(wp.0)
                });
                if salir == Some(true) {
                    let _ = DestroyWindow(main);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                match wp.0 {
                    dock::TIMER_ANIM => {
                        with_dock_en(hwnd, |d| d.tick());
                    }
                    dock::TIMER_CURSOR => {
                        with_dock(|d| {
                            d.usar_panel();
                            d.inicio_parpadeo()
                        });
                    }
                    dock::TIMER_EDGE => {
                        with_dock(|d| d.vigilar_borde());
                    }
                    dock::TIMER_CASCADA => {
                        let sigue = cascada::vigilar(with_dock(|d| d.cascada_activa()).unwrap_or(false));
                        with_dock(|d| d.arrastre_encima(sigue));
                        if !sigue {
                            let _ = KillTimer(Some(hwnd), dock::TIMER_CASCADA);
                        }
                    }
                    dock::TIMER_OVERLAP => {
                        with_dock(|d| d.overlap_timer());
                    }
                    dock::TIMER_SYS => {
                        with_dock(|d| {
                            d.usar_panel();
                            d.sys_tick()
                        });
                    }
                    dock::TIMER_TIP => {
                        with_dock_en(hwnd, |d| d.show_tip());
                    }
                    dock::TIMER_ISLAND_ANIM => {
                        with_dock_en(hwnd, |d| d.island_anim());
                    }
                    dock::TIMER_ISLAND_HOVER => {
                        with_dock_en(hwnd, |d| d.island_hover_timer());
                    }
                    dock::TIMER_ISLAND_TICK => {
                        with_dock_en(hwnd, |d| d.island_tick());
                    }
                    dock::TIMER_ISLAND_ALERT => {
                        with_dock_en(hwnd, |d| d.island_alert_done());
                    }
                    // Temporizadores del panel: en la pantalla donde está abierto.
                    dock::TIMER_PANEL_ANIM => {
                        with_dock_en(hwnd, |d| d.panel_anim_tick());
                    }
                    dock::TIMER_METER => {
                        with_dock_en(hwnd, |d| d.meter_tick());
                    }
                    dock::TIMER_MEDIA => {
                        with_dock_en(hwnd, |d| d.media_tick());
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_HOTKEY => {
                with_dock(|d| d.atajo(wp.0 as i32));
                LRESULT(0)
            }
            WM_OPEN_SETTINGS => {
                with_dock(|d| {
                    d.usar(0);
                    d.open_settings(usize::MAX)
                });
                LRESULT(0)
            }
            // Pantallas conectadas o quitadas, cambio de escala o de ajustes de Windows.
            WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
                if msg != WM_DPICHANGED && hwnd != main {
                    return LRESULT(0); // llega a cada ventana; con la principal basta
                }
                if !KEEP_TASKBAR {
                    taskbar::hide();
                }
                with_dock(|d| {
                    // Windows manda WM_SETTINGCHANGE por casi todo (fondo, idioma, variables...):
                    // solo se recoloca si de verdad cambiaron las pantallas.
                    if msg != WM_SETTINGCHANGE || d.pantallas_cambiaron() {
                        d.rehacer_pantallas();
                        d.widgets_colocar();
                        d.widgets_mirar_fondo();
                    }
                    if msg == WM_SETTINGCHANGE && wp.0 == SPI_SETDESKWALLPAPER.0 as usize {
                        d.widgets_mirar_fondo();
                    }
                    d.apply_theme(); // por si el tema es "Automático" y Windows cambió de modo
                });
                LRESULT(0)
            }
            WM_ENDSESSION => {
                taskbar::restore();
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(main);
                LRESULT(0)
            }
            WM_DESTROY => {
                if hwnd == main {
                    taskbar::restore();
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Comparación de rutas sin distinguir mayúsculas (Windows).
trait PathEq {
    fn eq_ignore_ascii_case_path(&self, other: &std::path::Path) -> bool;
}
impl PathEq for std::path::Path {
    fn eq_ignore_ascii_case_path(&self, other: &std::path::Path) -> bool {
        self.to_string_lossy().eq_ignore_ascii_case(&other.to_string_lossy())
    }
}

fn main() -> windows::core::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // Abierto a mano (menú Inicio) sin permisos de administrador: si es la copia instalada y existe
    // su tarea de inicio, se le pasa el testigo para que arranque elevado y sin avisos de UAC.
    if !unsafe { windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() } && !args.iter().any(|a| a.starts_with("--")) {
        let installed = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default())
            .join(r"Programs\liquid-shell\liquid-shell.exe");
        let me = std::env::current_exe().ok();
        if me.as_deref().is_some_and(|m| m.eq_ignore_ascii_case_path(&installed)) {
            use std::os::windows::process::CommandExt;
            let ok = std::process::Command::new("schtasks")
                .args(["/run", "/tn", r"\liquid-shell\liquid-shell"])
                .creation_flags(0x0800_0000)
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                return Ok(());
            }
        }
    }
    // Carpetas en cascada: ayudante que abre el dock mientras se arrastra un archivo.
    if let Some(i) = args.iter().position(|a| a == "--cascada") {
        let n = |k: usize| args.get(i + k).and_then(|v| v.parse().ok()).unwrap_or(i32::MIN);
        return cascada::ayudante(windows::Win32::Foundation::POINT { x: n(1), y: n(2) });
    }
    // Diagnóstico: `liquid-shell --version-json <archivo>` guarda lo que responde GitHub y sale.
    if let Some(i) = args.iter().position(|a| a == "--version-json") {
        let n = actualizar::comprobar();
        let txt = format!("{:?}\nactual {}", n, env!("CARGO_PKG_VERSION"));
        if let Some(path) = args.get(i + 1) {
            let _ = std::fs::write(path, txt);
        }
        return Ok(());
    }
    // Diagnóstico del cursor invisible: `liquid-shell --cursor <archivo>` apunta un minuto qué hace
    // el puntero y quién tiene el foco, con liquid-shell abierto o cerrado.
    if let Some(i) = args.iter().position(|a| a == "--cursor") {
        if let Some(path) = args.get(i + 1) {
            cursor::diario(std::path::Path::new(path), std::time::Duration::from_secs(60));
        }
        return Ok(());
    }
    // Diagnóstico: `liquid-shell --uso-json <archivo>` guarda los datos de uso de Claude y sale.
    if let Some(i) = args.iter().position(|a| a == "--uso-json") {
        let v = usage::Collector::new().collect();
        if let Some(path) = args.get(i + 1) {
            let _ = std::fs::write(path, serde_json::to_string_pretty(&v).unwrap_or_default());
        }
        return Ok(());
    }
    unsafe {
        // Instancia única. `liquid-shell --quit` cierra la que esté abierta.
        let _mutex = CreateMutexW(None, true, w!("Local\\LiquidShell"))?;
        let already = GetLastError() == ERROR_ALREADY_EXISTS;
        let settings = args.iter().any(|a| a == "--ajustes");
        // `--asegurar` (tras una actualización): arrancar solo si no está ya en marcha.
        if already && args.iter().any(|a| a == "--asegurar") {
            return Ok(());
        }
        if args.iter().any(|a| a == "--quit") || already {
            if let Ok(h) = FindWindowW(CLASS, None) {
                let msg = if settings && already { WM_OPEN_SETTINGS } else { WM_CLOSE };
                let _ = PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        KEEP_TASKBAR = args.iter().any(|a| a == "--keep-taskbar");

        // Pase lo que pase, devolver la barra de Windows.
        std::panic::set_hook(Box::new(|info| {
            taskbar::restore();
            eprintln!("liquid-shell: {info}");
        }));

        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;

        let hinst = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        RegisterClassExW(&WNDCLASSEXW { lpszClassName: CLASS_PANTALLA, ..wc });
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("liquid-shell"),
            WS_POPUP,
            0,
            0,
            100,
            60,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;

        MAIN = hwnd.0 as isize;
        WM_TASKBAR_CREATED = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_TASKBAR_CREATED, MSGFLT_ALLOW, None);
        // Si liquid-shell corre como administrador, `--quit` (sin permisos) debe poder cerrarlo.
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_CLOSE, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_OPEN_SETTINGS, MSGFLT_ALLOW, None);

        let pid = GetCurrentProcessId();
        let shared: claude::Shared = Default::default();
        let media_shared: media::Shared = Default::default();
        let activity_shared: activity::Shared = Default::default();
        let dock = Dock::new(hwnd, pid, shared.clone(), media_shared.clone(), activity_shared.clone())?;
        claude::spawn(hwnd, shared);
        media::spawn(hwnd, media_shared);
        tray::init(hwnd);
        activity::spawn(hwnd, activity_shared);
        DOCK.with(|d| *d.borrow_mut() = Some(dock));
        // Versiones nuevas en GitHub (una consulta al minuto de arrancar y luego cada 6 h).
        if let Some(act) = with_dock(|d| d.act_shared.clone()) {
            actualizar::spawn(hwnd, act);
        }
        if let Some(e) = with_dock(|d| d.esc_shared.clone()) {
            escritorios::spawn(hwnd, e);
        }
        with_dock(|d| {
            d.layout();
            // Un dock y una isla más por cada pantalla (según Configuración › Pantallas).
            d.rehacer_pantallas();
            d.registrar_atajo();
            d.widgets_aplicar();
        });

        if !KEEP_TASKBAR {
            taskbar::hide();
        }
        if settings {
            let _ = PostMessageW(Some(hwnd), WM_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
        }

        let flags = 0; // WINEVENT_OUTOFCONTEXT
        let ranges = [
            (EV_FOREGROUND, EV_FOREGROUND),
            (EV_CAPTURESTART, EV_CAPTURESTART),
            (EV_MINIMIZESTART, EV_MINIMIZEEND),
            (EV_CREATE, EV_HIDE),
            (EV_LOCATIONCHANGE, EV_NAMECHANGE),
            (EV_CLOAKED, EV_UNCLOAKED),
        ];
        let _hooks: Vec<HWINEVENTHOOK> = ranges
            .iter()
            .map(|&(a, b)| SetWinEventHook(a, b, None, Some(win_event), 0, 0, flags))
            .collect();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        taskbar::restore();
        let _ = taskbar::is_hidden_by_us();
        // Salir sin esperar a que Windows libere en su orden los objetos de composición y Direct2D
        // del dock: al hacerlo durante el cierre del proceso fallaba (APPCRASH 0x87A en KERNELBASE)
        // y Windows lo apuntaba como cierre inesperado. La barra ya está devuelta y no queda nada
        // que guardar.
        let _ = windows::Win32::System::Threading::TerminateProcess(windows::Win32::System::Threading::GetCurrentProcess(), 0);
    }
    Ok(())
}
