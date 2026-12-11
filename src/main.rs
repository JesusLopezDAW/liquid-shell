//! Vidrio: dock nativo de cristal para Windows 11.
//!
//! Un solo hilo de interfaz con bucle de mensajes. Los cambios de ventanas llegan por
//! `SetWinEventHook` (fuera de proceso) al mismo hilo, así que no hay sondeo continuo.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod apps;
mod claude;
mod dock;
mod gfx;
mod glass;
mod icons;
mod sysinfo;
mod taskbar;
mod tooltip;

use std::cell::RefCell;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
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

const CLASS: PCWSTR = w!("VidrioDock");
const MENU_CLOSE: usize = 100;
const MENU_LAUNCH: usize = 101;
const MENU_QUIT: usize = 199;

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

fn show_menu(hwnd: HWND, x: i32) {
    let info = with_dock(|d| d.item_at(x).map(|i| (i.windows.clone(), i.name.clone(), i.pinned.is_some())));
    let Some(info) = info else { return };
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        if let Some((wins, name, _)) = &info {
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &windows::core::HSTRING::from(name.as_str()));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, MENU_LAUNCH, w!("Abrir otra ventana"));
            if !wins.is_empty() {
                let label = if wins.len() > 1 { w!("Cerrar todas las ventanas") } else { w!("Cerrar ventana") };
                let _ = AppendMenuW(menu, MF_STRING, MENU_CLOSE, label);
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        }
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Salir de Vidrio"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN, pt.x, pt.y, Some(0), hwnd, None);
        let _ = DestroyMenu(menu);
        match cmd.0 as usize {
            MENU_QUIT => {
                let _ = DestroyWindow(hwnd);
            }
            MENU_CLOSE => {
                if let Some((wins, _, _)) = info {
                    wins.into_iter().for_each(apps::close);
                }
            }
            MENU_LAUNCH => {
                with_dock(|d| {
                    if let Some(it) = d.item_at(x) {
                        let target = it.pinned.as_ref().map(|p| p.launch.clone()).unwrap_or(it.icon_source.clone());
                        apps::launch(&target);
                    }
                });
            }
            _ => {}
        }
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
                with_dock(|d| d.mouse_move(lo(lp)));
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
                show_menu(hwnd, lo(lp));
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
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
                if !KEEP_TASKBAR {
                    taskbar::hide();
                }
                with_dock(|d| d.layout());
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

fn main() -> windows::core::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    unsafe {
        // Instancia única. `vidrio --quit` cierra la que esté abierta.
        let _mutex = CreateMutexW(None, true, w!("Local\\VidrioShell"))?;
        let already = GetLastError() == ERROR_ALREADY_EXISTS;
        if args.iter().any(|a| a == "--quit") || already {
            if let Ok(h) = FindWindowW(CLASS, None) {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        KEEP_TASKBAR = args.iter().any(|a| a == "--keep-taskbar");

        // Pase lo que pase, devolver la barra de Windows.
        std::panic::set_hook(Box::new(|info| {
            taskbar::restore();
            eprintln!("vidrio: {info}");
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
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            CLASS,
            w!("Vidrio"),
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

        // Tinte del cristal: negro azulado con ~29 % de opacidad (AABBGGRR).
        glass::apply(hwnd, 0x4A20_1C18);

        let pid = GetCurrentProcessId();
        let shared: claude::Shared = Default::default();
        let dock = Dock::new(hwnd, pid, shared.clone())?;
        claude::spawn(hwnd, shared);
        DOCK.with(|d| *d.borrow_mut() = Some(dock));
        with_dock(|d| {
            d.layout();
            d.update_overlap();
        });

        if !KEEP_TASKBAR {
            taskbar::hide();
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
