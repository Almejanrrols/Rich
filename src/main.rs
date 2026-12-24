//! Rich — empaqueta varios PNG con transparencia en un único `.ico`.
//!
//! Interfaz Win32 nativa (controles estándar, GDI y GDI+) sin dependencias
//! externas, con la API de Win32 declarada directamente y la interfaz descrita
//! en Ohya (`ui.ini`), que se incrusta al compilar.
//!
//! Flujo: se sueltan los PNG (o se hace clic para elegirlos) en la zona
//! `%PREVIEWZONE% %DROPANDSELECT%` → se empaqueta el `.ico` en memoria y se
//! muestran las vistas previas a sus tamaños reales → las páginas siguientes
//! (enlazadas con `%PREVIEWZONE% from [PAGE N]`) permiten revisarlo,
//! exportarlo o copiarlo al portapapeles.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard;
mod config;
mod icon;

use std::ffi::{c_void, OsString};
use std::fs;
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::ptr;

use config::{ButtonAlign, ControlAction, Page, UiConfig};
use icon::{analyze_png, pack_ico, IconImage, Issue};

const UI_CONFIG_TEXT: &str = include_str!("../ui.ini");

// ---------------------------------------------------------------------------
// Win32: tipos y constantes
// ---------------------------------------------------------------------------

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type HICON = *mut c_void;
type HCURSOR = *mut c_void;
type HFONT = *mut c_void;
type HBRUSH = *mut c_void;
type HDC = *mut c_void;
type HMENU = *mut c_void;
type HGDIOBJ = *mut c_void;
type HANDLE = *mut c_void;
type HDROP = HANDLE;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;

const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_SETCURSOR: u32 = 0x0020;
const WM_SETFONT: u32 = 0x0030;
const WM_SETICON: u32 = 0x0080;
const WM_NCDESTROY: u32 = 0x0082;
const WM_COMMAND: u32 = 0x0111;
const WM_CTLCOLORBTN: u32 = 0x0135;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_DROPFILES: u32 = 0x0233;

const BN_CLICKED: u32 = 0;

const WS_OVERLAPPED: u32 = 0;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;

const SS_LEFT: u32 = 0x0000;
const SS_NOPREFIX: u32 = 0x0080;
const BS_DEFPUSHBUTTON: u32 = 0x0001;

const SW_HIDE: i32 = 0;
const SW_SHOWNORMAL: i32 = 1;
const SW_SHOW: i32 = 5;

const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;

const GWLP_USERDATA: i32 = -21;
const COLOR_WINDOW: i32 = 5;
const TRANSPARENT: i32 = 1;
const LOGPIXELSX: i32 = 88;
const SPI_GETWORKAREA: u32 = 0x0030;
const IDC_ARROW: usize = 32512;
const IDC_HAND: usize = 32649;
const IDI_APPLICATION: usize = 32512;
const HTCLIENT: u32 = 1;

const PS_SOLID: i32 = 0;
const PS_DASH: i32 = 1;
const NULL_BRUSH: i32 = 5;

const DT_CENTER: u32 = 0x0001;
const DT_VCENTER: u32 = 0x0004;
const DT_SINGLELINE: u32 = 0x0020;
const DT_NOPREFIX: u32 = 0x0080;
const DT_END_ELLIPSIS: u32 = 0x8000;

// Diálogos comunes
const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
const OFN_HIDEREADONLY: u32 = 0x0000_0004;
const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
const OFN_ALLOWMULTISELECT: u32 = 0x0000_0200;
const OFN_EXPLORER: u32 = 0x0008_0000;

const MB_OK: u32 = 0x0000_0000;
const MB_ICONERROR: u32 = 0x0000_0010;

// Colores (COLORREF = 0x00BBGGRR)
const COLOR_TEXT: u32 = 0x0014_1414;
const COLOR_MUTED: u32 = 0x005A_5A5A;
const COLOR_ERROR: u32 = 0x0020_20B0;
const COLOR_WHITE: u32 = 0x00FF_FFFF;
const COLOR_PANEL: u32 = 0x00F7_F7F7;
const COLOR_BORDER: u32 = 0x00D9_D9D9;

const ID_TITLE: i32 = 100;
const ID_BODY: i32 = 101;
const ID_BUTTON_BASE: i32 = 102;

/// Tamaño máximo de archivos por conversión.
const MAX_FILES: usize = 5;
const DEFAULT_ICO_NAME: &str = "icon.ico";
const APP_NAME: &str = "Rich";

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: Option<WndProc>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: HINSTANCE,
    h_icon: HICON,
    h_cursor: HCURSOR,
    hbr_background: HBRUSH,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: HICON,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    time: u32,
    pt: Point,
    private: u32,
}

#[repr(C)]
struct CreateStructW {
    lp_create_params: *mut c_void,
    h_instance: HINSTANCE,
    h_menu: HMENU,
    hwnd_parent: HWND,
    cy: i32,
    cx: i32,
    y: i32,
    x: i32,
    style: i32,
    lpsz_name: *const u16,
    lpsz_class: *const u16,
    dw_ex_style: u32,
}

#[repr(C)]
struct PaintStruct {
    hdc: HDC,
    f_erase: i32,
    rc_paint: Rect,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct Size {
    cx: i32,
    cy: i32,
}

#[repr(C)]
struct OpenFileNameW {
    l_struct_size: u32,
    hwnd_owner: HWND,
    h_instance: HINSTANCE,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: isize,
    lpfn_hook: *mut c_void,
    lp_template_name: *const u16,
    pv_reserved: *mut c_void,
    dw_reserved: u32,
    flags_ex: u32,
}

type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
type SubclassProc =
    unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM, usize, usize) -> LRESULT;

/// Los controles hijos también aceptan archivos y reenvían `WM_DROPFILES` a la
/// ventana principal, para que soltar sobre cualquier punto de Rich funcione.
unsafe extern "system" fn child_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_DROPFILES {
        let parent = GetParent(hwnd);
        if !parent.is_null() {
            SendMessageW(parent, WM_DROPFILES, wparam, lparam);
            return 0;
        }
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

#[link(name = "user32")]
extern "system" {
    fn LoadIconW(hinstance: HINSTANCE, name: *const u16) -> HICON;
    fn LoadCursorW(hinstance: HINSTANCE, name: *const u16) -> HCURSOR;
    fn SetCursor(cursor: HCURSOR) -> HCURSOR;
    fn RegisterClassExW(wnd_class: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: HMENU,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    fn ShowWindow(hwnd: HWND, command: i32) -> i32;
    fn UpdateWindow(hwnd: HWND) -> i32;
    fn DestroyWindow(hwnd: HWND) -> i32;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn GetMessageW(msg: *mut Msg, hwnd: HWND, filter_min: u32, filter_max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> LRESULT;
    fn IsDialogMessageW(hwnd: HWND, msg: *mut Msg) -> i32;
    fn PostQuitMessage(exit_code: i32);
    fn SetWindowTextW(hwnd: HWND, text: *const u16) -> i32;
    fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
    fn SetFocus(hwnd: HWND) -> HWND;
    fn EnableWindow(hwnd: HWND, enable: i32) -> i32;
    fn GetClientRect(hwnd: HWND, rect: *mut Rect) -> i32;
    fn MoveWindow(hwnd: HWND, x: i32, y: i32, width: i32, height: i32, repaint: i32) -> i32;
    fn AdjustWindowRectEx(rect: *mut Rect, style: u32, menu: i32, ex_style: u32) -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, data: *mut c_void, flags: u32) -> i32;
    fn MessageBoxW(hwnd: HWND, text: *const u16, caption: *const u16, kind: u32) -> i32;
    fn GetDC(hwnd: HWND) -> HDC;
    fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
    fn SetProcessDPIAware() -> i32;
    fn BeginPaint(hwnd: HWND, paint: *mut PaintStruct) -> HDC;
    fn EndPaint(hwnd: HWND, paint: *const PaintStruct) -> i32;
    fn InvalidateRect(hwnd: HWND, rect: *const Rect, erase: i32) -> i32;
    fn DrawTextW(hdc: HDC, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn ScreenToClient(hwnd: HWND, point: *mut Point) -> i32;
    fn SendMessageW(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
    fn GetParent(hwnd: HWND) -> HWND;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        char_set: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face_name: *const u16,
    ) -> HFONT;
    fn DeleteObject(object: HGDIOBJ) -> i32;
    fn CreateSolidBrush(color: u32) -> HBRUSH;
    fn CreatePen(style: i32, width: i32, color: u32) -> HGDIOBJ;
    fn SelectObject(hdc: HDC, object: HGDIOBJ) -> HGDIOBJ;
    fn GetStockObject(index: i32) -> HGDIOBJ;
    fn RoundRect(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, width: i32, height: i32) -> i32;
    fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    fn SetTextColor(hdc: HDC, color: u32) -> u32;
    fn GetDeviceCaps(hdc: HDC, index: i32) -> i32;
    fn GetTextExtentPoint32W(hdc: HDC, text: *const u16, length: i32, size: *mut Size) -> i32;
}

#[link(name = "comdlg32")]
extern "system" {
    fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
    fn GetSaveFileNameW(ofn: *mut OpenFileNameW) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn DragAcceptFiles(hwnd: HWND, accept: i32);
    fn DragQueryFileW(hdrop: HDROP, file: u32, buffer: *mut u16, length: u32) -> u32;
    fn DragFinish(hdrop: HDROP);
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
}

#[link(name = "comctl32")]
extern "system" {
    fn SetWindowSubclass(
        hwnd: HWND,
        proc: Option<SubclassProc>,
        id: usize,
        data: usize,
    ) -> i32;
    fn DefSubclassProc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT;
}

// ---------------------------------------------------------------------------
// Utilidades
// ---------------------------------------------------------------------------

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn set_text(hwnd: HWND, text: &str) {
    let text = wide(text);
    SetWindowTextW(hwnd, text.as_ptr());
}

unsafe fn show_window(hwnd: HWND, visible: bool) {
    ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE });
}

unsafe fn show_message(owner: HWND, title: &str, text: &str, kind: u32) {
    let text = wide(text);
    let title = wide(title);
    MessageBoxW(owner, text.as_ptr(), title.as_ptr(), kind);
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

pub fn format_kb(bytes: u64) -> String {
    let kb = bytes as f64 / 1024.0;
    let number = if kb < 1000.0 {
        format!("{kb:.1}")
    } else {
        format!("{kb:.0}")
    };
    format!("{} KB", number.replace('.', ","))
}

// ---------------------------------------------------------------------------
// Archivos PNG
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct LoadedFile {
    name: String,
    path: PathBuf,
    width: u32,
    height: u32,
    bytes_len: u64,
    png: Vec<u8>,
}

fn issue_detail(issue: Issue) -> String {
    match issue {
        Issue::InvalidPng => "PNG inválido".to_string(),
        Issue::NotSquare { width, height } => {
            format!("no es cuadrado ({width} × {height} px)")
        }
        Issue::TooLarge { width, height } => {
            format!("supera 256 px ({width} × {height} px)")
        }
        Issue::NotSquareTooLarge { width, height } => {
            format!("no es cuadrado y supera 256 px ({width} × {height} px)")
        }
    }
}

/// Valida todas las rutas; si alguna falla no se carga ninguna.
fn collect_files(paths: &[PathBuf]) -> Result<Vec<LoadedFile>, String> {
    if paths.is_empty() {
        return Err("No se recibieron archivos.".to_string());
    }
    if paths.len() > MAX_FILES {
        return Err(format!(
            "Máximo {MAX_FILES} archivos PNG (16, 32, 64, 128 y 256 px)."
        ));
    }

    let mut files: Vec<LoadedFile> = Vec::with_capacity(paths.len());
    for path in paths {
        let name = display_name(path);
        if !path.is_file() {
            return Err(format!("«{name}» no es un archivo."));
        }
        let is_png = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("png"));
        if !is_png {
            return Err(format!("{name}: solo se aceptan archivos .png."));
        }
        let bytes = fs::read(path).map_err(|_| format!("{name}: no se pudo leer."))?;
        let info = analyze_png(&bytes).map_err(|issue| format!("{name}: {}.", issue_detail(issue)))?;
        if let Some(other) = files.iter().find(|file| file.width == info.width) {
            return Err(format!(
                "{} y {} miden lo mismo ({} px).",
                other.name, name, info.width
            ));
        }
        files.push(LoadedFile {
            name,
            path: path.clone(),
            width: info.width,
            height: info.height,
            bytes_len: bytes.len() as u64,
            png: bytes,
        });
    }

    // De mayor a menor tamaño: el primero (el mayor) se usa para el portapapeles.
    files.sort_by(|a, b| b.width.cmp(&a.width).then_with(|| a.name.cmp(&b.name)));
    Ok(files)
}

/// Lee las rutas de un `HDROP` y libera el identificador con `DragFinish`.
unsafe fn read_hdrop(hdrop: HDROP) -> Vec<PathBuf> {
    let count = DragQueryFileW(hdrop, u32::MAX, ptr::null_mut(), 0) as usize;
    let mut paths = Vec::with_capacity(count);
    for index in 0..count {
        let len = DragQueryFileW(hdrop, index as u32, ptr::null_mut(), 0) as usize;
        if len == 0 {
            continue;
        }
        let mut buffer = vec![0u16; len + 1];
        let copied =
            DragQueryFileW(hdrop, index as u32, buffer.as_mut_ptr(), (len + 1) as u32) as usize;
        if copied > 0 {
            buffer.truncate(copied);
            paths.push(PathBuf::from(OsString::from_wide(&buffer)));
        }
    }
    DragFinish(hdrop);
    paths
}

// ---------------------------------------------------------------------------
// Diálogos nativos
// ---------------------------------------------------------------------------

unsafe fn pick_png_files(hwnd: HWND) -> Option<Vec<PathBuf>> {
    let filter: Vec<u16> = "Archivos PNG\0*.png\0Todos los archivos\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = wide("Elegir imágenes PNG");
    let def_ext = wide("png");
    let mut buffer = vec![0u16; 65_536];

    let mut ofn = OpenFileNameW {
        l_struct_size: size_of::<OpenFileNameW>() as u32,
        hwnd_owner: hwnd,
        h_instance: ptr::null_mut(),
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: buffer.as_mut_ptr(),
        n_max_file: buffer.len() as u32,
        lpstr_file_title: ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: ptr::null(),
        lpstr_title: title.as_ptr(),
        flags: OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_ALLOWMULTISELECT
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: def_ext.as_ptr(),
        l_cust_data: 0,
        lpfn_hook: ptr::null_mut(),
        lp_template_name: ptr::null(),
        pv_reserved: ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    if GetOpenFileNameW(&mut ofn) == 0 {
        return None;
    }

    let first_end = buffer.iter().position(|&unit| unit == 0)?;
    let first = OsString::from_wide(&buffer[..first_end]);
    // Un solo archivo: "ruta\0\0". Varios: "carpeta\0archivo1\0archivo2\0\0".
    if buffer.get(first_end + 1).copied().unwrap_or(0) == 0 {
        return Some(vec![PathBuf::from(first)]);
    }

    let directory = PathBuf::from(first);
    let mut paths = Vec::new();
    let mut pos = first_end + 1;
    while pos < buffer.len() && buffer[pos] != 0 {
        let Some(rel_end) = buffer[pos..]
            .iter()
            .position(|&unit| unit == 0)
            .map(|offset| pos + offset)
        else {
            break;
        };
        paths.push(directory.join(OsString::from_wide(&buffer[pos..rel_end])));
        pos = rel_end + 1;
    }
    if paths.is_empty() {
        None
    } else {
        Some(paths)
    }
}

unsafe fn save_ico_dialog(hwnd: HWND) -> Option<PathBuf> {
    let filter: Vec<u16> = "Icono de Windows (*.ico)\0*.ico\0Todos los archivos\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = wide("Exportar icono");
    let def_ext = wide("ico");
    let mut buffer = vec![0u16; 32_768];
    let default_name: Vec<u16> = DEFAULT_ICO_NAME.encode_utf16().collect();
    buffer[..default_name.len()].copy_from_slice(&default_name);

    let mut ofn = OpenFileNameW {
        l_struct_size: size_of::<OpenFileNameW>() as u32,
        hwnd_owner: hwnd,
        h_instance: ptr::null_mut(),
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: buffer.as_mut_ptr(),
        n_max_file: buffer.len() as u32,
        lpstr_file_title: ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: ptr::null(),
        lpstr_title: title.as_ptr(),
        flags: OFN_EXPLORER
            | OFN_OVERWRITEPROMPT
            | OFN_PATHMUSTEXIST
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: def_ext.as_ptr(),
        l_cust_data: 0,
        lpfn_hook: ptr::null_mut(),
        lp_template_name: ptr::null(),
        pv_reserved: ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    if GetSaveFileNameW(&mut ofn) == 0 {
        return None;
    }
    let len = buffer.iter().position(|&unit| unit == 0)?;
    if len == 0 {
        None
    } else {
        Some(PathBuf::from(OsString::from_wide(&buffer[..len])))
    }
}

// ---------------------------------------------------------------------------
// Ventana y estado de la interfaz
// ---------------------------------------------------------------------------

struct Notice {
    text: String,
    error: bool,
}

struct WindowState {
    config: UiConfig,
    hinstance: HINSTANCE,
    hwnd: HWND,
    dpi: u32,
    title_font: HFONT,
    body_font: HFONT,
    ui_font: HFONT,
    small_font: HFONT,
    hint_font: HFONT,
    white_brush: HBRUSH,
    title: HWND,
    body: HWND,
    buttons: Vec<HWND>,
    page: usize,
    files: Vec<LoadedFile>,
    previews: Vec<*mut c_void>,
    gdi: Option<clipboard::GdiPlus>,
    ico: Vec<u8>,
    status: Option<Notice>,
}

impl WindowState {
    fn new(config: UiConfig, dpi: u32, hinstance: HINSTANCE) -> Self {
        Self {
            config,
            hinstance,
            hwnd: ptr::null_mut(),
            dpi,
            title_font: ptr::null_mut(),
            body_font: ptr::null_mut(),
            ui_font: ptr::null_mut(),
            small_font: ptr::null_mut(),
            hint_font: ptr::null_mut(),
            white_brush: ptr::null_mut(),
            title: ptr::null_mut(),
            body: ptr::null_mut(),
            buttons: Vec::new(),
            page: 0,
            files: Vec::new(),
            previews: Vec::new(),
            gdi: clipboard::GdiPlus::start(),
            ico: Vec::new(),
            status: None,
        }
    }

    fn active_page(&self) -> &Page {
        &self.config.pages[self.page]
    }

    fn scale(&self, value: i32) -> i32 {
        ((value as f32 * self.dpi as f32 / 96.0).round() as i32).max(1)
    }

    unsafe fn make_font(&self, points: i32, weight: i32) -> HFONT {
        let height = -((points as f32 * self.dpi as f32 / 72.0).round() as i32).max(1);
        let face = wide("Segoe UI");
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1, // DEFAULT_CHARSET
            0,
            0,
            5, // CLEARTYPE_QUALITY
            0,
            face.as_ptr(),
        )
    }

    unsafe fn create_child(&self, class: &str, text: &str, style: u32, id: i32) -> HWND {
        let class = wide(class);
        let text = wide(text);
        CreateWindowExW(
            0,
            class.as_ptr(),
            text.as_ptr(),
            WS_CHILD | style,
            0,
            0,
            0,
            0,
            self.hwnd,
            id as isize as HMENU,
            self.hinstance,
            ptr::null_mut(),
        )
    }

    unsafe fn init_controls(&mut self) {
        self.title_font = self.make_font(20, 600);
        self.body_font = self.make_font(11, 400);
        self.ui_font = self.make_font(10, 400);
        self.small_font = self.make_font(9, 400);
        self.hint_font = self.make_font(14, 600);
        self.white_brush = CreateSolidBrush(COLOR_WHITE);

        self.title = self.create_child("STATIC", "", SS_LEFT | SS_NOPREFIX, ID_TITLE);
        self.body = self.create_child("STATIC", "", SS_LEFT | SS_NOPREFIX, ID_BODY);

        let button_count = self
            .config
            .pages
            .iter()
            .map(|page| page.buttons.len())
            .max()
            .unwrap_or(0);
        self.buttons = Vec::with_capacity(button_count);
        for index in 0..button_count {
            let button = self.create_child(
                "BUTTON",
                "",
                WS_TABSTOP | BS_DEFPUSHBUTTON,
                ID_BUTTON_BASE + index as i32,
            );
            self.buttons.push(button);
        }

        let set_font = |control: HWND, font: HFONT| {
            if !control.is_null() && !font.is_null() {
                SendMessageW(control, WM_SETFONT, font as usize, 1);
            }
        };
        set_font(self.title, self.title_font);
        set_font(self.body, self.body_font);
        for &button in &self.buttons {
            set_font(button, self.ui_font);
        }

        self.show_page(0);
    }

    /// Acepta archivos soltados sobre la ventana y sobre cualquier control hijo.
    unsafe fn accept_drops(&self) {
        DragAcceptFiles(self.hwnd, 1);
        let children = std::iter::once(self.title)
            .chain(std::iter::once(self.body))
            .chain(self.buttons.iter().copied());
        for child in children {
            if !child.is_null() {
                DragAcceptFiles(child, 1);
                SetWindowSubclass(child, Some(child_subclass), 1, 0);
            }
        }
    }

    unsafe fn client_size(&self) -> (i32, i32) {
        let mut client = Rect::default();
        GetClientRect(self.hwnd, &mut client);
        (client.right.max(1), client.bottom.max(1))
    }

    fn button_row(&self, height: i32) -> (i32, i32) {
        let button_h = self.scale(34);
        let button_y = height - self.scale(30) - button_h;
        (button_h, button_y)
    }

    fn panel_rect(&self, width: i32, height: i32) -> Rect {
        let margin = self.scale(32);
        let (_, button_y) = self.button_row(height);
        let status_y = button_y - self.scale(24);
        Rect {
            left: margin,
            top: self.scale(124),
            right: (width - margin).max(margin + 1),
            bottom: (status_y - self.scale(8)).max(self.scale(124) + 1),
        }
    }

    fn status_rect(&self, width: i32, height: i32) -> Rect {
        let margin = self.scale(32);
        let (_, button_y) = self.button_row(height);
        let top = button_y - self.scale(24);
        Rect {
            left: margin,
            top,
            right: (width - margin).max(margin + 1),
            bottom: top + self.scale(18),
        }
    }

    unsafe fn measure_text(&self, text: &str) -> i32 {
        let hdc = GetDC(self.hwnd);
        if hdc.is_null() {
            return 0;
        }
        let old_font = SelectObject(hdc, self.ui_font);
        let wide = wide(text);
        let mut size = Size { cx: 0, cy: 0 };
        GetTextExtentPoint32W(hdc, wide.as_ptr(), wide.len() as i32 - 1, &mut size);
        if !old_font.is_null() {
            SelectObject(hdc, old_font);
        }
        ReleaseDC(self.hwnd, hdc);
        size.cx
    }

    unsafe fn relayout(&self) {
        let (width, height) = self.client_size();
        let margin = self.scale(32);
        let (button_h, button_y) = self.button_row(height);
        let page = self.active_page();

        MoveWindow(
            self.title,
            margin,
            self.scale(28),
            (width - margin * 2).max(1),
            self.scale(44),
            1,
        );
        MoveWindow(
            self.body,
            margin,
            self.scale(82),
            (width - margin * 2).max(1),
            self.scale(26),
            1,
        );

        // Cada botón se alinea a la izquierda o a la derecha (right por
        // defecto) en el orden en que aparece en ui.ini; el ancho se ajusta a
        // su etiqueta con un mínimo de 108 px. En el grupo de la derecha el
        // primer botón declarado tiene preferencia y ocupa el extremo derecho;
        // los siguientes se colocan a su izquierda.
        let gap = self.scale(12);
        let min_width = self.scale(108);
        let padding = self.scale(32);
        let widths: Vec<i32> = page
            .buttons
            .iter()
            .map(|button| (self.measure_text(&button.label) + padding).max(min_width))
            .collect();
        let mut left_x = margin;
        let mut right_x = width - margin;
        for (index, &button) in self.buttons.iter().enumerate() {
            let (Some(data), Some(&button_width)) = (page.buttons.get(index), widths.get(index))
            else {
                continue;
            };
            let x = match data.align {
                ButtonAlign::Left => {
                    let x = left_x;
                    left_x += button_width + gap;
                    x
                }
                ButtonAlign::Right => {
                    right_x -= button_width;
                    let x = right_x;
                    right_x -= gap;
                    x
                }
            };
            MoveWindow(button, x, button_y, button_width, button_h, 1);
        }
    }

    fn page_body(&self, page: &Page) -> Option<String> {
        let template = if self.files.is_empty() {
            page.text.as_deref()
        } else {
            page.text_with_files.as_deref().or(page.text.as_deref())
        }?;
        Some(config::expand_text(
            template,
            self.files.len(),
            &format_kb(self.ico.len() as u64),
        ))
    }

    unsafe fn show_page(&mut self, index: usize) {
        self.page = index;
        self.status = None;
        let page = &self.config.pages[index];

        let window_title = page
            .window_title
            .as_deref()
            .unwrap_or(&self.config.titlebar);
        set_text(self.hwnd, window_title);

        set_text(self.title, page.title.as_deref().unwrap_or(""));
        show_window(self.title, true);

        if let Some(body) = self.page_body(page) {
            set_text(self.body, &body);
            show_window(self.body, true);
        } else {
            set_text(self.body, "");
            show_window(self.body, false);
        }

        let has_files = !self.files.is_empty();
        for (button_index, &button) in self.buttons.iter().enumerate() {
            if let Some(data) = page.buttons.get(button_index) {
                set_text(button, &data.label);
                // «Convertir» solo tiene sentido cuando hay archivos cargados.
                let visible = has_files || data.action != Some(ControlAction::Convert);
                show_window(button, visible);
                EnableWindow(button, 1);
            } else {
                show_window(button, false);
            }
        }
        self.relayout();

        if page.buttons.is_empty() {
            SetFocus(self.hwnd);
        } else if let Some(&first) = self.buttons.first() {
            SetFocus(first);
        }
        self.invalidate();
    }

    unsafe fn invalidate(&self) {
        InvalidateRect(self.hwnd, ptr::null(), 1);
    }

    unsafe fn point_in_panel(&self, x: i32, y: i32) -> bool {
        let (width, height) = self.client_size();
        let panel = self.panel_rect(width, height);
        x >= panel.left && x < panel.right && y >= panel.top && y < panel.bottom
    }

    fn drop_target_active(&self) -> bool {
        let page = self.active_page();
        page.preview_zone && page.drop_and_select
    }

    fn cursor_in_panel(&self) -> bool {
        unsafe {
            let mut point = Point { x: 0, y: 0 };
            if GetCursorPos(&mut point) == 0 {
                return false;
            }
            ScreenToClient(self.hwnd, &mut point);
            self.point_in_panel(point.x, point.y)
        }
    }

    fn clear_previews(&mut self) {
        if let Some(gdi) = &self.gdi {
            for preview in self.previews.drain(..) {
                gdi.free_image(preview);
            }
        } else {
            self.previews.clear();
        }
    }

    /// Empaqueta el `.ico` en memoria a partir de los archivos cargados.
    fn rebuild_ico(&mut self) -> Result<(), ()> {
        if self.files.is_empty() {
            self.ico.clear();
            return Ok(());
        }
        let images: Vec<IconImage<'_>> = self
            .files
            .iter()
            .map(|file| IconImage {
                width: file.width as u16,
                height: file.height as u16,
                png: &file.png,
            })
            .collect();
        match pack_ico(&images) {
            Ok(bytes) => {
                self.ico = bytes;
                Ok(())
            }
            Err(_) => {
                self.ico.clear();
                Err(())
            }
        }
    }

    fn ensure_ico(&mut self) -> Result<(), ()> {
        if self.ico.is_empty() {
            self.rebuild_ico()
        } else {
            Ok(())
        }
    }

    unsafe fn apply_files(&mut self, paths: Vec<PathBuf>) {
        match collect_files(&paths) {
            Ok(files) => {
                self.clear_previews();
                if let Some(gdi) = &self.gdi {
                    for file in &files {
                        let preview = gdi.load_png(&file.path).unwrap_or(ptr::null_mut());
                        self.previews.push(preview);
                    }
                } else {
                    self.previews.resize(files.len(), ptr::null_mut());
                }
                self.files = files;
                self.ico.clear();
                let packed = self.rebuild_ico().is_ok();

                let target = self
                    .config
                    .drop_page_index()
                    .or_else(|| self.config.pages.iter().position(|page| page.preview_zone))
                    .unwrap_or(0);
                let rule = self.config.pages[target].das_have_files.clone();
                self.show_page(target);
                if !packed {
                    self.status = Some(Notice {
                        text: "No se pudo construir el archivo .ico.".to_string(),
                        error: true,
                    });
                    self.invalidate();
                } else if let Some(action) = rule {
                    self.run_control_action(action);
                }
            }
            Err(message) => {
                self.status = Some(Notice {
                    text: message,
                    error: true,
                });
                self.invalidate();
            }
        }
    }

    unsafe fn open_picker(&mut self) {
        if let Some(paths) = pick_png_files(self.hwnd) {
            self.apply_files(paths);
        }
    }

    unsafe fn handle_drop(&mut self, hdrop: HDROP) {
        let paths = read_hdrop(hdrop);
        self.apply_files(paths);
    }

    unsafe fn convert(&mut self) {
        if self.files.is_empty() {
            return;
        }
        match self.rebuild_ico() {
            Ok(()) => {
                if self.page + 1 < self.config.pages.len() {
                    self.show_page(self.page + 1);
                } else {
                    self.invalidate();
                }
            }
            Err(()) => {
                self.status = Some(Notice {
                    text: "No se pudo construir el archivo .ico.".to_string(),
                    error: true,
                });
                self.invalidate();
            }
        }
    }

    unsafe fn export_icon(&mut self) {
        if self.files.is_empty() {
            return;
        }
        if self.ensure_ico().is_err() {
            self.status = Some(Notice {
                text: "No se pudo construir el archivo .ico.".to_string(),
                error: true,
            });
            self.invalidate();
            return;
        }
        let Some(path) = save_ico_dialog(self.hwnd) else {
            return;
        };
        let name = display_name(&path);
        self.status = Some(match fs::write(&path, &self.ico) {
            Ok(()) => Notice {
                text: format!("{name} exportado correctamente."),
                error: false,
            },
            Err(error) => Notice {
                text: format!("No se pudo guardar {name}: {error}"),
                error: true,
            },
        });
        self.invalidate();
    }

    unsafe fn copy_to_clipboard(&mut self) {
        if self.files.is_empty() {
            return;
        }
        if self.ensure_ico().is_err() {
            self.status = Some(Notice {
                text: "No se pudo construir el archivo .ico.".to_string(),
                error: true,
            });
            self.invalidate();
            return;
        }
        let Some(first) = self.files.first() else {
            return;
        };
        let preview = self.previews.first().copied().unwrap_or(ptr::null_mut());
        let result = clipboard::copy_icon(
            self.hwnd,
            self.gdi.as_ref(),
            preview,
            &first.png,
            &self.ico,
        );
        self.status = Some(match result {
            Ok(()) => Notice {
                text: "Icono copiado al portapapeles.".to_string(),
                error: false,
            },
            Err(message) => Notice {
                text: message,
                error: true,
            },
        });
        self.invalidate();
    }

    unsafe fn run_control_action(&mut self, action: ControlAction) {
        match action {
            ControlAction::GoTo(number) => {
                if let Some(index) = self.config.page_index(number) {
                    self.show_page(index);
                }
            }
            ControlAction::Exit => {
                DestroyWindow(self.hwnd);
            }
            ControlAction::Convert => self.convert(),
            ControlAction::Export => self.export_icon(),
            ControlAction::Copy => self.copy_to_clipboard(),
            ControlAction::Select => self.open_picker(),
        }
    }

    unsafe fn on_command(&mut self, id: i32, notification: u32) {
        if notification != BN_CLICKED || id < ID_BUTTON_BASE {
            return;
        }
        let index = (id - ID_BUTTON_BASE) as usize;
        let action = self
            .active_page()
            .buttons
            .get(index)
            .and_then(|button| button.action.clone());
        if let Some(action) = action {
            self.run_control_action(action);
        }
    }

    // -----------------------------------------------------------------------
    // Pintado propio: zona de soltar, vistas previas y línea de estado
    // -----------------------------------------------------------------------

    unsafe fn on_paint(&mut self) {
        let mut paint: PaintStruct = std::mem::zeroed();
        let hdc = BeginPaint(self.hwnd, &mut paint);
        if hdc.is_null() {
            return;
        }
        let (width, height) = self.client_size();
        let panel = self.panel_rect(width, height);
        let page = &self.config.pages[self.page];
        if page.preview_zone {
            if self.files.is_empty() {
                self.paint_empty_panel(hdc, panel, page);
            } else {
                self.paint_preview_panel(hdc, panel);
            }
        }
        self.paint_status(hdc, width, height);
        EndPaint(self.hwnd, &paint);
    }

    unsafe fn paint_empty_panel(&self, hdc: HDC, panel: Rect, page: &Page) {
        let radius = self.scale(12);
        let pen = CreatePen(PS_DASH, 1, COLOR_BORDER);
        let old_pen = if !pen.is_null() {
            SelectObject(hdc, pen)
        } else {
            ptr::null_mut()
        };
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        RoundRect(
            hdc,
            panel.left,
            panel.top,
            panel.right,
            panel.bottom,
            radius * 2,
            radius * 2,
        );
        SelectObject(hdc, old_brush);
        if !pen.is_null() {
            SelectObject(hdc, old_pen);
            DeleteObject(pen);
        }

        SetBkMode(hdc, TRANSPARENT);
        let center_y = (panel.top + panel.bottom) / 2;
        let inset = self.scale(16);

        // `%PREVIEWZONE% from [PAGE N]` hereda las pistas de la página de origen.
        let hints_page = page
            .preview_from
            .and_then(|number| self.config.page_index(number))
            .map(|index| &self.config.pages[index])
            .unwrap_or(page);
        let line1 = hints_page
            .drop_text
            .as_deref()
            .unwrap_or("Suelta aquí tus PNG");
        if !line1.is_empty() {
            let old_font = SelectObject(hdc, self.hint_font);
            SetTextColor(hdc, COLOR_TEXT);
            let mut line1 = wide(line1);
            let mut rect1 = Rect {
                left: panel.left + inset,
                top: center_y - self.scale(26),
                right: panel.right - inset,
                bottom: center_y - self.scale(2),
            };
            DrawTextW(
                hdc,
                line1.as_mut_ptr(),
                -1,
                &mut rect1,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(hdc, old_font);
        }

        let line2 = hints_page
            .select_text
            .as_deref()
            .unwrap_or("o haz clic para seleccionarlos");
        if !line2.is_empty() {
            let old_font = SelectObject(hdc, self.body_font);
            SetTextColor(hdc, COLOR_MUTED);
            let mut line2 = wide(line2);
            let mut rect2 = Rect {
                left: panel.left + inset,
                top: center_y + self.scale(2),
                right: panel.right - inset,
                bottom: center_y + self.scale(26),
            };
            DrawTextW(
                hdc,
                line2.as_mut_ptr(),
                -1,
                &mut rect2,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(hdc, old_font);
        }
    }

    unsafe fn paint_preview_panel(&self, hdc: HDC, panel: Rect) {
        let radius = self.scale(12);
        let brush = CreateSolidBrush(COLOR_PANEL);
        let old_brush = SelectObject(hdc, brush);
        let pen = CreatePen(PS_SOLID, 1, COLOR_BORDER);
        let old_pen = if !pen.is_null() {
            SelectObject(hdc, pen)
        } else {
            ptr::null_mut()
        };
        RoundRect(
            hdc,
            panel.left,
            panel.top,
            panel.right,
            panel.bottom,
            radius * 2,
            radius * 2,
        );
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        if !pen.is_null() {
            DeleteObject(pen);
        }
        DeleteObject(brush);

        if self.files.is_empty() {
            return;
        }

        let gap = self.scale(14);
        let min_column = self.scale(76);
        let columns: Vec<i32> = self
            .files
            .iter()
            .map(|file| (file.width as i32).max(min_column))
            .collect();
        let total: i32 = columns.iter().sum::<i32>() + gap * (self.files.len() as i32 - 1);
        let panel_width = panel.right - panel.left;
        let mut x = panel.left + ((panel_width - total) / 2).max(self.scale(8));

        let baseline = panel.bottom - self.scale(18) - self.scale(44);
        let line_height = self.scale(17);

        SetBkMode(hdc, TRANSPARENT);
        let old_font = SelectObject(hdc, self.small_font);

        for (index, file) in self.files.iter().enumerate() {
            let size = file.width as i32;
            let column = columns[index];
            let icon_x = x + (column - size) / 2;
            let icon_y = baseline - size;

            if let Some(gdi) = &self.gdi {
                if let Some(&preview) = self.previews.get(index) {
                    gdi.draw_image(hdc, preview, icon_x, icon_y, size);
                }
            }

            let mut label_rect = Rect {
                left: x - self.scale(12),
                top: baseline + self.scale(8),
                right: x + column + self.scale(12),
                bottom: baseline + self.scale(8) + line_height,
            };
            SetTextColor(hdc, COLOR_TEXT);
            let label = wide(&format!("{} px", file.width));
            DrawTextW(
                hdc,
                label.as_ptr(),
                -1,
                &mut label_rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            let mut size_rect = Rect {
                left: label_rect.left,
                top: label_rect.top + line_height,
                right: label_rect.right,
                bottom: label_rect.top + line_height * 2,
            };
            SetTextColor(hdc, COLOR_MUTED);
            let weight = wide(&format_kb(file.bytes_len));
            DrawTextW(
                hdc,
                weight.as_ptr(),
                -1,
                &mut size_rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );

            x += column + gap;
        }
        SelectObject(hdc, old_font);
    }

    unsafe fn paint_status(&self, hdc: HDC, width: i32, height: i32) {
        let Some(notice) = &self.status else {
            return;
        };
        let mut rect = self.status_rect(width, height);
        let old_font = SelectObject(hdc, self.small_font);
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, if notice.error { COLOR_ERROR } else { COLOR_MUTED });
        let text = wide(&notice.text);
        DrawTextW(
            hdc,
            text.as_ptr(),
            -1,
            &mut rect,
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(hdc, old_font);
    }
}

impl Drop for WindowState {
    fn drop(&mut self) {
        self.clear_previews();
        unsafe {
            for font in [
                self.title_font,
                self.body_font,
                self.ui_font,
                self.small_font,
                self.hint_font,
            ] {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
            if !self.white_brush.is_null() {
                DeleteObject(self.white_brush);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Procedimiento de ventana
// ---------------------------------------------------------------------------

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState;
        if !pointer.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(pointer));
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState;
    let state = if pointer.is_null() {
        None
    } else {
        Some(&mut *pointer)
    };

    match msg {
        WM_CREATE => {
            let create = &*(lparam as *const CreateStructW);
            let state = &mut *(create.lp_create_params as *mut WindowState);
            state.hwnd = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lp_create_params as isize);
            state.init_controls();
            0
        }
        WM_COMMAND => {
            if let Some(state) = state {
                let id = (wparam & 0xFFFF) as i32;
                let notification = ((wparam >> 16) & 0xFFFF) as u32;
                state.on_command(id, notification);
            }
            0
        }
        WM_DROPFILES => {
            if let Some(state) = state {
                state.handle_drop(wparam as HDROP);
            }
            0
        }
        WM_PAINT => {
            if let Some(state) = state {
                state.on_paint();
            }
            0
        }
        WM_LBUTTONUP => {
            if let Some(state) = state {
                let x = (lparam & 0xFFFF) as u16 as i16 as i32;
                let y = ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32;
                if state.drop_target_active() && state.point_in_panel(x, y) {
                    SetFocus(hwnd);
                    state.open_picker();
                }
            }
            0
        }
        WM_SETCURSOR => {
            if (lparam & 0xFFFF) as u32 == HTCLIENT {
                if let Some(state) = state {
                    if state.drop_target_active() && state.cursor_in_panel() {
                        let cursor = LoadCursorW(ptr::null_mut(), IDC_HAND as *const u16);
                        SetCursor(cursor);
                        return 1;
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        WM_CTLCOLORSTATIC => {
            if let Some(state) = state {
                let hdc = wparam as HDC;
                SetBkMode(hdc, TRANSPARENT);
                if lparam == state.body as isize {
                    SetTextColor(hdc, COLOR_MUTED);
                } else {
                    SetTextColor(hdc, COLOR_TEXT);
                }
                return state.white_brush as LRESULT;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CTLCOLORBTN => {
            if let Some(state) = state {
                let hdc = wparam as HDC;
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, COLOR_TEXT);
                return state.white_brush as LRESULT;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------
// Punto de entrada
// ---------------------------------------------------------------------------

fn main() {
    let config = match UiConfig::parse(UI_CONFIG_TEXT) {
        Ok(config) => config,
        Err(message) => {
            unsafe {
                show_message(
                    ptr::null_mut(),
                    APP_NAME,
                    &format!("ui.ini no es válido:\n\n{message}"),
                    MB_OK | MB_ICONERROR,
                );
            }
            return;
        }
    };
    unsafe {
        SetProcessDPIAware();
    }
    let dpi = unsafe {
        let screen_dc = GetDC(ptr::null_mut());
        let value = GetDeviceCaps(screen_dc, LOGPIXELSX);
        ReleaseDC(ptr::null_mut(), screen_dc);
        if value > 0 {
            value as u32
        } else {
            96
        }
    };
    unsafe {
        run(config, dpi);
    }
}

unsafe fn run(config: UiConfig, dpi: u32) {
    let hinstance = GetModuleHandleW(ptr::null());
    let class_name = wide("RichIconWindow");
    let mut icon = LoadIconW(hinstance, 1usize as *const u16);
    if icon.is_null() {
        icon = LoadIconW(ptr::null_mut(), IDI_APPLICATION as *const u16);
    }
    let cursor = LoadCursorW(ptr::null_mut(), IDC_ARROW as *const u16);

    let wnd_class = WndClassExW {
        cb_size: size_of::<WndClassExW>() as u32,
        style: 0x0002 | 0x0001, // CS_HREDRAW | CS_VREDRAW
        lpfn_wnd_proc: Some(window_proc),
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinstance,
        h_icon: icon,
        h_cursor: cursor,
        hbr_background: (COLOR_WINDOW + 1) as isize as HBRUSH,
        lpsz_menu_name: ptr::null(),
        lpsz_class_name: class_name.as_ptr(),
        h_icon_sm: icon,
    };
    if RegisterClassExW(&wnd_class) == 0 {
        show_message(
            ptr::null_mut(),
            APP_NAME,
            "No se pudo registrar la ventana de Rich.",
            MB_OK | MB_ICONERROR,
        );
        return;
    }

    let scale = |value: i32| -> i32 { ((value as f32 * dpi as f32 / 96.0).round() as i32).max(1) };
    let client_width = scale(780);
    let client_height = scale(560);

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let mut frame = Rect {
        left: 0,
        top: 0,
        right: client_width,
        bottom: client_height,
    };
    AdjustWindowRectEx(&mut frame, style, 0, 0);
    let window_width = frame.right - frame.left;
    let window_height = frame.bottom - frame.top;

    let mut work_area = Rect::default();
    SystemParametersInfoW(
        SPI_GETWORKAREA,
        0,
        &mut work_area as *mut _ as *mut c_void,
        0,
    );
    let x = work_area.left + ((work_area.right - work_area.left - window_width) / 2).max(0);
    let y = work_area.top + ((work_area.bottom - work_area.top - window_height) / 2).max(0);

    let title = wide(&config.titlebar);
    let state = Box::into_raw(Box::new(WindowState::new(config, dpi, hinstance)));
    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        title.as_ptr(),
        style,
        x,
        y,
        window_width,
        window_height,
        ptr::null_mut(),
        ptr::null_mut(),
        hinstance,
        state as *mut c_void,
    );
    if hwnd.is_null() {
        drop(Box::from_raw(state));
        show_message(
            ptr::null_mut(),
            APP_NAME,
            "No se pudo crear la ventana de Rich.",
            MB_OK | MB_ICONERROR,
        );
        return;
    }

    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState;
    if !state.is_null() {
        (*state).accept_drops();
    }
    SendMessageW(hwnd, WM_SETICON, ICON_SMALL, icon as LPARAM);
    SendMessageW(hwnd, WM_SETICON, ICON_BIG, icon as LPARAM);
    ShowWindow(hwnd, SW_SHOWNORMAL);
    UpdateWindow(hwnd);

    let mut message: Msg = std::mem::zeroed();
    while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
        if IsDialogMessageW(hwnd, &mut message) == 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

// ---------------------------------------------------------------------------
// Pruebas
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(memory: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(memory: *mut c_void) -> i32;
    }

    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("icon")
            .join(name)
    }

    /// Carpeta temporal que se elimina al salir de la prueba.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("rich-test-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }

        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, bytes).unwrap();
            path
        }

        fn copy(&self, fixture_name: &str, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::copy(fixture(fixture_name), &path).unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in data {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut input = Vec::from(&kind[..]);
        input.extend_from_slice(data);
        out.extend_from_slice(&crc32(&input).to_be_bytes());
        out
    }

    /// PNG estructuralmente válido (a `analyze_png` le basta con los chunks).
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::from([0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        out.extend_from_slice(&chunk(b"IHDR", &ihdr));
        out.extend_from_slice(&chunk(b"IDAT", &[0u8; 4]));
        out.extend_from_slice(&chunk(b"IEND", &[]));
        out
    }

    /// Construye en memoria un `HDROP` con la misma disposición que `DROPFILES`.
    fn make_hdrop(paths: &[&Path]) -> HDROP {
        unsafe {
            let mut bytes: Vec<u8> = Vec::new();
            bytes.extend_from_slice(&20u32.to_le_bytes()); // pFiles
            bytes.extend_from_slice(&[0u8; 12]); // pt y fNC
            bytes.extend_from_slice(&1u32.to_le_bytes()); // fWide
            for path in paths {
                for unit in path.as_os_str().encode_wide() {
                    bytes.extend_from_slice(&unit.to_le_bytes());
                }
                bytes.extend_from_slice(&[0, 0]);
            }
            bytes.extend_from_slice(&[0, 0]);

            let handle = GlobalAlloc(0x0042, bytes.len()); // GHND
            assert!(!handle.is_null());
            let destination = GlobalLock(handle) as *mut u8;
            assert!(!destination.is_null());
            ptr::copy_nonoverlapping(bytes.as_ptr(), destination, bytes.len());
            GlobalUnlock(handle);
            handle as HDROP
        }
    }

    #[test]
    fn reads_paths_from_an_hdrop() {
        let first = PathBuf::from(r"C:\carpeta\16.png");
        let second = PathBuf::from(r"C:\carpeta\con espacios\256.png");
        let hdrop = make_hdrop(&[&first, &second]);
        let paths = unsafe { read_hdrop(hdrop) };
        assert_eq!(paths, vec![first, second]);
    }

    #[test]
    fn reads_an_empty_hdrop() {
        let hdrop = make_hdrop(&[]);
        let paths = unsafe { read_hdrop(hdrop) };
        assert!(paths.is_empty());
    }

    #[test]
    fn sorts_sample_icons_from_largest_to_smallest() {
        let paths = [
            fixture("16.png"),
            fixture("256.png"),
            fixture("64.png"),
            fixture("128.png"),
            fixture("32.png"),
        ];
        let files = collect_files(&paths).unwrap();
        let widths: Vec<u32> = files.iter().map(|file| file.width).collect();
        assert_eq!(widths, [256, 128, 64, 32, 16]);
        for file in &files {
            assert_eq!(file.width, file.height);
            assert_eq!(file.bytes_len, file.png.len() as u64);
        }
    }

    #[test]
    fn accepts_a_single_png() {
        let files = collect_files(&[fixture("64.png")]).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].width, 64);
    }

    #[test]
    fn rejects_more_than_five_files() {
        let dir = TempDir::new();
        let paths: Vec<PathBuf> = (0..6)
            .map(|index| dir.copy("16.png", &format!("p{index}.png")))
            .collect();
        let error = collect_files(&paths).unwrap_err();
        assert_eq!(
            error,
            "Máximo 5 archivos PNG (16, 32, 64, 128 y 256 px)."
        );
    }

    #[test]
    fn rejects_missing_empty_and_non_png_files() {
        let dir = TempDir::new();
        let empty = collect_files(&[]).unwrap_err();
        assert_eq!(empty, "No se recibieron archivos.");

        let missing = dir.0.join("no-existe.png");
        let error = collect_files(&[missing]).unwrap_err();
        assert_eq!(error, "«no-existe.png» no es un archivo.");

        let text = dir.file("notas.txt", b"hola");
        let error = collect_files(&[text]).unwrap_err();
        assert_eq!(error, "notas.txt: solo se aceptan archivos .png.");

        let folder = dir.0.join("carpeta.png");
        fs::create_dir_all(&folder).unwrap();
        let error = collect_files(&[folder]).unwrap_err();
        assert!(error.contains("no es un archivo"), "{error}");
    }

    #[test]
    fn rejects_corrupt_non_square_and_oversized_pngs() {
        let dir = TempDir::new();
        let corrupt = dir.file("roto.png", b"esto no es un png");
        assert_eq!(
            collect_files(&[corrupt]).unwrap_err(),
            "roto.png: PNG inválido."
        );

        let wide = dir.file("ancho.png", &png(64, 32));
        assert_eq!(
            collect_files(&[wide]).unwrap_err(),
            "ancho.png: no es cuadrado (64 × 32 px)."
        );

        let big = dir.file("grande.png", &png(300, 300));
        assert_eq!(
            collect_files(&[big]).unwrap_err(),
            "grande.png: supera 256 px (300 × 300 px)."
        );

        let huge = dir.file("enorme.png", &png(300, 128));
        assert_eq!(
            collect_files(&[huge]).unwrap_err(),
            "enorme.png: no es cuadrado y supera 256 px (300 × 128 px)."
        );
    }

    #[test]
    fn rejects_two_files_with_the_same_width() {
        let dir = TempDir::new();
        let first = dir.copy("32.png", "primero.png");
        let second = dir.file("segundo.png", &png(32, 32));
        let error = collect_files(&[first, second]).unwrap_err();
        assert_eq!(
            error,
            "primero.png y segundo.png miden lo mismo (32 px)."
        );
    }
}
