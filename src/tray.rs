//! Bandeja del sistema (iconos de notificación de las apps).
//!
//! Las apps registran sus iconos con `Shell_NotifyIcon`, que busca la ventana `Shell_TrayWnd`
//! y le manda un `WM_COPYDATA`. liquid-shell crea su propia `Shell_TrayWnd` por encima de la de
//! explorer, así la encuentran primero: guarda una copia de cada icono y reenvía el mensaje
//! intacto a explorer, que sigue funcionando igual (mismo método que RetroBar o Seelen).
//! Los mensajes de barras de apps (`SHAppBarMessage`) también llegan aquí y solo se reenvían.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, w};

pub const WM_TRAY: u32 = 0x8000 + 4; // WM_APP + 4: avisa al dock de que la bandeja cambió

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;
const NIF_STATE: u32 = 0x08;
const NIF_GUID: u32 = 0x20;
const NIS_HIDDEN: u32 = 0x01;
const NIN_SELECT: u32 = 0x400;

/// `NOTIFYICONDATAW` tal como viaja dentro del `WM_COPYDATA` (manijas de 32 bits).
#[repr(C)]
#[derive(Clone, Copy)]
struct Nid32 {
    cb_size: u32,
    hwnd: u32,
    uid: u32,
    flags: u32,
    callback: u32,
    hicon: u32,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: GUID,
    balloon_icon: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TrayData {
    signature: u32,
    message: u32,
    nid: Nid32,
}

#[derive(Clone)]
pub struct TrayIcon {
    pub owner: HWND,
    pub uid: u32,
    pub guid: Option<GUID>,
    pub callback: u32,
    pub icon: HICON,
    /// Cambia cada vez que cambia el icono (para no reutilizar el mapa de bits viejo).
    pub icon_gen: u64,
    pub tip: String,
    pub hidden: bool,
    pub version: u32,
}

struct State {
    hwnd: HWND,
    dock: HWND,
    icons: Vec<TrayIcon>,
    seq: u64,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn wide(s: &[u16]) -> String {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}

/// La `Shell_TrayWnd` de explorer (no la nuestra).
pub fn explorer_tray() -> Option<HWND> {
    let me = unsafe { GetCurrentProcessId() };
    let mut after: Option<HWND> = None;
    unsafe {
        while let Ok(h) = FindWindowExW(None, after, w!("Shell_TrayWnd"), None) {
            if h.is_invalid() {
                break;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != me {
                return Some(h);
            }
            after = Some(h);
        }
    }
    None
}

/// Diagnóstico: si existe `%APPDATA%\\liquid-shell\\tray-debug`, se anota cada mensaje de la bandeja.
fn debug_log(data: &TrayData) {
    let dir = std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("liquid-shell");
    if !dir.join("tray-debug").exists() {
        return;
    }
    let n = &data.nid;
    let owner = HWND(n.hwnd as usize as _);
    let exe = crate::apps::window_exe(owner).unwrap_or_default();
    let line = format!(
        "msg={} exe={} uid={} flags={:#x} cb={:#x} icon={:#x} state={:#x}/{:#x} ver={} tip={}\n",
        data.message, exe, n.uid, n.flags, n.callback, n.hicon, n.state, n.state_mask, n.version, wide(&n.tip)
    );
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("tray-debug.log")) {
        let _ = f.write_all(line.as_bytes());
    }
}

fn handle_notify(data: &TrayData) -> bool {
    debug_log(data);
    let n = &data.nid;
    let owner = HWND(n.hwnd as usize as _);
    let guid = (n.flags & NIF_GUID != 0).then_some(n.guid);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(st) = s.as_mut() else { return false };
        let pos = st.icons.iter().position(|i| match (guid, i.guid) {
            (Some(g), Some(h)) => g == h,
            _ => i.owner == owner && i.uid == n.uid,
        });
        match data.message {
            NIM_ADD | NIM_MODIFY => {
                if data.message == NIM_ADD && pos.is_some() && guid.is_none() {
                    // Ya estaba (p. ej. tras TaskbarCreated): se trata como modificación.
                }
                let idx = match pos {
                    Some(i) => i,
                    None => {
                        // Un MODIFY de un icono que no conocemos: la app lo registró antes de
                        // que liquid-shell arrancara y no respondió a TaskbarCreated. Si trae icono y
                        // mensaje de respuesta, se adopta.
                        if data.message == NIM_MODIFY && (n.flags & NIF_ICON == 0 || n.flags & NIF_MESSAGE == 0) {
                            return false;
                        }
                        st.icons.push(TrayIcon {
                            owner,
                            uid: n.uid,
                            guid,
                            callback: 0,
                            icon: HICON::default(),
                            icon_gen: 0,
                            tip: String::new(),
                            hidden: false,
                            version: 0,
                        });
                        st.icons.len() - 1
                    }
                };
                st.seq += 1;
                let seq = st.seq;
                let it = &mut st.icons[idx];
                it.owner = owner;
                if n.flags & NIF_MESSAGE != 0 {
                    it.callback = n.callback;
                }
                if n.flags & NIF_ICON != 0 {
                    // La app puede destruir su icono justo después: nos quedamos una copia.
                    let copy = unsafe { CopyIcon(HICON(n.hicon as usize as _)).unwrap_or_default() };
                    if !it.icon.is_invalid() {
                        unsafe {
                            let _ = DestroyIcon(it.icon);
                        }
                    }
                    it.icon = copy;
                    it.icon_gen = seq;
                }
                if n.flags & NIF_TIP != 0 {
                    it.tip = wide(&n.tip);
                }
                if n.flags & NIF_STATE != 0 && n.state_mask & NIS_HIDDEN != 0 {
                    it.hidden = n.state & NIS_HIDDEN != 0;
                }
                true
            }
            NIM_DELETE => {
                if let Some(i) = pos {
                    let it = st.icons.remove(i);
                    if !it.icon.is_invalid() {
                        unsafe {
                            let _ = DestroyIcon(it.icon);
                        }
                    }
                    true
                } else {
                    false
                }
            }
            NIM_SETVERSION => {
                if let Some(i) = pos {
                    st.icons[i].version = n.version;
                }
                false
            }
            _ => false,
        }
    })
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_COPYDATA {
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            // Primero a explorer, para que todo siga funcionando como siempre.
            let mut result = 0usize;
            if let Some(real) = explorer_tray() {
                let _ = SendMessageTimeoutW(real, WM_COPYDATA, wp, lp, SMTO_ABORTIFHUNG, 2000, Some(&mut result));
            }
            if cds.dwData == 1 && cds.cbData as usize >= size_of::<TrayData>() - size_of::<u32>() && !cds.lpData.is_null() {
                let mut data: TrayData = std::mem::zeroed();
                let n = (cds.cbData as usize).min(size_of::<TrayData>());
                std::ptr::copy_nonoverlapping(cds.lpData as *const u8, &mut data as *mut _ as *mut u8, n);
                if handle_notify(&data) {
                    let dock = STATE.with(|s| s.borrow().as_ref().map(|s| s.dock));
                    if let Some(d) = dock {
                        let _ = PostMessageW(Some(d), WM_TRAY, WPARAM(0), LPARAM(0));
                    }
                }
                return LRESULT(1);
            }
            return LRESULT(result as isize);
        }
        // Cualquier otra cosa dirigida a la barra, a la de explorer.
        if (WM_USER..0x8000).contains(&msg) {
            if let Some(real) = explorer_tray() {
                let mut result = 0usize;
                let _ = SendMessageTimeoutW(real, msg, wp, lp, SMTO_ABORTIFHUNG, 1000, Some(&mut result));
                return LRESULT(result as isize);
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

/// Crea la ventana de la bandeja y pide a las apps que vuelvan a registrar sus iconos.
pub fn init(dock: HWND) {
    unsafe {
        let Ok(hinst) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc_),
            hInstance: hinst.into(),
            lpszClassName: w!("Shell_TrayWnd"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("Shell_TrayWnd"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            return;
        };
        // liquid-shell corre como administrador: dejar que las apps normales nos manden sus iconos.
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
        STATE.with(|s| *s.borrow_mut() = Some(State { hwnd, dock, icons: Vec::new(), seq: 0 }));
        keep_on_top();
        ask_icons();
    }
}

/// Pide a todas las apps que vuelvan a registrar sus iconos (`TaskbarCreated`).
/// El aviso general de Windows no llega a las ventanas "solo mensajes" (`HWND_MESSAGE`), que es
/// donde muchas apps (Vanguard, Spotify...) reciben los avisos de su icono: se manda una a una.
fn ask_icons() {
    unsafe {
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        let me = GetCurrentProcessId();
        let explorer = explorer_tray().map(|h| {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            pid
        });
        let send = |h: HWND| {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != 0 && pid != me && Some(pid) != explorer {
                let _ = PostMessageW(Some(h), created, WPARAM(0), LPARAM(0));
            }
        };
        // Ventanas normales
        let mut tops: Vec<HWND> = Vec::new();
        unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> windows::core::BOOL {
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
            windows::core::BOOL(1)
        }
        let _ = EnumWindows(Some(cb), LPARAM(&mut tops as *mut _ as isize));
        tops.into_iter().for_each(send);
        // Ventanas "solo mensajes"
        let mut after: Option<HWND> = None;
        while let Ok(h) = FindWindowExW(Some(HWND_MESSAGE), after, None, None) {
            if h.is_invalid() {
                break;
            }
            send(h);
            after = Some(h);
        }
    }
}

/// Mantiene nuestra ventana por delante de la de explorer en el orden de búsqueda.
pub fn keep_on_top() {
    STATE.with(|s| {
        if let Some(st) = s.borrow().as_ref() {
            unsafe {
                let first = FindWindowW(w!("Shell_TrayWnd"), None).ok();
                if first != Some(st.hwnd) {
                    let _ = SetWindowPos(st.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    });
}

/// Quita los iconos de apps que se cerraron sin avisar. Devuelve `true` si cambió algo.
pub fn prune() -> bool {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(st) = s.as_mut() else { return false };
        let before = st.icons.len();
        st.icons.retain(|i| {
            let alive = unsafe { IsWindow(Some(i.owner)).as_bool() };
            if !alive && !i.icon.is_invalid() {
                unsafe {
                    let _ = DestroyIcon(i.icon);
                }
            }
            alive
        });
        before != st.icons.len()
    })
}

/// Iconos visibles, en orden de llegada.
pub fn icons() -> Vec<TrayIcon> {
    STATE.with(|s| {
        s.borrow()
            .as_ref()
            .map(|st| st.icons.iter().filter(|i| !i.hidden && !i.icon.is_invalid()).cloned().collect())
            .unwrap_or_default()
    })
}

fn make_lparam(lo: u32, hi: u32) -> LPARAM {
    LPARAM(((hi & 0xFFFF) << 16 | (lo & 0xFFFF)) as isize)
}

/// Reenvía un clic al programa dueño del icono. `x`, `y`: punto de pantalla del icono.
pub fn click(icon: &TrayIcon, right: bool, double: bool, x: i32, y: i32) {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(icon.owner, Some(&mut pid));
        if pid != 0 {
            let _ = AllowSetForegroundWindow(pid);
        }
        let send = |ev: u32| {
            let (wp, lp) = if icon.version >= 4 {
                (WPARAM(((y as u32 & 0xFFFF) << 16 | (x as u32 & 0xFFFF)) as usize), make_lparam(ev, icon.uid))
            } else {
                (WPARAM(icon.uid as usize), LPARAM(ev as isize))
            };
            let _ = SendNotifyMessageW(icon.owner, icon.callback, wp, lp);
        };
        if right {
            send(WM_RBUTTONDOWN);
            send(WM_RBUTTONUP);
            if icon.version >= 3 {
                send(WM_CONTEXTMENU);
            }
        } else if double {
            send(WM_LBUTTONDBLCLK);
            send(WM_LBUTTONUP);
        } else {
            send(WM_LBUTTONDOWN);
            send(WM_LBUTTONUP);
            if icon.version >= 3 {
                send(NIN_SELECT);
            }
        }
    }
}
