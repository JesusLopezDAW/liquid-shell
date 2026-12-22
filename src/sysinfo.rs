//! CPU, RAM y hora con llamadas directas a Windows (sin crates ni contadores PDH).

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

#[derive(Default)]
pub struct Cpu {
    last: Option<(u64, u64)>, // (ocioso, total)
}

impl Cpu {
    /// Uso de CPU en % desde la llamada anterior.
    pub fn sample(&mut self) -> f32 {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
            return 0.0;
        }
        // El tiempo de kernel ya incluye el ocioso.
        let now = (ft(idle), ft(kernel) + ft(user));
        let pct = match self.last {
            Some((i0, t0)) if now.1 > t0 => {
                let di = (now.0 - i0) as f64;
                let dt = (now.1 - t0) as f64;
                ((1.0 - di / dt) * 100.0).clamp(0.0, 100.0) as f32
            }
            _ => 0.0,
        };
        self.last = Some(now);
        pct
    }
}

pub struct Ram {
    pub pct: f32,
    pub used_gb: f32,
    pub total_gb: f32,
}

pub fn ram() -> Ram {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { GlobalMemoryStatusEx(&mut m) };
    let gb = 1024.0 * 1024.0 * 1024.0;
    let total = m.ullTotalPhys as f32 / gb;
    let used = (m.ullTotalPhys - m.ullAvailPhys) as f32 / gb;
    Ram { pct: if total > 0.0 { used / total * 100.0 } else { 0.0 }, used_gb: used, total_gb: total }
}

pub const DIAS: [&str; 7] = ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"];
pub const MESES: [&str; 12] = [
    "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre",
    "noviembre", "diciembre",
];

pub struct Clock {
    pub hm: String,
    pub short_date: String,
    pub long_date: String,
    pub minute_key: u32,
    pub dow: u16,
}

pub fn clock() -> Clock {
    let t = unsafe { GetLocalTime() };
    let mes = MESES[(t.wMonth.clamp(1, 12) - 1) as usize];
    Clock {
        hm: format!("{:02}:{:02}", t.wHour, t.wMinute),
        short_date: format!("{} {}", t.wDay, &mes[..3]),
        long_date: format!("{}, {} de {} de {}", DIAS[(t.wDayOfWeek % 7) as usize], t.wDay, mes, t.wYear),
        minute_key: t.wDay as u32 * 1440 + t.wHour as u32 * 60 + t.wMinute as u32,
        dow: t.wDayOfWeek % 7,
    }
}

/// Pide a Windows que devuelva la memoria libre que guardan los montones del programa (la de lo ya
/// borrado). Para después de un trabajo grande: el resto del tiempo esa reserva ahorra tiempo.
pub fn soltar_montones() {
    use windows::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
    // HEAP_OPTIMIZE_RESOURCES_INFORMATION: versión 1, sin opciones.
    let todos = [1u32, 0];
    let _ = unsafe { HeapSetInformation(None, HeapOptimizeResources, Some(&todos as *const _ as _), size_of_val(&todos)) };
}
