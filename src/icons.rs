//! Iconos de apps: shell → HBITMAP → WIC (BGRA premultiplicado), listo para Direct2D.

use std::collections::HashMap;

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeMedianCut, WICBitmapUseAlpha,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::core::HSTRING;

pub struct IconCache {
    wic: IWICImagingFactory,
    map: HashMap<String, Option<IWICBitmapSource>>,
}

impl IconCache {
    pub fn new() -> windows::core::Result<Self> {
        let wic = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        Ok(Self { wic, map: HashMap::new() })
    }

    /// `source`: ruta de archivo (.lnk/.exe) o `shell:AppsFolder\<aumid>`.
    /// Sin caché propia: el dock guarda el mapa de bits ya subido a la GPU, así no se duplica.
    pub fn get(&mut self, source: &str, px: i32) -> Option<IWICBitmapSource> {
        self.map.clear();
        self.load(source, px).ok()
    }

    /// Imagen codificada (PNG/JPEG de una carátula) → mapa de bits listo para Direct2D.
    pub fn decode(&self, bytes: &[u8]) -> Option<IWICBitmapSource> {
        unsafe {
            let stream = self.wic.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            let dec = self
                .wic
                .CreateDecoderFromStream(&stream, std::ptr::null(), windows::Win32::Graphics::Imaging::WICDecodeMetadataCacheOnLoad)
                .ok()?;
            let frame = dec.GetFrame(0).ok()?;
            self.to_pbgra(&frame.into())
        }
    }

    /// Icono de la bandeja (HICON) → mapa de bits.
    pub fn from_hicon(&self, icon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<IWICBitmapSource> {
        unsafe {
            let bmp = self.wic.CreateBitmapFromHICON(icon).ok()?;
            self.to_pbgra(&bmp.into())
        }
    }

    fn to_pbgra(&self, src: &IWICBitmapSource) -> Option<IWICBitmapSource> {
        unsafe {
            let conv = self.wic.CreateFormatConverter().ok()?;
            conv.Initialize(src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)
                .ok()?;
            let mem = self.wic.CreateBitmapFromSource(&conv, windows::Win32::Graphics::Imaging::WICBitmapCacheOnLoad).ok()?;
            Some(mem.into())
        }
    }

    fn load(&self, source: &str, px: i32) -> windows::core::Result<IWICBitmapSource> {
        unsafe {
            let factory: IShellItemImageFactory =
                SHCreateItemFromParsingName(&HSTRING::from(source), None)?;
            let hbmp = factory.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)?;
            let result = (|| -> windows::core::Result<IWICBitmapSource> {
                let bmp = self.wic.CreateBitmapFromHBITMAP(hbmp, windows::Win32::Graphics::Gdi::HPALETTE::default(), WICBitmapUseAlpha)?;
                let conv = self.wic.CreateFormatConverter()?;
                conv.Initialize(
                    &bmp,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )?;
                // Copia en memoria para no depender del HBITMAP, que se libera abajo.
                let mem = self
                    .wic
                    .CreateBitmapFromSource(&conv, windows::Win32::Graphics::Imaging::WICBitmapCacheOnLoad)?;
                Ok(mem.into())
            })();
            let _ = DeleteObject(hbmp.into());
            result
        }
    }
}
