//! PGL-RUDesk application mode: the video service captures one window instead of
//! the whole monitor, and the controller sees the window's rectangle as the display.

use super::video_service::CapturerInfo;
use crate::privacy_mode::INVALID_PRIVACY_MODE_CONN_ID;
use base::message_proto::{AppWindow, AppWindows, DisplayInfo};
use hbb_common::{anyhow::anyhow, log, ResultType};
use scrap::{Frame, PixelBuffer, Pixfmt, TraitCapturer};
use std::{
    io,
    mem::{size_of, zeroed},
    ptr::null_mut,
    sync::Mutex,
    time::Duration,
};
use winapi::{
    shared::{
        minwindef::{BOOL, LPARAM, TRUE},
        windef::{HBITMAP, HDC, HWND, RECT},
        winerror::S_OK,
    },
    um::{
        dwmapi::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS},
        wingdi::{
            BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits,
            SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
            HGDI_ERROR, SRCCOPY,
        },
        winuser::{
            EnumWindows, GetDC, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
            GetWindowTextW, IsIconic, IsWindow, IsWindowVisible, ReleaseDC, SetForegroundWindow,
            ShowWindow, GWL_EXSTYLE, GW_OWNER, SW_RESTORE, WS_EX_TOOLWINDOW,
        },
    },
};

struct Selected {
    conn_id: i32,
    hwnd: isize,
}

static SELECTED: Mutex<Option<Selected>> = Mutex::new(None);

pub fn list() -> AppWindows {
    let mut windows: Vec<AppWindow> = Vec::new();
    unsafe {
        EnumWindows(
            Some(enum_window),
            &mut windows as *mut Vec<AppWindow> as LPARAM,
        );
    }
    let selected = SELECTED
        .lock()
        .unwrap()
        .as_ref()
        .map_or(0, |s| s.hwnd as i64);
    AppWindows {
        supported: true,
        windows,
        selected,
        ..Default::default()
    }
}

unsafe extern "system" fn enum_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let windows = &mut *(lparam as *mut Vec<AppWindow>);
    if IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() {
        return TRUE;
    }
    if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 || is_cloaked(hwnd) {
        return TRUE;
    }
    let title = window_title(hwnd);
    if title.is_empty() || title == "Program Manager" {
        return TRUE;
    }
    windows.push(AppWindow {
        id: hwnd as i64,
        title,
        ..Default::default()
    });
    TRUE
}

unsafe fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as _,
        size_of::<u32>() as _,
    ) == S_OK
        && cloaked != 0
}

unsafe fn window_title(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as _);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// `id` 0 returns to the whole desktop. Returns false if the window does not exist.
pub fn select(conn_id: i32, id: i64) -> bool {
    let mut selected = SELECTED.lock().unwrap();
    if id == 0 {
        *selected = None;
        log::info!("app mode off (#{conn_id})");
        return true;
    }
    let hwnd = id as isize as HWND;
    unsafe {
        if IsWindow(hwnd) == 0 {
            return false;
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
    *selected = Some(Selected {
        conn_id,
        hwnd: id as isize,
    });
    let title = unsafe { window_title(hwnd) };
    log::info!("app mode on (#{conn_id}): {title:?}");
    true
}

pub fn on_conn_closed(conn_id: i32) {
    let mut selected = SELECTED.lock().unwrap();
    if selected.as_ref().map_or(false, |s| s.conn_id == conn_id) {
        *selected = None;
        log::info!("app mode off: connection #{conn_id} closed");
    }
}

/// The selected window's rectangle, or None when app mode is off. Turns app mode
/// off when the window is gone.
fn current_rect() -> Option<(i32, i32, usize, usize)> {
    let mut selected = SELECTED.lock().unwrap();
    let hwnd = selected.as_ref()?.hwnd as HWND;
    let rect = unsafe { window_rect(hwnd) };
    if rect.is_none() {
        log::info!("app mode off: window closed or hidden");
        *selected = None;
    }
    rect
}

unsafe fn window_rect(hwnd: HWND) -> Option<(i32, i32, usize, usize)> {
    if IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 {
        return None;
    }
    if IsIconic(hwnd) != 0 {
        ShowWindow(hwnd, SW_RESTORE);
    }
    let mut r: RECT = zeroed();
    // Unlike GetWindowRect, the extended frame bounds leave out the invisible resize borders.
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        &mut r as *mut RECT as _,
        size_of::<RECT>() as _,
    ) != S_OK
        && GetWindowRect(hwnd, &mut r) == 0
    {
        return None;
    }
    // Encoders need even dimensions.
    let w = (r.right - r.left) & !1;
    let h = (r.bottom - r.top) & !1;
    if w < 2 || h < 2 {
        return None;
    }
    Some((r.left, r.top, w as usize, h as usize))
}

pub(super) fn capturer(current: usize) -> ResultType<Option<CapturerInfo>> {
    let Some((x, y, width, height)) = current_rect() else {
        return Ok(None);
    };
    let ndisplay = scrap::Display::all()?.len();
    let capturer = WindowCapturer::new(x, y, width, height)?;
    log::info!("app mode capture: {width}x{height} at ({x}, {y})");
    Ok(Some(CapturerInfo {
        origin: (x, y),
        width,
        height,
        ndisplay,
        current,
        privacy_mode_id: INVALID_PRIVACY_MODE_CONN_ID,
        _capturer_privacy_mode_id: INVALID_PRIVACY_MODE_CONN_ID,
        capturer: Box::new(capturer),
    }))
}

/// None when app mode is off. Otherwise Some(None) while the window still matches
/// the capture, or Some(display) to switch the controller to the window's new rectangle.
pub(super) fn check_changed(display_idx: usize, cap: &CapturerInfo) -> Option<Option<DisplayInfo>> {
    let (x, y, width, height) = current_rect()?;
    if (x, y, width, height) == (cap.origin.0, cap.origin.1, cap.width, cap.height) {
        return Some(None);
    }
    let mut display = super::display_service::get_display_info(display_idx).unwrap_or_default();
    display.x = x;
    display.y = y;
    display.width = width as _;
    display.height = height as _;
    // An empty name keeps the controller from offering monitor resolutions for the window.
    display.name = String::new();
    Some(Some(display))
}

struct WindowCapturer {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    screen_dc: HDC,
    dc: HDC,
    bmp: HBITMAP,
    data: Vec<u8>,
}

impl WindowCapturer {
    fn new(x: i32, y: i32, width: usize, height: usize) -> ResultType<Self> {
        let (width, height) = (width as i32, height as i32);
        unsafe {
            let screen_dc = GetDC(null_mut());
            if screen_dc.is_null() {
                return Err(anyhow!("GetDC failed"));
            }
            let dc = CreateCompatibleDC(screen_dc);
            if dc.is_null() {
                ReleaseDC(null_mut(), screen_dc);
                return Err(anyhow!("CreateCompatibleDC failed"));
            }
            let bmp = CreateCompatibleBitmap(screen_dc, width, height);
            if bmp.is_null() {
                DeleteDC(dc);
                ReleaseDC(null_mut(), screen_dc);
                return Err(anyhow!("CreateCompatibleBitmap failed"));
            }
            let old = SelectObject(dc, bmp as _);
            if old.is_null() || old == HGDI_ERROR {
                DeleteObject(bmp as _);
                DeleteDC(dc);
                ReleaseDC(null_mut(), screen_dc);
                return Err(anyhow!("SelectObject failed"));
            }
            Ok(Self {
                x,
                y,
                width,
                height,
                screen_dc,
                dc,
                bmp,
                data: Vec::new(),
            })
        }
    }
}

impl TraitCapturer for WindowCapturer {
    fn frame<'a>(&'a mut self, _timeout: Duration) -> io::Result<Frame<'a>> {
        let size = (self.width * self.height * 4) as usize;
        self.data.resize(size, 0);
        unsafe {
            if BitBlt(
                self.dc,
                0,
                0,
                self.width,
                self.height,
                self.screen_dc,
                self.x,
                self.y,
                SRCCOPY | CAPTUREBLT,
            ) == 0
            {
                return Err(io::Error::new(io::ErrorKind::Other, "BitBlt failed"));
            }
            let mut bmi: BITMAPINFO = zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as _,
                biWidth: self.width,
                // Negative height: rows top-down, as the encoders expect.
                biHeight: -self.height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: size as _,
                ..zeroed()
            };
            if GetDIBits(
                self.dc,
                self.bmp,
                0,
                self.height as _,
                self.data.as_mut_ptr() as _,
                &mut bmi,
                DIB_RGB_COLORS,
            ) == 0
            {
                return Err(io::Error::new(io::ErrorKind::Other, "GetDIBits failed"));
            }
        }
        Ok(Frame::PixelBuffer(PixelBuffer::new(
            &self.data,
            Pixfmt::BGRA,
            self.width as _,
            self.height as _,
        )))
    }

    fn is_gdi(&self) -> bool {
        true
    }

    fn set_gdi(&mut self) -> bool {
        true
    }

    #[cfg(feature = "vram")]
    fn device(&self) -> scrap::AdapterDevice {
        scrap::AdapterDevice::default()
    }

    #[cfg(feature = "vram")]
    fn set_output_texture(&mut self, _texture: bool) {}
}

impl Drop for WindowCapturer {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.bmp as _);
            DeleteDC(self.dc);
            ReleaseDC(null_mut(), self.screen_dc);
        }
    }
}
