//! The functions of PDFium, the PDF engine of Chrome, which comes with Velora in a DLL of its own.
//!
//! It is opened by hand, and not by the loader, so that pictures can be seen even if it is missing.

#![allow(non_snake_case)]

use std::ffi::{c_char, c_void};
use std::path::PathBuf;
use std::sync::OnceLock;
use velora_core::{log, process};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::*;
use windows::core::{HSTRING, PCSTR};

const LIBRARY: &str = "velora-pdfium.dll";

/// Any of its objects.
pub type H = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
}

/// Two points of the top and two of the bottom, from left to right.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Quad {
    pub points: [Spot; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Matrix {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

#[repr(C)]
struct Setup {
    version: i32,
    fonts: *const *const c_char,
    isolate: H,
    slot: u32,
    platform: H,
    renderer: i32,
}

/// Asked now and then while a page is drawn, to leave it half way.
#[repr(C)]
pub struct Pause {
    pub version: i32,
    pub stop: unsafe extern "C" fn(*mut Pause) -> i32,
    pub user: *mut c_void,
}

#[repr(C)]
pub struct Writer {
    pub version: i32,
    pub write: unsafe extern "C" fn(*mut Writer, *const u8, u32) -> i32,
    pub data: Vec<u8>,
}

#[repr(C)]
pub struct Reader {
    pub length: u32,
    pub read: unsafe extern "C" fn(*mut c_void, u32, *mut u8, u32) -> i32,
    pub param: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Moment(pub [u16; 8]);

/// What forms ask for. After what is used here come others that only some builds read.
#[repr(C)]
pub struct FormHost {
    pub version: i32,
    pub release: usize,
    pub invalidate: unsafe extern "C" fn(*mut FormHost, H, f64, f64, f64, f64),
    pub selected: usize,
    pub cursor: unsafe extern "C" fn(*mut FormHost, i32),
    pub timer: unsafe extern "C" fn(*mut FormHost, i32, unsafe extern "C" fn(i32)) -> i32,
    pub end_timer: unsafe extern "C" fn(*mut FormHost, i32),
    pub now: unsafe extern "C" fn(*mut FormHost) -> Moment,
    pub changed: unsafe extern "C" fn(*mut FormHost),
    pub page: unsafe extern "C" fn(*mut FormHost, H, i32) -> H,
    pub current_page: unsafe extern "C" fn(*mut FormHost, H) -> H,
    pub rotation: unsafe extern "C" fn(*mut FormHost, H) -> i32,
    pub named_action: unsafe extern "C" fn(*mut FormHost, *const c_char),
    pub focus: usize,
    pub web: usize,
    pub go_to: usize,
    pub script: usize,
    pub rest: [usize; 24],
}

macro_rules! functions {
    ($($name:ident($($kind:ty),*) $(-> $result:ty)?;)*) => {
        pub struct Api { $(pub $name: unsafe extern "C" fn($($kind),*) $(-> $result)?,)* }

        impl Api {
            unsafe fn find(library: HMODULE) -> Option<Self> {
                unsafe {
                    Some(Self { $($name: {
                        let name = concat!(stringify!($name), "\0");
                        let Some(found) = GetProcAddress(library, PCSTR(name.as_ptr())) else {
                            log!("{LIBRARY} has no {}", stringify!($name));
                            return None;
                        };
                        std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn($($kind),*) $(-> $result)?>(found)
                    },)* })
                }
            }
        }
    };
}

functions! {
    FPDF_InitLibraryWithConfig(*const c_void);
    FPDF_GetLastError() -> u32;
    FPDF_LoadMemDocument64(*const u8, usize, *const c_char) -> H;
    FPDF_CreateNewDocument() -> H;
    FPDF_CloseDocument(H);
    FPDF_GetPageCount(H) -> i32;
    FPDF_GetDocPermissions(H) -> u32;
    FPDF_GetSecurityHandlerRevision(H) -> i32;
    FPDF_GetSignatureCount(H) -> i32;
    FPDF_GetFileVersion(H, *mut i32) -> i32;
    FPDF_GetMetaText(H, *const c_char, *mut u16, u32) -> u32;
    FPDF_GetPageLabel(H, i32, *mut u16, u32) -> u32;
    FPDF_GetPageSizeByIndexF(H, i32, *mut Size) -> i32;
    FPDF_SaveAsCopy(H, *mut Writer, u32) -> i32;

    FPDF_LoadPage(H, i32) -> H;
    FPDF_ClosePage(H);
    FPDF_GetPageWidthF(H) -> f32;
    FPDF_GetPageHeightF(H) -> f32;
    FPDF_PageToDevice(H, i32, i32, i32, i32, i32, f64, f64, *mut i32, *mut i32) -> i32;
    FPDFBitmap_CreateEx(i32, i32, i32, *mut u8, i32) -> H;
    FPDFBitmap_Destroy(H);
    FPDF_RenderPageBitmap_Start(H, H, i32, i32, i32, i32, i32, i32, *mut Pause) -> i32;
    FPDF_RenderPage_Close(H);

    FPDFText_LoadPage(H) -> H;
    FPDFText_ClosePage(H);
    FPDFText_CountChars(H) -> i32;
    FPDFText_GetUnicode(H, i32) -> u32;
    FPDFText_GetLooseCharBox(H, i32, *mut Area) -> i32;

    FPDFLink_Enumerate(H, *mut i32, *mut H) -> i32;
    FPDFLink_GetAnnotRect(H, *mut Area) -> i32;
    FPDFLink_GetDest(H, H) -> H;
    FPDFLink_GetAction(H) -> H;
    FPDFLink_LoadWebLinks(H) -> H;
    FPDFLink_CountWebLinks(H) -> i32;
    FPDFLink_GetURL(H, i32, *mut u16, i32) -> i32;
    FPDFLink_CountRects(H, i32) -> i32;
    FPDFLink_GetRect(H, i32, i32, *mut f64, *mut f64, *mut f64, *mut f64) -> i32;
    FPDFLink_CloseWebLinks(H);
    FPDFAction_GetType(H) -> u32;
    FPDFAction_GetDest(H, H) -> H;
    FPDFAction_GetURIPath(H, H, *mut u8, u32) -> u32;
    FPDFDest_GetDestPageIndex(H, H) -> i32;
    FPDFDest_GetLocationInPage(H, *mut i32, *mut i32, *mut i32, *mut f32, *mut f32, *mut f32) -> i32;
    FPDFBookmark_GetFirstChild(H, H) -> H;
    FPDFBookmark_GetNextSibling(H, H) -> H;
    FPDFBookmark_GetTitle(H, *mut u16, u32) -> u32;
    FPDFBookmark_GetDest(H, H) -> H;
    FPDFBookmark_GetAction(H) -> H;

    FPDFPage_GetAnnotCount(H) -> i32;
    FPDFPage_GetAnnot(H, i32) -> H;
    FPDFPage_CloseAnnot(H);
    FPDFPage_RemoveAnnot(H, i32) -> i32;
    FPDFPage_CreateAnnot(H, i32) -> H;
    FPDFAnnot_GetSubtype(H) -> i32;
    FPDFAnnot_GetRect(H, *mut Area) -> i32;
    FPDFAnnot_SetRect(H, *const Area) -> i32;
    FPDFAnnot_GetColor(H, i32, *mut u32, *mut u32, *mut u32, *mut u32) -> i32;
    FPDFAnnot_SetColor(H, i32, u32, u32, u32, u32) -> i32;
    FPDFAnnot_SetStringValue(H, *const c_char, *const u16) -> i32;
    FPDFAnnot_GetStringValue(H, *const c_char, *mut u16, u32) -> u32;
    FPDFAnnot_HasKey(H, *const c_char) -> i32;
    FPDFAnnot_GetFlags(H) -> i32;
    FPDFAnnot_SetFlags(H, i32) -> i32;
    FPDFAnnot_SetAP(H, i32, *const u16) -> i32;
    FPDFAnnot_CountAttachmentPoints(H) -> usize;
    FPDFAnnot_GetAttachmentPoints(H, usize, *mut Quad) -> i32;
    FPDFAnnot_AppendAttachmentPoints(H, *const Quad) -> i32;
    FPDFAnnot_AddInkStroke(H, *const Spot, usize) -> i32;
    FPDFAnnot_SetBorder(H, f32, f32, f32) -> i32;
    FPDFAnnot_AppendObject(H, H) -> i32;

    FPDFPage_New(H, i32, f64, f64) -> H;
    FPDFPage_Delete(H, i32);
    FPDF_MovePages(H, *const i32, u32, i32) -> i32;
    FPDF_ImportPagesByIndex(H, H, *const i32, u32, i32) -> i32;
    FPDFPage_GetRotation(H) -> i32;
    FPDFPage_SetRotation(H, i32);
    FPDFPage_SetCropBox(H, f32, f32, f32, f32);
    FPDFPage_InsertObject(H, H) -> i32;
    FPDFPage_GenerateContent(H) -> i32;
    FPDFPageObj_NewImageObj(H) -> H;
    FPDFImageObj_SetBitmap(*mut H, i32, H, H) -> i32;
    FPDFImageObj_LoadJpegFileInline(*mut H, i32, H, *mut Reader) -> i32;
    FPDFPageObj_Destroy(H);
    FPDFPageObj_SetMatrix(H, *const Matrix) -> i32;
    FPDFPageObj_CreateNewPath(f32, f32) -> H;
    FPDFPath_MoveTo(H, f32, f32) -> i32;
    FPDFPath_LineTo(H, f32, f32) -> i32;
    FPDFPath_BezierTo(H, f32, f32, f32, f32, f32, f32) -> i32;
    FPDFPath_Close(H) -> i32;
    FPDFPath_SetDrawMode(H, i32, i32) -> i32;
    FPDFPageObj_SetStrokeColor(H, u32, u32, u32, u32) -> i32;
    FPDFPageObj_SetFillColor(H, u32, u32, u32, u32) -> i32;
    FPDFPageObj_SetStrokeWidth(H, f32) -> i32;
    FPDFPageObj_SetLineJoin(H, i32) -> i32;
    FPDFPageObj_SetLineCap(H, i32) -> i32;
    FPDFPageObj_SetDashArray(H, *const f32, usize, f32) -> i32;
    FPDFText_LoadFont(H, *const u8, u32, i32, i32) -> H;
    FPDFFont_Close(H);
    FPDFPageObj_CreateTextObj(H, H, f32) -> H;
    FPDFText_SetText(H, *const u16) -> i32;

    FPDFDOC_InitFormFillEnvironment(H, *mut FormHost) -> H;
    FPDFDOC_ExitFormFillEnvironment(H);
    FORM_OnAfterLoadPage(H, H);
    FORM_OnBeforeClosePage(H, H);
    FORM_OnMouseMove(H, H, i32, f64, f64) -> i32;
    FORM_OnLButtonDown(H, H, i32, f64, f64) -> i32;
    FORM_OnLButtonUp(H, H, i32, f64, f64) -> i32;
    FORM_OnLButtonDoubleClick(H, H, i32, f64, f64) -> i32;
    FORM_OnKeyDown(H, H, i32, i32) -> i32;
    FORM_OnChar(H, H, i32, i32) -> i32;
    FORM_GetSelectedText(H, H, *mut u16, u32) -> u32;
    FORM_ReplaceSelection(H, H, *const u16);
    FORM_SelectAllText(H, H) -> i32;
    FORM_ForceToKillFocus(H) -> i32;
    FPDF_SetFormFieldHighlightColor(H, i32, u32);
    FPDF_SetFormFieldHighlightAlpha(H, u8);
    FPDF_FFLDraw(H, H, H, i32, i32, i32, i32, i32, i32);
}

fn library() -> Option<PathBuf> {
    if cfg!(test) {
        // Tests run from a folder of their own.
        return Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("pdfium").join(LIBRARY));
    }
    process::component(LIBRARY)
}

/// The engine, unless it is missing. It works for one thread at a time: all its work is done on the one that asked first.
pub fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    let load = || unsafe {
        let Some(path) = library() else {
            log!("{LIBRARY} is missing");
            return None;
        };
        // Only from there, and what it needs only from Windows.
        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
        let library = LoadLibraryExW(&HSTRING::from(path.as_path()), None, flags).inspect_err(|e| log!("{LIBRARY}: {e}")).ok()?;
        let api = Api::find(library)?;
        let setup = Setup { version: 2, fonts: std::ptr::null(), isolate: std::ptr::null_mut(), slot: 0, platform: std::ptr::null_mut(), renderer: 0 };
        (api.FPDF_InitLibraryWithConfig)((&raw const setup).cast());
        Some(api)
    };
    API.get_or_init(load).as_ref()
}

/// Reads a text of two bytes per letter, which says how much room it takes, in bytes and with the zero at its end.
pub fn text(read: impl Fn(*mut u16, u32) -> u32) -> String {
    let bytes = read(std::ptr::null_mut(), 0);
    if bytes < 4 {
        return String::new();
    }
    let mut buffer = vec![0u16; bytes as usize / 2 + 1];
    read(buffer.as_mut_ptr(), bytes);
    String::from_utf16_lossy(&buffer).trim_end_matches('\0').to_owned()
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
