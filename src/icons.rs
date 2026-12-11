//! Iconos de apps: shell → HBITMAP → WIC (BGRA premultiplicado), listo para Direct2D.

use std::collections::HashMap;

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeMedianCut, WICBitmapUsePremultipliedAlpha,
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
    pub fn get(&mut self, source: &str, px: i32) -> Option<IWICBitmapSource> {
        let key = format!("{source}|{px}");
        if let Some(v) = self.map.get(&key) {
            return v.clone();
        }
        let v = self.load(source, px).ok();
        self.map.insert(key, v.clone());
        v
    }

    fn load(&self, source: &str, px: i32) -> windows::core::Result<IWICBitmapSource> {
        unsafe {
            let factory: IShellItemImageFactory =
                SHCreateItemFromParsingName(&HSTRING::from(source), None)?;
            let hbmp = factory.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)?;
            let result = (|| -> windows::core::Result<IWICBitmapSource> {
                let bmp = self.wic.CreateBitmapFromHBITMAP(hbmp, windows::Win32::Graphics::Gdi::HPALETTE::default(), WICBitmapUsePremultipliedAlpha)?;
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
