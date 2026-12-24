//! GDI+ cargado dinámicamente (para dibujar las vistas previas de los PNG y
//! obtener el mapa de bits que se copia al portapapeles) y copia del icono.
//!
//! Se carga `gdiplus.dll` con `LoadLibraryW`/`GetProcAddress` para no necesitar
//! ninguna biblioteca de importación extra al enlazar.

use std::ffi::c_void;
use std::fs;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use std::thread::sleep;
use std::time::Duration;

type HWND = *mut c_void;
type HMODULE = *mut c_void;
type HDC = *mut c_void;
type HGLOBAL = *mut c_void;
type GpBitmap = *mut c_void;
type GpGraphics = *mut c_void;
type GpStatus = i32;

const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;
const GMEM_MOVEABLE: u32 = 0x0002;
const PIXEL_FORMAT_32BPP_ARGB: i32 = 0x0026_200A;
const IMAGE_LOCK_MODE_READ: u32 = 1;
const INTERPOLATION_HIGH_QUALITY_BICUBIC: i32 = 7;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> HMODULE;
    fn GetProcAddress(module: HMODULE, name: *const u8) -> *const c_void;
    fn GlobalAlloc(flags: u32, bytes: usize) -> HGLOBAL;
    fn GlobalLock(handle: HGLOBAL) -> *mut c_void;
    fn GlobalUnlock(handle: HGLOBAL) -> i32;
    fn GlobalFree(handle: HGLOBAL) -> HGLOBAL;
}

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(hwnd: HWND) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, memory: *mut c_void) -> *mut c_void;
    fn CloseClipboard() -> i32;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
}

// ---------------------------------------------------------------------------
// GDI+
// ---------------------------------------------------------------------------

#[repr(C)]
struct StartupInput {
    version: u32,
    debug_callback: *mut c_void,
    suppress_background_thread: i32,
    suppress_external_codecs: i32,
}

#[repr(C)]
struct GpRect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[repr(C)]
struct BitmapData {
    width: u32,
    height: u32,
    stride: i32,
    format: i32,
    scan0: *mut u8,
    reserved: usize,
}

type FnStartup =
    unsafe extern "system" fn(*mut usize, *const StartupInput, *mut c_void) -> GpStatus;
type FnShutdown = unsafe extern "system" fn(usize);
type FnCreateBitmapFromFile =
    unsafe extern "system" fn(*const u16, *mut GpBitmap) -> GpStatus;
type FnDisposeImage = unsafe extern "system" fn(GpBitmap) -> GpStatus;
type FnGetImageWidth = unsafe extern "system" fn(GpBitmap, *mut u32) -> GpStatus;
type FnGetImageHeight = unsafe extern "system" fn(GpBitmap, *mut u32) -> GpStatus;
type FnCreateFromHdc = unsafe extern "system" fn(HDC, *mut GpGraphics) -> GpStatus;
type FnDeleteGraphics = unsafe extern "system" fn(GpGraphics) -> GpStatus;
type FnDrawImageRectI =
    unsafe extern "system" fn(GpGraphics, GpBitmap, i32, i32, i32, i32) -> GpStatus;
type FnSetInterpolationMode = unsafe extern "system" fn(GpGraphics, i32) -> GpStatus;
type FnLockBits =
    unsafe extern "system" fn(GpBitmap, *const GpRect, u32, i32, *mut BitmapData) -> GpStatus;
type FnUnlockBits = unsafe extern "system" fn(GpBitmap, *mut BitmapData) -> GpStatus;

unsafe fn symbol<T: Copy>(module: HMODULE, name: &str) -> Option<T> {
    let mut bytes = name.as_bytes().to_vec();
    bytes.push(0);
    let address = GetProcAddress(module, bytes.as_ptr());
    if address.is_null() || size_of::<T>() != size_of::<*const c_void>() {
        return None;
    }
    Some(std::mem::transmute_copy(&address))
}

/// Instancia de GDI+ mientras la ventana está abierta.
pub struct GdiPlus {
    token: usize,
    shutdown: FnShutdown,
    create_bitmap_from_file: FnCreateBitmapFromFile,
    dispose_image: FnDisposeImage,
    get_image_width: FnGetImageWidth,
    get_image_height: FnGetImageHeight,
    create_from_hdc: FnCreateFromHdc,
    delete_graphics: FnDeleteGraphics,
    draw_image_rect_i: FnDrawImageRectI,
    set_interpolation_mode: FnSetInterpolationMode,
    lock_bits: FnLockBits,
    unlock_bits: FnUnlockBits,
}

impl GdiPlus {
    pub fn start() -> Option<Self> {
        unsafe {
            let dll = wide("gdiplus.dll");
            let module = LoadLibraryW(dll.as_ptr());
            if module.is_null() {
                return None;
            }
            let startup: FnStartup = symbol(module, "GdiplusStartup")?;
            let shutdown: FnShutdown = symbol(module, "GdiplusShutdown")?;
            let create_bitmap_from_file: FnCreateBitmapFromFile =
                symbol(module, "GdipCreateBitmapFromFile")?;
            let dispose_image: FnDisposeImage = symbol(module, "GdipDisposeImage")?;
            let get_image_width: FnGetImageWidth = symbol(module, "GdipGetImageWidth")?;
            let get_image_height: FnGetImageHeight = symbol(module, "GdipGetImageHeight")?;
            let create_from_hdc: FnCreateFromHdc = symbol(module, "GdipCreateFromHDC")?;
            let delete_graphics: FnDeleteGraphics = symbol(module, "GdipDeleteGraphics")?;
            let draw_image_rect_i: FnDrawImageRectI = symbol(module, "GdipDrawImageRectI")?;
            let set_interpolation_mode: FnSetInterpolationMode =
                symbol(module, "GdipSetInterpolationMode")?;
            let lock_bits: FnLockBits = symbol(module, "GdipBitmapLockBits")?;
            let unlock_bits: FnUnlockBits = symbol(module, "GdipBitmapUnlockBits")?;

            let input = StartupInput {
                version: 1,
                debug_callback: ptr::null_mut(),
                suppress_background_thread: 0,
                suppress_external_codecs: 0,
            };
            let mut token = 0usize;
            if startup(&mut token, &input, ptr::null_mut()) != 0 || token == 0 {
                return None;
            }
            Some(Self {
                token,
                shutdown,
                create_bitmap_from_file,
                dispose_image,
                get_image_width,
                get_image_height,
                create_from_hdc,
                delete_graphics,
                draw_image_rect_i,
                set_interpolation_mode,
                lock_bits,
                unlock_bits,
            })
        }
    }

    pub fn load_png(&self, path: &Path) -> Option<GpBitmap> {
        let file = wide_os(path.as_os_str());
        let mut bitmap: GpBitmap = ptr::null_mut();
        let status = unsafe { (self.create_bitmap_from_file)(file.as_ptr(), &mut bitmap) };
        if status == 0 && !bitmap.is_null() {
            Some(bitmap)
        } else {
            None
        }
    }

    pub fn free_image(&self, bitmap: GpBitmap) {
        if !bitmap.is_null() {
            unsafe {
                (self.dispose_image)(bitmap);
            }
        }
    }

    /// Dibuja `image` en `hdc` al tamaño indicado (en píxeles físicos).
    pub fn draw_image(&self, hdc: HDC, image: GpBitmap, x: i32, y: i32, size: i32) {
        if image.is_null() || hdc.is_null() {
            return;
        }
        unsafe {
            let mut graphics: GpGraphics = ptr::null_mut();
            if (self.create_from_hdc)(hdc, &mut graphics) != 0 || graphics.is_null() {
                return;
            }
            let _ = (self.set_interpolation_mode)(graphics, INTERPOLATION_HIGH_QUALITY_BICUBIC);
            let _ = (self.draw_image_rect_i)(graphics, image, x, y, size, size);
            let _ = (self.delete_graphics)(graphics);
        }
    }

    /// Píxeles BGRA (de arriba abajo) de la imagen, listos para un DIB.
    fn pixels(&self, image: GpBitmap) -> Option<(Vec<u8>, usize, usize)> {
        if image.is_null() {
            return None;
        }
        unsafe {
            let mut width = 0u32;
            let mut height = 0u32;
            if (self.get_image_width)(image, &mut width) != 0
                || (self.get_image_height)(image, &mut height) != 0
                || width == 0
                || height == 0
                || width > 4096
                || height > 4096
            {
                return None;
            }
            let mut data = BitmapData {
                width: 0,
                height: 0,
                stride: 0,
                format: 0,
                scan0: ptr::null_mut(),
                reserved: 0,
            };
            let rect = GpRect {
                x: 0,
                y: 0,
                width: width as i32,
                height: height as i32,
            };
            if (self.lock_bits)(
                image,
                &rect,
                IMAGE_LOCK_MODE_READ,
                PIXEL_FORMAT_32BPP_ARGB,
                &mut data,
            ) != 0
                || data.scan0.is_null()
                || data.stride == 0
            {
                return None;
            }

            let w = width as usize;
            let h = height as usize;
            let stride = data.stride as isize;
            if stride.unsigned_abs() < w * 4 {
                let _ = (self.unlock_bits)(image, &mut data);
                return None;
            }
            let mut pixels = vec![0u8; w * h * 4];
            for row in 0..h {
                let source = if stride > 0 {
                    data.scan0.offset(row as isize * stride)
                } else {
                    data.scan0.offset((h as isize - 1 - row as isize) * (-stride))
                };
                ptr::copy_nonoverlapping(source, pixels.as_mut_ptr().add(row * w * 4), w * 4);
            }
            let _ = (self.unlock_bits)(image, &mut data);
            Some((pixels, w, h))
        }
    }
}

impl Drop for GdiPlus {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)(self.token);
        }
    }
}

// ---------------------------------------------------------------------------
// Portapapeles
// ---------------------------------------------------------------------------

/// Copia el icono al portapapeles con varios formatos para que se pueda pegar
/// en Explorador (archivo `.ico`), en procesadores de texto y en apps de imagen.
pub fn copy_icon(
    hwnd: HWND,
    gdi: Option<&GdiPlus>,
    preview: GpBitmap,
    png: &[u8],
    ico: &[u8],
) -> Result<(), String> {
    let mut formats: Vec<(u32, Vec<u8>)> = Vec::new();

    if let Some(gdi) = gdi {
        if let Some((pixels, w, h)) = gdi.pixels(preview) {
            formats.push((CF_DIB, build_dib(&pixels, w, h, false)));
            formats.push((CF_DIBV5, build_dib(&pixels, w, h, true)));
        }
    }

    unsafe {
        let format_name = wide("PNG");
        let png_format = RegisterClipboardFormatW(format_name.as_ptr());
        if png_format != 0 {
            formats.push((png_format, png.to_vec()));
        }
    }

    if let Some(hdrop) = build_hdrop(ico) {
        formats.push((CF_HDROP, hdrop));
    }

    let opened = (0..10).any(|attempt| {
        if attempt > 0 {
            sleep(Duration::from_millis(15));
        }
        unsafe { OpenClipboard(hwnd) != 0 }
    });
    if !opened {
        return Err("No se pudo abrir el portapapeles.".to_string());
    }

    unsafe {
        EmptyClipboard();
        let mut placed = 0usize;
        for (format, data) in &formats {
            if data.is_empty() {
                continue;
            }
            let handle = GlobalAlloc(GMEM_MOVEABLE, data.len());
            if handle.is_null() {
                continue;
            }
            let destination = GlobalLock(handle) as *mut u8;
            if destination.is_null() {
                GlobalFree(handle);
                continue;
            }
            ptr::copy_nonoverlapping(data.as_ptr(), destination, data.len());
            GlobalUnlock(handle);
            if SetClipboardData(*format, handle).is_null() {
                GlobalFree(handle);
            } else {
                placed += 1;
            }
        }
        CloseClipboard();
        if placed == 0 {
            Err("No se pudo copiar el icono al portapapeles.".to_string())
        } else {
            Ok(())
        }
    }
}

fn build_dib(pixels: &[u8], width: usize, height: usize, v5: bool) -> Vec<u8> {
    let header_size = if v5 { 124 } else { 40 };
    let image_size = (width * height * 4) as u32;
    let mut out = Vec::with_capacity(header_size + image_size as usize);

    push_u32(&mut out, header_size as u32);
    push_u32(&mut out, width as u32);
    push_u32(&mut out, height as u32); // positivo: filas de abajo arriba
    push_u16(&mut out, 1); // planos
    push_u16(&mut out, 32); // bits por píxel
    if v5 {
        push_u32(&mut out, 3); // BI_BITFIELDS
    } else {
        push_u32(&mut out, 0); // BI_RGB
    }
    push_u32(&mut out, image_size);
    push_u32(&mut out, 0); // resolución X
    push_u32(&mut out, 0); // resolución Y
    push_u32(&mut out, 0); // colores usados
    push_u32(&mut out, 0); // colores importantes
    if v5 {
        push_u32(&mut out, 0x00FF_0000); // máscara roja
        push_u32(&mut out, 0x0000_FF00); // máscara verde
        push_u32(&mut out, 0x0000_00FF); // máscara azul
        push_u32(&mut out, 0xFF00_0000); // máscara alfa
        push_u32(&mut out, 0x7352_4742); // LCS_sRGB ("sRGB")
        out.extend_from_slice(&[0u8; 36]); // extremos de color
        push_u32(&mut out, 0); // gamma rojo
        push_u32(&mut out, 0); // gamma verde
        push_u32(&mut out, 0); // gamma azul
        push_u32(&mut out, 4); // LCS_GM_IMAGES
        push_u32(&mut out, 0); // datos del perfil
        push_u32(&mut out, 0); // tamaño del perfil
        push_u32(&mut out, 0); // reservado
    }

    let stride = width * 4;
    for row in (0..height).rev() {
        out.extend_from_slice(&pixels[row * stride..row * stride + stride]);
    }
    out
}

/// `CF_HDROP` apuntando a una copia temporal de `icon.ico` para poder pegarlo
/// como archivo en el Explorador.
fn build_hdrop(ico: &[u8]) -> Option<Vec<u8>> {
    let directory = std::env::temp_dir().join("Rich");
    fs::create_dir_all(&directory).ok()?;
    let path = directory.join("icon.ico");
    fs::write(&path, ico).ok()?;

    let wide_path: Vec<u16> = path.as_os_str().encode_wide().collect();
    let mut out = Vec::with_capacity(20 + (wide_path.len() + 2) * 2);
    push_u32(&mut out, 20); // tamaño de DROPFILES
    out.extend_from_slice(&[0u8; 12]); // pt.x, pt.y, fNC
    push_u32(&mut out, 1); // fWide
    for unit in wide_path {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    Some(out)
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_os(value: &std::ffi::OsStr) -> Vec<u16> {
    value.encode_wide().chain(std::iter::once(0)).collect()
}
