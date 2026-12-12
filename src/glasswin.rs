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
    ContainerVisual,
};
use windows::Win32::Foundation::{HMODULE, HWND, POINT, SIZE};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Composition::{
    ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

/// Recursos compartidos por todas las ventanas de cristal del hilo.
pub struct Comp {
    pub compositor: Compositor,
    pub factory: ID2D1Factory1,
    gdev: CompositionGraphicsDevice,
    _d2d_device: ID2D1Device,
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
            let mut d3d: Option<ID3D11Device> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )?;
            let dxgi: IDXGIDevice = d3d.unwrap().cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = factory.CreateDevice(&dxgi)?;
            let interop: ICompositorInterop = compositor.cast()?;
            let gdev = interop.CreateGraphicsDevice(&d2d_device)?;
            Ok(Self { compositor, factory, gdev, _d2d_device: d2d_device, _queue: queue })
        }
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
            Ok(Self { _target: target, root, geo, surface, surface_interop, size: (0, 0), veil: veil_brush, dark_tint: tint })
        }
    }

    /// Cambia el velo al tema actual (claro u oscuro).
    pub fn apply_theme(&self) {
        let c = if crate::gfx::is_light() { light_tint(self.dark_tint) } else { self.dark_tint };
        let _ = self.veil.SetColor(c);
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

    /// Coloca la cápsula de cristal dentro de la ventana (píxeles).
    pub fn set_capsule(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) -> Result<()> {
        self.geo.SetOffset(Vector2 { X: x, Y: y })?;
        self.geo.SetSize(Vector2 { X: w, Y: h })?;
        self.geo.SetCornerRadius(Vector2 { X: radius, Y: radius })
    }

    pub fn size(&self) -> (i32, i32) {
        self.size
    }

    /// Empieza a dibujar: devuelve el contexto Direct2D ya desplazado al origen de la superficie.
    pub fn begin(&self) -> Result<ID2D1DeviceContext> {
        unsafe {
            let mut off = POINT::default();
            let dc: ID2D1DeviceContext = self.surface_interop.BeginDraw(None, &mut off)?;
            dc.SetDpi(96.0, 96.0);
            dc.SetTransform(&Matrix3x2::translation(off.x as f32, off.y as f32));
            Ok(dc)
        }
    }

    pub fn end(&self) -> Result<()> {
        unsafe { self.surface_interop.EndDraw() }
    }
}
