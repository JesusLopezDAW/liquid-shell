//! La tecla Windows, pulsada sola, abre nuestro menú de inicio en vez del de Windows, y con un
//! número del 1 al 9 va a esa app de nuestro dock (Windows iría a la de su barra, que está escondida).
//!
//! Windows no deja pedir esa tecla como atajo: hay que verla pasar (`WH_KEYBOARD_LL`). Del resto del
//! teclado solo se mira si se ha pulsado algo entre medias, para que Win + E, Win + D y las demás
//! sigan igual: no se guarda ni se apunta ninguna tecla.
//!
//! - Va en un hilo propio que no hace nada más: si tardara en contestar, se atascaría todo el teclado.
//! - Al soltarla sola, se cambia ese «soltar» por Win + una tecla que no existe + soltar. Así Windows
//!   ve una combinación y no abre su menú, y esa combinación es el atajo que tenemos pedido
//!   (`RegisterHotKey`): avisa al dock y le deja ponerse delante para escribir en el buscador.
//! - Win + número se cambia igual, por Win + otra tecla que no existe.
//! - Con un juego delante se quita del todo: algunos antitrampas no quieren a nadie en el teclado.

use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
    VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN,
};

/// Tecla sin asignar en ningún teclado: con Win, es el atajo que recibe el dock.
pub const TECLA: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
/// Las nueve que hacen de Win + 1 a Win + 9, también sin asignar.
pub const NUMEROS: std::ops::RangeInclusive<u16> = 0x97..=0x9F;
/// ¿Se han podido pedir esos nueve atajos? Si no, los números siguen siendo de Windows.
static CON_NUMEROS: AtomicBool = AtomicBool::new(false);
/// Marca de las teclas que pulsa liquid-shell: esas pasan sin mirarlas.
pub const NUESTRA: usize = 0x4C53_4857;

/// Qué se sabe de la tecla Windows entre que baja y sube.
#[derive(Clone, Copy, Default)]
struct Pulsacion {
    /// Bajó sin nada más pulsado y desde entonces no se ha tocado otra tecla.
    sola: bool,
    /// Última vez que llegó su «bajar» (mantenida, se repite).
    ultima: Option<Instant>,
    /// Número que se ha quedado para nosotros y sigue pulsado: mantenido, se repite.
    numero: Option<u16>,
}

impl Pulsacion {
    /// `pulsada`: Windows ya la tenía por pulsada (es una repetición). `otras`: Ctrl, Alt o Mayús.
    fn baja(&mut self, pulsada: bool, otras: bool, ahora: Instant) {
        // Tras Win + L el «soltar» se lo queda la pantalla de bloqueo: pasado un rato, es otra pulsación.
        let repetida = pulsada && self.ultima.is_some_and(|t| ahora.duration_since(t) < Duration::from_secs(2));
        if !repetida {
            self.sola = !otras;
        }
        self.ultima = Some(ahora);
    }

    fn otra(&mut self) {
        self.sola = false;
    }

    /// Al soltarla: ¿se pulsó sola?
    fn sube(&mut self) -> bool {
        let sola = self.sola;
        *self = Self { numero: self.numero, ..Self::default() };
        sola
    }

    /// Pasa la tecla de un número. `win`: con la tecla Windows y nada más. Devuelve si es para
    /// nosotros y si hay que avisar al dock (solo la primera vez, no mientras se repite).
    fn numero(&mut self, vk: u16, baja: bool, win: bool) -> (bool, bool) {
        let seguia = self.numero == Some(vk);
        if !baja {
            if seguia {
                self.numero = None;
            }
            return (seguia, false);
        }
        if seguia || !win {
            return (seguia, false);
        }
        self.numero = Some(vk);
        (true, true)
    }
}

thread_local! {
    static PULSACION: Cell<Pulsacion> = const { Cell::new(Pulsacion { sola: false, ultima: None, numero: None }) };
}

fn pulsada(k: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(k.0 as i32) < 0 }
}

fn tecla(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, dwExtraInfo: NUESTRA, ..Default::default() } } }
}

unsafe extern "system" fn gancho(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if n >= 0 {
            let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
            if k.dwExtraInfo != NUESTRA && ver(VIRTUAL_KEY(k.vkCode as u16), matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN)) {
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, n, w, l)
    }
}

/// Pasa una tecla. Devuelve `true` si Windows no debe verla (ya se le ha dado lo que toca).
fn ver(vk: VIRTUAL_KEY, baja: bool) -> bool {
    let mut p = PULSACION.get();
    let mut quitar = false;
    if vk != VK_LWIN && vk != VK_RWIN {
        if baja {
            p.otra();
        }
        if (0x31..=0x39).contains(&vk.0) {
            let win = baja
                && CON_NUMEROS.load(Ordering::Relaxed)
                && (pulsada(VK_LWIN) || pulsada(VK_RWIN))
                && ![VK_CONTROL, VK_MENU, VK_SHIFT].into_iter().any(pulsada);
            let (nuestro, avisar) = p.numero(vk.0, baja, win);
            quitar = nuestro;
            if avisar {
                let falsa = VIRTUAL_KEY(NUMEROS.start() + vk.0 - 0x31);
                let teclas = [tecla(falsa, KEYBD_EVENT_FLAGS(0)), tecla(falsa, KEYEVENTF_KEYUP)];
                unsafe { SendInput(&teclas, size_of::<INPUT>() as i32) };
            }
        }
    } else if baja {
        p.baja(pulsada(vk), [VK_CONTROL, VK_MENU, VK_SHIFT].into_iter().any(pulsada), Instant::now());
    } else if p.sube() {
        let teclas = [tecla(TECLA, KEYBD_EVENT_FLAGS(0)), tecla(TECLA, KEYEVENTF_KEYUP), tecla(vk, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP)];
        // Si Windows no las admite, que siga la de verdad: nunca puede quedarse Win pulsada.
        quitar = unsafe { SendInput(&teclas, size_of::<INPUT>() as i32) } == teclas.len() as u32;
    }
    PULSACION.set(p);
    quitar
}

/// Hilo que mira el teclado, si está en marcha.
static HILO: Mutex<Option<u32>> = Mutex::new(None);

/// Empieza o deja de mirar la tecla Windows, y con `numeros` también Win + 1 a 9.
pub fn poner(on: bool, numeros: bool) {
    CON_NUMEROS.store(numeros, Ordering::Relaxed);
    let Ok(mut hilo) = HILO.lock() else { return };
    if on == hilo.is_some() {
        return;
    }
    if let Some(id) = hilo.take() {
        let _ = unsafe { PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let mut msg = MSG::default();
        // Crea la cola de mensajes antes de dar el identificador: sin ella se perdería el aviso de parar.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let puesto = GetModuleHandleW(None).and_then(|h| SetWindowsHookExW(WH_KEYBOARD_LL, Some(gancho), Some(h.into()), 0));
        let _ = tx.send(puesto.is_ok().then(|| GetCurrentThreadId()));
        let Ok(g) = puesto else { return };
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        let _ = UnhookWindowsHookEx(g);
    });
    *hilo = rx.recv().ok().flatten();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_cuenta_la_tecla_windows_sola() {
        let t = Instant::now();
        let mut p = Pulsacion::default();
        p.baja(false, false, t);
        assert!(p.sube());
        // Win + E, también si se repite Win después.
        p.baja(false, false, t);
        p.otra();
        p.baja(true, false, t + Duration::from_millis(30));
        assert!(!p.sube());
        // Con Ctrl, Alt o Mayús ya pulsadas no es para nosotros.
        p.baja(false, true, t);
        assert!(!p.sube());
        // Soltarla sin haberla visto bajar, tampoco.
        assert!(!p.sube());
        // Tras Win + L no se vio soltarla: la siguiente vez vuelve a contar.
        p.baja(false, false, t);
        p.otra();
        p.baja(true, false, t + Duration::from_secs(5));
        assert!(p.sube());
    }

    #[test]
    fn win_y_un_numero_avisa_una_vez() {
        let mut p = Pulsacion::default();
        assert_eq!(p.numero(0x31, true, true), (true, true));
        // Mantenida se repite, y se suelta Windows antes que el número.
        assert_eq!(p.numero(0x31, true, true), (true, false));
        p.sube();
        assert_eq!(p.numero(0x31, false, false), (true, false));
        // Escribir un número sin la tecla Windows.
        assert_eq!(p.numero(0x32, true, false), (false, false));
        assert_eq!(p.numero(0x32, false, false), (false, false));
    }
}
