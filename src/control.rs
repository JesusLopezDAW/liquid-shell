//! Datos y acciones del centro de control: Wi-Fi, Bluetooth, red, modo oscuro y brillo.
//!
//! Todo lo lento (radios, DDC/CI del monitor) va en hilos aparte; al terminar se avisa al dock
//! con `WM_CONTROL` para que redibuje el panel.

use std::sync::{Arc, Mutex};

use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, PHYSICAL_MONITOR, SetMonitorBrightness,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, PostMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
};
use windows::core::{HSTRING, w};

pub const WM_CONTROL: u32 = 0x8000 + 8;

#[derive(Clone, Debug, Default)]
pub struct State {
    /// `None` = no hay ese adaptador.
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    /// Nombre de la red (o "Ethernet") y si es inalámbrica.
    pub network: Option<String>,
    pub network_wifi: bool,
    pub dark: bool,
    /// Brillo del monitor principal en %, si admite DDC/CI.
    pub brightness: Option<u32>,
    pub loaded: bool,
}

pub type Shared = Arc<Mutex<State>>;

fn notify(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as _)), WM_CONTROL, WPARAM(0), LPARAM(0));
    }
}

fn radios() -> Vec<Radio> {
    Radio::GetRadiosAsync()
        .and_then(|op| op.join())
        .map(|v| v.into_iter().collect())
        .unwrap_or_default()
}

fn radio_state(list: &[Radio], kind: RadioKind) -> Option<bool> {
    let r = list.iter().find(|r| r.Kind().ok() == Some(kind))?;
    Some(r.State().ok()? == RadioState::On)
}

const PERSONALIZE: windows::core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

fn dark_mode() -> bool {
    let mut v = 1u32;
    let mut size = 4u32;
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, PERSONALIZE, w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut size));
    }
    v == 0
}

/// Ejecuta `f` con el monitor físico principal (DDC/CI).
fn with_monitor<R>(f: impl FnOnce(windows::Win32::Foundation::HANDLE) -> Option<R>) -> Option<R> {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut n = 0u32;
        GetNumberOfPhysicalMonitorsFromHMONITOR(mon, &mut n).ok()?;
        if n == 0 {
            return None;
        }
        let mut list = vec![PHYSICAL_MONITOR::default(); n as usize];
        GetPhysicalMonitorsFromHMONITOR(mon, &mut list).ok()?;
        let r = f(list[0].hPhysicalMonitor);
        let _ = DestroyPhysicalMonitors(&list);
        r
    }
}

fn brightness() -> Option<u32> {
    with_monitor(|h| unsafe {
        let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
        if GetMonitorBrightness(h, &mut min, &mut cur, &mut max) == 0 || max <= min {
            return None;
        }
        Some(((cur - min) * 100) / (max - min))
    })
}

/// Lee todo en un hilo y avisa al dock.
pub fn refresh(hwnd: HWND, shared: Shared) {
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let list = radios();
        let profile = NetworkInformation::GetInternetConnectionProfile().ok();
        let network = profile.as_ref().and_then(|p| p.ProfileName().ok()).map(|h| h.to_string());
        let network_wifi = profile.as_ref().and_then(|p| p.IsWlanConnectionProfile().ok()).unwrap_or(false);
        let st = State {
            wifi: radio_state(&list, RadioKind::WiFi),
            bluetooth: radio_state(&list, RadioKind::Bluetooth),
            network,
            network_wifi,
            dark: dark_mode(),
            brightness: brightness(),
            loaded: true,
        };
        if let Ok(mut g) = shared.lock() {
            *g = st;
        }
        notify(raw);
    });
}

/// Enciende o apaga el Wi-Fi o el Bluetooth.
pub fn set_radio(wifi: bool, on: bool, hwnd: HWND, shared: Shared) {
    let raw = hwnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let kind = if wifi { RadioKind::WiFi } else { RadioKind::Bluetooth };
        if let Some(r) = radios().into_iter().find(|r| r.Kind().ok() == Some(kind)) {
            let target = if on { RadioState::On } else { RadioState::Off };
            if let Ok(op) = r.SetStateAsync(target) {
                let _ = op.join();
            }
        }
        // La red tarda un poco en conectarse tras encender el Wi-Fi.
        std::thread::sleep(std::time::Duration::from_millis(if on { 1500 } else { 300 }));
        refresh(HWND(raw as _), shared);
    });
}

/// Cambia entre modo claro y oscuro (apps y sistema).
pub fn toggle_dark(shared: &Shared) {
    let dark = !dark_mode();
    let v: u32 = if dark { 0 } else { 1 };
    unsafe {
        for name in [w!("AppsUseLightTheme"), w!("SystemUsesLightTheme")] {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PERSONALIZE, name, REG_DWORD.0, Some(&v as *const u32 as _), 4);
        }
        let param = HSTRING::from("ImmersiveColorSet");
        let mut res = 0usize;
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(param.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, Some(&mut res));
    }
    if let Ok(mut g) = shared.lock() {
        g.dark = dark;
    }
}

/// Fija el brillo (0-100). Las llamadas DDC/CI son lentas: van en un hilo.
pub fn set_brightness(pct: u32) {
    std::thread::spawn(move || {
        with_monitor(|h| unsafe {
            let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
            if GetMonitorBrightness(h, &mut min, &mut cur, &mut max) == 0 {
                return None;
            }
            let v = min + (max - min) * pct.min(100) / 100;
            (SetMonitorBrightness(h, v) != 0).then_some(())
        });
    });
}
