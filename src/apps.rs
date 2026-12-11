//! Apps del dock: elementos fijados, ventanas abiertas, agrupación por app, abrir y enfocar.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, MAX_PATH};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_CONTROL, VK_MENU,
};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::UI::Shell::PropertiesSystem::{GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    IShellItem2, IShellLinkW, SHCreateItemFromParsingName, ShellExecuteW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GWL_EXSTYLE, GWL_STYLE,
    GW_OWNER, GetClassNameW, GetForegroundWindow, GetPropW, GetWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow, ShowWindowAsync,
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
            AppKey::Exe(e) => self.target_exe.as_deref().is_some_and(|x| x == e),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppWindow {
    pub hwnd: HWND,
    pub key: AppKey,
    pub exe: Option<String>,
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
        if GetWindowTextLengthW(hwnd) == 0 && class != "ApplicationFrameWindow" {
            return false;
        }
        true
    }
}

pub fn describe_window(hwnd: HWND) -> Option<AppWindow> {
    let exe = window_exe(hwnd);
    let key = match window_aumid(hwnd) {
        Some(a) => AppKey::Aumid(a),
        None => AppKey::Exe(exe.clone()?.to_lowercase()),
    };
    // Las apps de la Store se dibujan dentro de ApplicationFrameHost: sin AUMID no sirven.
    if let (AppKey::Exe(e), true) = (&key, true) {
        if e.ends_with("\\applicationframehost.exe") {
            return None;
        }
    }
    Some(AppWindow { hwnd, key, exe })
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

struct LnkInfo {
    target: Option<String>,
    aumid: Option<String>,
}

fn resolve_lnk(path: &Path) -> Option<LnkInfo> {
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
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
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

pub fn launch(target: &str) {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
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

fn wait_foreground(hwnd: HWND) -> bool {
    for _ in 0..10 {
        if unsafe { GetForegroundWindow() } == hwnd {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}

fn tap_keys(keys: &[VIRTUAL_KEY]) {
    let mut inputs = Vec::new();
    for &vk in keys {
        for up in [false, true] {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                        ..Default::default()
                    },
                },
            });
        }
    }
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

/// Lleva una ventana al frente de forma fiable (Windows limita `SetForegroundWindow`).
pub fn focus(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
        if wait_foreground(hwnd) {
            return;
        }
        let fg = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(fg, None);
        let me = GetCurrentThreadId();
        if fg_thread != 0 && fg_thread != me {
            let _ = AttachThreadInput(me, fg_thread, true);
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = AttachThreadInput(me, fg_thread, false);
        }
        if wait_foreground(hwnd) {
            return;
        }
        // Pulsar Alt y luego Ctrl desbloquea SetForegroundWindow sin dejar la otra app en modo menú.
        tap_keys(&[VK_MENU, VK_CONTROL]);
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn minimize(hwnd: HWND) {
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
    }
}

pub fn close(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
            Some(hwnd),
            windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
            Default::default(),
            Default::default(),
        );
    }
}
