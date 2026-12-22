//! Ventana emergente de cristal para paneles (uso de Claude, etc.).
//! Se cierra sola al perder el foco o con Esc. El contenido lo dibuja el dock.

use windows::UI::Color;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};

use crate::glasswin::{Comp, GlassWindow};

const CLASS: PCWSTR = w!("LiquidShellPanel");

/// Ratón dentro del panel, reenviado al dock: wParam = mensaje original, lParam = coordenadas.
pub const WM_PANEL_MOUSE: u32 = 0x8000 + 5;

/// Teclado y rueda dentro del panel: wParam = carácter, tecla o giro de la rueda; lParam = mensaje.
/// Con las teclas van `MAYUS` y `CTRL` si estaban pulsadas.
pub const WM_PANEL_TECLA: u32 = 0x8000 + 14;
pub const MAYUS: usize = 1 << 40;
pub const CTRL: usize = 1 << 41;

/// Escape lo atiende el dock (borra lo escrito) en vez de cerrar el panel.
static ESCAPE_PROPIO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// El ratón está sobre texto que se puede seleccionar.
static SOBRE_TEXTO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn escape_propio(si: bool) {
    ESCAPE_PROPIO.store(si, Ordering::Relaxed);
}

fn poner_cursor() {
    unsafe {
        let cual = if SOBRE_TEXTO.load(Ordering::Relaxed) { IDC_IBEAM } else { IDC_ARROW };
        SetCursor(LoadCursorW(None, cual).ok());
    }
}

/// Cursor de texto o flecha.
pub fn sobre_texto(si: bool) {
    if SOBRE_TEXTO.swap(si, Ordering::Relaxed) != si {
        poner_cursor();
    }
}

/// El menú del clic derecho abierto desde el propio panel no debe cerrarlo.
static MENU_DEL_PANEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn mantener_con_menu() {
    MENU_DEL_PANEL.store(true, Ordering::Relaxed);
}

static OWNER: AtomicIsize = AtomicIsize::new(0);
/// Momento (GetTickCount) en que el panel se cerró por perder el foco.
static HIDDEN_AT: AtomicU32 = AtomicU32::new(0);

/// Proceso cuyo menú puede abrirse encima del panel (icono de la bandeja pulsado): mientras
/// su menú esté delante, el panel no se cierra.
static KEEP_PID: AtomicU32 = AtomicU32::new(0);

pub fn keep_for_pid(pid: u32) {
    KEEP_PID.store(pid, Ordering::Relaxed);
}

/// ¿La ventana `h` justifica dejar el panel abierto? (captura, menú emergente o la app del icono)
fn keeps_open(h: HWND) -> bool {
    if h.is_invalid() {
        return false;
    }
    if crate::apps::is_capture_tool(h) || crate::apps::class_name(h) == "#32768" {
        return true;
    }
    if MENU_DEL_PANEL.load(Ordering::Relaxed) && crate::apps::class_name(h) == "LiquidShellMenu" {
        return true;
    }
    let keep = KEEP_PID.load(Ordering::Relaxed);
    if keep == 0 {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid == keep
}

/// ¿Se acaba de cerrar el panel (por el mismo clic que lo volvería a abrir)?
pub fn just_hidden() -> bool {
    let t = HIDDEN_AT.load(Ordering::Relaxed);
    t != 0 && unsafe { GetTickCount() }.wrapping_sub(t) < 300
}

fn forward(msg: u32, lp: LPARAM) {
    let owner = OWNER.load(Ordering::Relaxed);
    if owner != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(owner as _)), WM_PANEL_MOUSE, WPARAM(msg as usize), lp);
        }
    }
}

pub struct Panel {
    pub hwnd: HWND,
    pub glass: GlassWindow,
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // Con clic derecho en un icono de la bandeja, Windows a veces no dice qué ventana se
            // activa (otro proceso, `lp` vacío) aunque sea el menú de esa app: se decide un momento
            // después mirando la ventana de delante, para que el panel no se cierre bajo el menú.
            WM_ACTIVATE if (wp.0 & 0xFFFF) == 0 && (keeps_open(HWND(lp.0 as _)) || KEEP_PID.load(Ordering::Relaxed) != 0) => {
                // Impr Pant / Recortes o el menú de un icono de la bandeja: el panel sigue a la
                // vista y se cierra cuando eso termine y el foco vaya a otra parte.
                SetTimer(Some(hwnd), 1, 300, None);
                LRESULT(0)
            }
            WM_TIMER if wp.0 == 1 => {
                if !keeps_open(GetForegroundWindow()) {
                    let _ = KillTimer(Some(hwnd), 1);
                    KEEP_PID.store(0, Ordering::Relaxed);
                    MENU_DEL_PANEL.store(false, Ordering::Relaxed);
                    if GetForegroundWindow() != hwnd {
                        HIDDEN_AT.store(GetTickCount(), Ordering::Relaxed);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        forward(0x02A3, LPARAM(0));
                    }
                }
                LRESULT(0)
            }
            WM_ACTIVATE if (wp.0 & 0xFFFF) == 0 => {
                if IsWindowVisible(hwnd).as_bool() {
                    HIDDEN_AT.store(GetTickCount(), Ordering::Relaxed);
                }
                let _ = ShowWindow(hwnd, SW_HIDE);
                forward(0x02A3, LPARAM(0));
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut tme);
                forward(msg, lp);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                SetCapture(hwnd);
                forward(msg, lp);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                forward(msg, lp);
                LRESULT(0)
            }
            WM_RBUTTONUP | WM_LBUTTONDBLCLK | 0x02A3 => {
                forward(msg, lp);
                LRESULT(0)
            }
            // Impr Pant con una ventana de liquid-shell delante: como liquid-shell es administrador, el atajo de
            // Windows no la ve; se abre la captura desde aquí.
            WM_KEYUP | WM_SYSKEYUP if wp.0 == 0x2C => {
                crate::apps::launch("ms-screenclip:");
                LRESULT(0)
            }
            // Alt+F4 cierra el panel; sin esto Windows destruía la ventana y no volvía a abrirse ninguno.
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                forward(0x02A3, LPARAM(0));
                LRESULT(0)
            }
            WM_SETCURSOR if (lp.0 & 0xFFFF) == 1 => {
                poner_cursor();
                LRESULT(1)
            }
            // Alt con una letra: que no pite.
            WM_SYSCHAR => LRESULT(0),
            WM_KEYDOWN if wp.0 == 0x1B && !ESCAPE_PROPIO.load(Ordering::Relaxed) => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_CHAR | WM_KEYDOWN | WM_MOUSEWHEEL => {
                let v = if msg == WM_MOUSEWHEEL { ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as isize as usize } else { (wp.0 & 0xFFFF_FFFF) | modificadores() };
                let owner = OWNER.load(Ordering::Relaxed);
                let _ = PostMessageW(Some(HWND(owner as _)), WM_PANEL_TECLA, WPARAM(v), LPARAM(msg as isize));
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn modificadores() -> usize {
    let baja = |vk: i32| unsafe { GetKeyState(vk) } < 0;
    (if baja(0x10) { MAYUS } else { 0 }) | (if baja(0x11) { CTRL } else { 0 })
}

impl Panel {
    pub fn new(comp: &Comp, owner: HWND) -> windows::core::Result<Self> {
        OWNER.store(owner.0 as isize, Ordering::Relaxed);
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(proc_),
                hInstance: hinst.into(),
                lpszClassName: CLASS,
                style: CS_DBLCLKS,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
                CLASS,
                w!("liquid-shell"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(hinst.into()),
                None,
            )?;
            let glass = GlassWindow::new(comp, hwnd, Color { A: 190, R: 20, G: 20, B: 24 })?;
            Ok(Self { hwnd, glass })
        }
    }

    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// Coloca el panel (píxeles de pantalla) y le da el foco para que se cierre al hacer clic fuera.
    pub fn show(&mut self, x: i32, y: i32, w: i32, h: i32, radius: f32) {
        let _ = self.glass.resize(w, h, radius);
        if !self.visible() {
            self.glass.aparecer();
        }
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }
}
