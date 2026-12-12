//! liquid-shell: dock nativo de cristal para Windows 11.
//!
//! Un solo hilo de interfaz con bucle de mensajes. Los cambios de ventanas llegan por
//! `SetWinEventHook` (fuera de proceso) al mismo hilo, así que no hay sondeo continuo.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod apps;
mod audio;
mod claude;
mod dock;
mod gfx;
mod glasswin;
mod config;
mod control;
mod cuenta;
mod cuentas;
mod medidor;
mod icons;
mod jumplist;
mod media;
mod menu;
mod panel;
mod preview;
mod sysinfo;
mod taskbar;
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
    static TRACKING: RefCell<bool> = const { RefCell::new(false) };
}

static mut WM_TASKBAR_CREATED: u32 = 0;
static mut KEEP_TASKBAR: bool = false;

const CLASS: PCWSTR = w!("LiquidShellDock");
/// Abre la Configuración (lo manda `liquid-shell --ajustes` a la instancia abierta).
const WM_OPEN_SETTINGS: u32 = 0x8000 + 9;

// Eventos de WinEvent que nos interesan.
const EV_FOREGROUND: u32 = 0x0003;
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

fn with_dock<R>(f: impl FnOnce(&mut Dock) -> R) -> Option<R> {
    DOCK.with(|d| d.try_borrow_mut().ok().and_then(|mut d| d.as_mut().map(f)))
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
    match event {
        EV_FOREGROUND | EV_MINIMIZESTART | EV_MINIMIZEEND => {
            with_dock(|d| {
                if event != EV_FOREGROUND {
                    d.window_changed(hwnd, true);
                }
                d.update_overlap();
            });
        }
        EV_LOCATIONCHANGE => {
            with_dock(|d| {
                if hwnd == d.foreground {
                    d.update_overlap();
                }
            });
        }
        EV_SHOW if !unsafe { KEEP_TASKBAR } && taskbar::is_taskbar_class(&apps::class_name(hwnd)) => {
            taskbar::hide();
        }
        EV_CREATE | EV_SHOW | EV_UNCLOAKED | EV_NAMECHANGE => {
            with_dock(|d| d.window_changed(hwnd, true));
        }
        EV_DESTROY | EV_HIDE | EV_CLOAKED => {
            with_dock(|d| {
                d.window_changed(hwnd, event != EV_DESTROY);
                d.update_overlap();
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
        match msg {
            WM_PAINT => {
                if with_dock(|d| d.paint()).is_none() {
                    let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
                    windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
                    let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            claude::WM_CLAUDE => {
                with_dock(|d| d.claude_updated());
                LRESULT(0)
            }
            media::WM_MEDIA => {
                with_dock(|d| d.media_updated());
                LRESULT(0)
            }
            activity::WM_ACTIVITY => {
                with_dock(|d| d.activity_changed());
                LRESULT(0)
            }
            control::WM_CONTROL => {
                with_dock(|d| d.control_updated());
                LRESULT(0)
            }
            tray::WM_TRAY => {
                with_dock(|d| d.tray_updated());
                LRESULT(0)
            }
            panel::WM_PANEL_MOUSE => {
                with_dock(|d| d.panel_mouse(wp.0 as u32, lo(lp), hi(lp)));
                LRESULT(0)
            }
            dock::WM_ISLAND => {
                with_dock(|d| d.island_mouse(wp.0 as u32, lp));
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                with_dock(|d| d.capture_lost());
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                TRACKING.with(|t| {
                    if !*t.borrow() {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                        *t.borrow_mut() = true;
                    }
                });
                with_dock(|d| d.mouse_move(lo(lp), hi(lp), wp.0 & 0x0001 != 0));
                LRESULT(0)
            }
            0x02A3 /* WM_MOUSELEAVE */ => {
                TRACKING.with(|t| *t.borrow_mut() = false);
                with_dock(|d| {
                    d.mouse_leave();
                    d.update_overlap();
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                with_dock(|d| d.mouse_down(lo(lp)));
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                with_dock(|d| d.mouse_up(lo(lp)));
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                with_dock(|d| d.context_menu(lo(lp)));
                LRESULT(0)
            }
            menu::WM_MENU_CMD => {
                if with_dock(|d| d.menu_command(wp.0)) == Some(true) {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_TIMER => {
                match wp.0 {
                    dock::TIMER_ANIM => {
                        with_dock(|d| d.tick());
                    }
                    dock::TIMER_EDGE => {
                        with_dock(|d| d.update_overlap());
                    }
                    dock::TIMER_SYS => {
                        with_dock(|d| d.sys_tick());
                    }
                    dock::TIMER_TIP => {
                        with_dock(|d| d.show_tip());
                    }
                    dock::TIMER_ISLAND_ANIM => {
                        with_dock(|d| d.island_anim());
                    }
                    dock::TIMER_ISLAND_HOVER => {
                        with_dock(|d| d.island_hover_timer());
                    }
                    dock::TIMER_ISLAND_TICK => {
                        with_dock(|d| d.island_tick());
                    }
                    dock::TIMER_ISLAND_ALERT => {
                        with_dock(|d| d.island_alert_done());
                    }
                    dock::TIMER_PANEL_ANIM => {
                        with_dock(|d| d.panel_anim_tick());
                    }
                    dock::TIMER_METER => {
                        with_dock(|d| d.meter_tick());
                    }
                    dock::TIMER_MEDIA => {
                        with_dock(|d| d.media_tick());
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_OPEN_SETTINGS => {
                with_dock(|d| d.open_settings(usize::MAX));
                LRESULT(0)
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
                if !KEEP_TASKBAR {
                    taskbar::hide();
                }
                with_dock(|d| {
                    d.layout();
                    d.apply_theme(); // por si el tema es "Automático" y Windows cambió de modo
                });
                LRESULT(0)
            }
            WM_ENDSESSION => {
                taskbar::restore();
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                taskbar::restore();
                PostQuitMessage(0);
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

        WM_TASKBAR_CREATED = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_TASKBAR_CREATED, MSGFLT_ALLOW, None);
        // Si liquid-shell corre como administrador, idrio --quit (sin permisos) debe poder cerrarlo.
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
        with_dock(|d| {
            d.layout();
            d.update_overlap();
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
    }
    Ok(())
}
