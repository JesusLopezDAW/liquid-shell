//! Cristal con Windows.UI.Composition: desenfoque real de lo que hay detrás de la ventana
//! (`HostBackdropBrush`) recortado a una cápsula suavizada de cualquier radio, con el contenido
//! dibujado por Direct2D en una superficie de composición.
//!
//! El acrílico de `SetWindowCompositionAttribute` no respeta regiones redondeadas en Windows 11
//! y deja esquinas cuadradas; esto sí.

use windows::Foundation::Size;
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::System::DispatcherQueueController;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionColorBrush, CompositionDrawingSurface, CompositionGraphicsDevice, CompositionRoundedRectangleGeometry, Compositor,
    ContainerVisual, SpriteVisual,
};
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HMODULE, HWND, POINT, SIZE};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, IDXGIDevice, IDXGIDevice3};
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositionGraphicsDeviceInterop, ICompositorDesktopInterop, ICompositorInterop,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use std::cell::Cell;

thread_local! {
    /// Un dibujo falló porque la tarjeta gráfica se reinició (ver `Comp::recuperar`).
    static GPU_PERDIDA: Cell<bool> = const { Cell::new(false) };
}

/// Apunta el fallo si es de los que obligan a volver a crear el dispositivo gráfico.
fn anotar<T>(r: Result<T>) -> Result<T> {
    if let Err(e) = &r {
        if [D2DERR_RECREATE_TARGET, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DEVICE_HUNG].contains(&e.code()) {
            GPU_PERDIDA.set(true);
        }
    }
    r
}

/// Dispositivo Direct3D: la tarjeta gráfica o, si no se puede (máquinas virtuales, controlador a
/// medio instalar), el dibujo por software de Windows (WARP). Sin él el dock no arrancaría.
///
/// Sin hilos propios del controlador: los crea para repartir el trabajo de un juego, y aquí solo
/// ocuparían memoria.
fn crear_d3d() -> Result<ID3D11Device> {
    let mut fallo = None;
    for tipo in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut d3d: Option<ID3D11Device> = None;
        let r = unsafe {
            D3D11CreateDevice(None, tipo, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None)
        };
        match (r, d3d) {
            (Ok(()), Some(d)) => return Ok(d),
            (Err(e), _) => fallo = Some(e),
            _ => {}
        }
    }
    Err(fallo.unwrap_or_else(windows::core::Error::empty))
}

/// Recursos compartidos por todas las ventanas de cristal del hilo.
pub struct Comp {
    pub compositor: Compositor,
    pub factory: ID2D1Factory1,
    gdev: CompositionGraphicsDevice,
    d3d: ID3D11Device,
    d2d: ID2D1Device,
    _queue: DispatcherQueueController,
}

impl Comp {
    pub fn new() -> Result<Self> {
        unsafe {
            let opts = DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            };
            let queue = CreateDispatcherQueueController(opts)?;
            let compositor = Compositor::new()?;
            let d3d = crear_d3d()?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = factory.CreateDevice(&dxgi)?;
            let interop: ICompositorInterop = compositor.cast()?;
            let gdev = interop.CreateGraphicsDevice(&d2d_device)?;
            Ok(Self { compositor, factory, gdev, d3d, d2d: d2d_device, _queue: queue })
        }
    }

    /// La tarjeta gráfica se reinició (controlador nuevo, cuelgue, suspensión): lo dibujado se ha
    /// perdido y nada nuevo se pinta. La consulta es barata, vale para cada segundo.
    pub fn gpu_perdida(&self) -> bool {
        GPU_PERDIDA.get() || unsafe { self.d3d.GetDeviceRemovedReason() }.is_err()
    }

    /// El controlador gráfico y los montones de Windows guardan para reutilizar la memoria de lo
    /// último que se hizo: se les pide que la suelten. Solo al cerrar un panel.
    ///
    /// Sin `ID2D1Device::ClearResources`: con una AMD cada llamada dejaba unos 2 MB ocupados que no
    /// volvían nunca (medido el 22 de diciembre: 115 MB tras 30 paneles, y 66 sin ella).
    pub fn soltar_memoria(&self) {
        if let Ok(d) = self.d3d.cast::<IDXGIDevice3>() {
            unsafe { d.Trim() };
        }
        crate::sysinfo::soltar_montones();
    }

    /// Crea otro dispositivo gráfico y se lo da a la composición. Las ventanas y superficies siguen
    /// valiendo, pero vacías: hay que repintarlo todo y tirar los mapas de bits del anterior.
    pub fn recuperar(&mut self) -> Result<()> {
        unsafe {
            let d3d = crear_d3d()?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let d2d_device = self.factory.CreateDevice(&dxgi)?;
            self.gdev.cast::<ICompositionGraphicsDeviceInterop>()?.SetRenderingDevice(&d2d_device)?;
            self.d3d = d3d;
            self.d2d = d2d_device;
        }
        GPU_PERDIDA.set(false);
        Ok(())
    }
}

pub struct GlassWindow {
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    geo: CompositionRoundedRectangleGeometry,
    surface: CompositionDrawingSurface,
    surface_interop: ICompositionDrawingSurfaceInterop,
    size: (i32, i32),
    veil: CompositionColorBrush,
    desenfoque: SpriteVisual,
    /// Velo del modo oscuro; el del claro se deriva de él (misma opacidad, algo más densa).
    dark_tint: Color,
}

/// Velo del cristal claro equivalente a uno oscuro.
fn light_tint(dark: Color) -> Color {
    Color { A: dark.A.saturating_add(20), R: 246, G: 246, B: 249 }
}

impl GlassWindow {
    /// `hwnd` debe crearse con `WS_EX_NOREDIRECTIONBITMAP`.
    /// `tint`: velo de color sobre el desenfoque.
    pub fn new(comp: &Comp, hwnd: HWND, tint: Color) -> Result<Self> {
        unsafe {
            let on: i32 = 1;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
            let c = &comp.compositor;
            let desk: ICompositorDesktopInterop = c.cast()?;
            let target = desk.CreateDesktopWindowTarget(hwnd, false)?;
            let root = c.CreateContainerVisual()?;
            root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            target.SetRoot(&root)?;

            let full = Vector2 { X: 1.0, Y: 1.0 };
            let backdrop = c.CreateSpriteVisual()?;
            backdrop.SetRelativeSizeAdjustment(full)?;
            backdrop.SetBrush(&c.CreateHostBackdropBrush()?)?;
            let veil = c.CreateSpriteVisual()?;
            veil.SetRelativeSizeAdjustment(full)?;
            let veil_brush = c.CreateColorBrushWithColor(if crate::gfx::is_light() { light_tint(tint) } else { tint })?;
            veil.SetBrush(&veil_brush)?;

            let surface = comp.gdev.CreateDrawingSurface(
                Size { Width: 1.0, Height: 1.0 },
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                DirectXAlphaMode::Premultiplied,
            )?;
            let content = c.CreateSpriteVisual()?;
            content.SetRelativeSizeAdjustment(full)?;
            content.SetBrush(&c.CreateSurfaceBrushWithSurface(&surface)?)?;

            // Solo el cristal (desenfoque + velo) se recorta a la cápsula; el contenido puede
            // sobresalir, como los iconos ampliados del dock.
            let glass = c.CreateContainerVisual()?;
            glass.SetRelativeSizeAdjustment(full)?;
            let gc = glass.Children()?;
            gc.InsertAtTop(&backdrop)?;
            gc.InsertAtTop(&veil)?;
            let geo = c.CreateRoundedRectangleGeometry()?;
            glass.SetClip(&c.CreateGeometricClipWithGeometry(&geo)?)?;

            let children = root.Children()?;
            children.InsertAtTop(&glass)?;
            children.InsertAtTop(&content)?;

            let surface_interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
            Ok(Self { _target: target, root, geo, surface, surface_interop, size: (0, 0), veil: veil_brush, desenfoque: backdrop, dark_tint: tint })
        }
    }

    /// Cambia el velo al tema actual (claro u oscuro).
    pub fn apply_theme(&self) {
        let c = if crate::gfx::is_light() { light_tint(self.dark_tint) } else { self.dark_tint };
        let _ = self.veil.SetColor(c);
    }

    /// Velo a medida, con el desenfoque de detrás o sin él (`None`: el del tema, desenfocado).
    pub fn velo(&self, velo: Option<(Color, bool)>) {
        let _ = self.desenfoque.SetIsVisible(velo.is_none_or(|v| v.1));
        match velo {
            Some((c, _)) => {
                let _ = self.veil.SetColor(c);
            }
            None => self.apply_theme(),
        }
    }

    /// Ajusta superficie y recorte al tamaño de la ventana.
    pub fn resize(&mut self, w: i32, h: i32, radius: f32) -> Result<()> {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) != self.size {
            self.size = (w, h);
            unsafe { self.surface_interop.Resize(SIZE { cx: w, cy: h })? };
        }
        self.set_capsule(0.0, 0.0, w as f32, h as f32, radius)?;
        let _ = &self.root;
        let _ = &self.surface;
        Ok(())
    }

    /// Suelta la superficie (con la ventana escondida). `resize` la recupera, pero vacía: hay que
    /// volver a dibujar. Devuelve si había algo que soltar.
    pub fn soltar(&mut self) -> bool {
        if self.size.0 <= 1 && self.size.1 <= 1 {
            return false;
        }
        self.size = (1, 1);
        unsafe { self.surface_interop.Resize(SIZE { cx: 1, cy: 1 }) }.is_ok()
    }

    /// Coloca la cápsula de cristal dentro de la ventana (píxeles).
    pub fn set_capsule(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) -> Result<()> {
        self.geo.SetOffset(Vector2 { X: x, Y: y })?;
        self.geo.SetSize(Vector2 { X: w, Y: h })?;
        self.geo.SetCornerRadius(Vector2 { X: radius, Y: radius })
    }

    /// La ventana entra fundiéndose y subiendo un poco. Lo anima Windows (composición): aquí no
    /// hay temporizadores ni se redibuja nada.
    pub fn aparecer(&self) {
        if !ANIMAR.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let entrada = || -> Result<()> {
            let c = self.root.Compositor()?;
            let curva = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.2, Y: 0.8 }, Vector2 { X: 0.2, Y: 1.0 })?;
            for (propiedad, desde, hasta) in [("Opacity", 0.0, 1.0), ("Offset.Y", 10.0, 0.0)] {
                let a = c.CreateScalarKeyFrameAnimation()?;
                a.InsertKeyFrame(0.0, desde)?;
                a.InsertKeyFrameWithEasingFunction(1.0, hasta, &curva)?;
                a.SetDuration(windows::Foundation::TimeSpan { Duration: 1_600_000 })?; // 160 ms
                self.root.StartAnimation(&windows::core::HSTRING::from(propiedad), &a)?;
            }
            Ok(())
        };
        if entrada().is_err() {
            let _ = self.root.SetOpacity(1.0);
        }
    }

    pub fn size(&self) -> (i32, i32) {
        self.size
    }

    /// Empieza a dibujar: devuelve el contexto Direct2D ya desplazado al origen de la superficie.
    /// El dibujo se cierra solo al soltar el `Lienzo`, también si se sale a medias por un error
    /// (una superficie que se queda abierta no se puede volver a pintar nunca).
    pub fn begin(&self) -> Result<Lienzo> {
        unsafe {
            let mut off = POINT::default();
            let dc: ID2D1DeviceContext = anotar(self.surface_interop.BeginDraw(None, &mut off))?;
            dc.SetDpi(96.0, 96.0);
            dc.SetTransform(&Matrix3x2::translation(off.x as f32, off.y as f32));
            Ok(Lienzo { dc, superficie: self.surface_interop.clone() })
        }
    }
}

static ANIMAR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Configuración › Animaciones: si está apagado, `aparecer` no hace nada.
pub fn animar(on: bool) {
    ANIMAR.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Dibujo en curso sobre una ventana de cristal.
pub struct Lienzo {
    dc: ID2D1DeviceContext,
    superficie: ICompositionDrawingSurfaceInterop,
}

impl std::ops::Deref for Lienzo {
    type Target = ID2D1DeviceContext;
    fn deref(&self) -> &ID2D1DeviceContext {
        &self.dc
    }
}

impl Drop for Lienzo {
    fn drop(&mut self) {
        let _ = anotar(unsafe { self.superficie.EndDraw() });
    }
}
