//! Volumen del altavoz predeterminado (Core Audio).

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

/// (volumen 0..1, silenciado)
pub fn get() -> Option<(f32, bool)> {
    let ep = endpoint()?;
    unsafe { Some((ep.GetMasterVolumeLevelScalar().ok()?, ep.GetMute().ok()?.as_bool())) }
}

pub fn set(level: f32) {
    if let Some(ep) = endpoint() {
        unsafe {
            let _ = ep.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
            if level > 0.0 {
                let _ = ep.SetMute(false, std::ptr::null());
            }
        }
    }
}

pub fn toggle_mute() {
    if let Some(ep) = endpoint() {
        unsafe {
            if let Ok(m) = ep.GetMute() {
                let _ = ep.SetMute(!m.as_bool(), std::ptr::null());
            }
        }
    }
}

/// Salida de sonido: (id, nombre, es la predeterminada).
pub struct Device {
    pub id: String,
    pub name: String,
    pub default: bool,
}

pub fn outputs() -> Vec<Device> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE;
    use windows::Win32::System::Com::STGM_READ;
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    let mut out = Vec::new();
    unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return out };
        let def = en
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|d| d.GetId().ok())
            .map(|p| {
                let s = p.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
                s
            })
            .unwrap_or_default();
        let Ok(col) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return out };
        for i in 0..col.GetCount().unwrap_or(0) {
            let Ok(dev) = col.Item(i) else { continue };
            let Ok(pid) = dev.GetId() else { continue };
            let id = pid.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(pid.0 as _));
            let name = dev
                .OpenPropertyStore(STGM_READ)
                .ok()
                .and_then(|st| st.GetValue(&PKEY_Device_FriendlyName).ok())
                .and_then(|v| PropVariantToStringAlloc(&v).ok())
                .map(|p| {
                    let s = p.to_string().unwrap_or_default();
                    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
                    s
                })
                .unwrap_or_else(|| "Dispositivo".into());
            out.push(Device { default: id == def, id, name });
        }
    }
    out
}

/// Cambia la salida predeterminada (interfaz `IPolicyConfig` de Windows, la misma que usa el
/// panel de sonido; no está documentada, así que se llama por su tabla de funciones).
pub fn set_output(id: &str) {
    use windows::core::{GUID, HRESULT, IUnknown, Interface, PCWSTR};
    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    unsafe {
        let Ok(unk) = CoCreateInstance::<_, IUnknown>(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) else { return };
        let mut pc: *mut core::ffi::c_void = std::ptr::null_mut();
        if unk.query(&IID_POLICY_CONFIG, &mut pc).is_err() || pc.is_null() {
            return;
        }
        let vtbl = *(pc as *const *const usize);
        // IUnknown (3) + 10 métodos antes de SetDefaultEndpoint.
        let set: extern "system" fn(*mut core::ffi::c_void, PCWSTR, i32) -> HRESULT = std::mem::transmute(*vtbl.add(13));
        let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        for role in 0..3 {
            let _ = set(pc, PCWSTR(wide.as_ptr()), role);
        }
        let release: extern "system" fn(*mut core::ffi::c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
        release(pc);
    }
}
