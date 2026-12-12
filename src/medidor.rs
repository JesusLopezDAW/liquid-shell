//! Medidor de lo que gasta el propio liquid-shell: memoria privada, CPU y GPU.
//!
//! Solo trabaja con el panel de Configuración abierto. La GPU se lee con los contadores de
//! rendimiento de Windows (PDH) en un hilo aparte que termina al cerrar el panel; memoria y
//! CPU son dos llamadas baratas que hace el hilo de la interfaz una vez por segundo.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::SystemInformation::{GetSystemInfo, GetSystemTimeAsFileTime, SYSTEM_INFO};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetProcessTimes};

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

fn cpus() -> f64 {
    let mut si = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut si) };
    si.dwNumberOfProcessors.max(1) as f64
}

/// (tiempo de CPU usado, momento de creación), en unidades de 100 ns.
fn times() -> (u64, u64) {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
    }
    (ft(k) + ft(u), ft(c))
}

fn now_ft() -> u64 {
    ft(unsafe { GetSystemTimeAsFileTime() })
}

#[derive(Clone, Copy, Default)]
pub struct Lectura {
    /// Memoria privada en MB.
    pub mem_mb: f32,
    /// CPU del último segundo, en % del total del equipo.
    pub cpu: f32,
    /// CPU media desde que arrancó.
    pub cpu_media: f32,
    /// GPU (suma de los motores que usa liquid-shell), si Windows la da.
    pub gpu: Option<f32>,
    /// Segundos desde que arrancó.
    pub uptime: u64,
}

pub struct Medidor {
    last: Option<(u64, Instant)>,
    ncpu: f64,
}

static GPU_ON: AtomicBool = AtomicBool::new(false);
/// Último valor de GPU (bits de un f32); `u32::MAX` = sin dato.
static GPU: AtomicU32 = AtomicU32::new(u32::MAX);

impl Medidor {
    pub fn new() -> Self {
        Self { last: None, ncpu: cpus() }
    }

    pub fn leer(&mut self) -> Lectura {
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        unsafe {
            let _ = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc as *mut _ as *mut PROCESS_MEMORY_COUNTERS, pmc.cb);
        }
        let (cpu_t, created) = times();
        let now = Instant::now();
        let cpu = match self.last {
            Some((t0, i0)) if now > i0 => {
                let wall = (now - i0).as_secs_f64() * 1e7;
                ((cpu_t.saturating_sub(t0)) as f64 / wall / self.ncpu * 100.0) as f32
            }
            _ => 0.0,
        };
        self.last = Some((cpu_t, now));
        let alive = now_ft().saturating_sub(created).max(1);
        let g = GPU.load(Ordering::Relaxed);
        Lectura {
            mem_mb: pmc.PrivateUsage as f32 / (1024.0 * 1024.0),
            cpu,
            cpu_media: (cpu_t as f64 / alive as f64 / self.ncpu * 100.0) as f32,
            gpu: (g != u32::MAX).then(|| f32::from_bits(g)),
            uptime: alive / 10_000_000,
        }
    }

    /// Reinicia la medida de CPU (al abrir el panel).
    pub fn reset(&mut self) {
        self.last = None;
    }
}

/// Empieza a leer la GPU (hilo propio, una lectura por segundo).
pub fn gpu_start() {
    if GPU_ON.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        use windows::Win32::System::Performance::{
            PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
            PdhGetFormattedCounterArrayW, PdhOpenQueryW,
        };
        use windows::core::HSTRING;
        unsafe {
            let mut q = PDH_HQUERY::default();
            if PdhOpenQueryW(None, 0, &mut q) != 0 {
                GPU_ON.store(false, Ordering::Relaxed);
                return;
            }
            let path = HSTRING::from(format!(r"\GPU Engine(pid_{}_*)\Utilization Percentage", GetCurrentProcessId()));
            let mut c = PDH_HCOUNTER::default();
            let ok = PdhAddEnglishCounterW(q, &path, 0, &mut c) == 0;
            let _ = PdhCollectQueryData(q);
            while ok && GPU_ON.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if PdhCollectQueryData(q) != 0 {
                    continue;
                }
                let (mut size, mut count) = (0u32, 0u32);
                let _ = PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, None);
                if size == 0 {
                    GPU.store(0f32.to_bits(), Ordering::Relaxed);
                    continue;
                }
                let mut buf = vec![0u8; size as usize];
                let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
                if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) == 0 {
                    let list = std::slice::from_raw_parts(items, count as usize);
                    let sum: f64 = list.iter().map(|i| i.FmtValue.Anonymous.doubleValue).filter(|v| v.is_finite()).sum();
                    GPU.store((sum.clamp(0.0, 100.0) as f32).to_bits(), Ordering::Relaxed);
                }
            }
            let _ = PdhCloseQuery(q);
            GPU.store(u32::MAX, Ordering::Relaxed);
        }
    });
}

pub fn gpu_stop() {
    GPU_ON.store(false, Ordering::Relaxed);
}
