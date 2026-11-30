//! PGL-RUDesk application mode on Linux X11: the same interface as pgl_app.rs,
//! with windows from the EWMH client list and capture by GetImage of the window area.

use super::video_service::CapturerInfo;
use crate::privacy_mode::INVALID_PRIVACY_MODE_CONN_ID;
use base::message_proto::{AppWindow, AppWindows, DisplayInfo};
use hbb_common::{log, ResultType};
use scrap::{Frame, PixelBuffer, TraitCapturer, TraitPixelBuffer};
use std::{io, sync::Mutex, time::Duration};
use x11rb::{
    connection::Connection,
    protocol::xproto::{Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, Window},
    rust_connection::RustConnection,
};

struct Selected {
    conn_id: i32,
    window: Window,
}

static SELECTED: Mutex<Option<Selected>> = Mutex::new(None);

struct X {
    conn: RustConnection,
    root: Window,
    width: u16,
    height: u16,
}

impl X {
    fn connect() -> ResultType<Self> {
        let (conn, screen) = x11rb::connect(None)?;
        let s = &conn.setup().roots[screen];
        let (root, width, height) = (s.root, s.width_in_pixels, s.height_in_pixels);
        Ok(Self {
            conn,
            root,
            width,
            height,
        })
    }

    fn atom(&self, name: &str) -> ResultType<Atom> {
        Ok(self.conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
    }

    fn windows(&self) -> ResultType<Vec<Window>> {
        let atom = self.atom("_NET_CLIENT_LIST")?;
        let reply = self
            .conn
            .get_property(false, self.root, atom, AtomEnum::WINDOW, 0, u32::MAX)?
            .reply()?;
        Ok(reply.value32().map(|v| v.collect()).unwrap_or_default())
    }

    fn title(&self, window: Window) -> ResultType<String> {
        let utf8 = self.atom("UTF8_STRING")?;
        let net_name = self.atom("_NET_WM_NAME")?;
        let reply = self
            .conn
            .get_property(false, window, net_name, utf8, 0, 1024)?
            .reply()?;
        if !reply.value.is_empty() {
            return Ok(String::from_utf8_lossy(&reply.value).into_owned());
        }
        let reply = self
            .conn
            .get_property(false, window, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 1024)?
            .reply()?;
        Ok(String::from_utf8_lossy(&reply.value).into_owned())
    }

    fn is_normal(&self, window: Window) -> ResultType<bool> {
        let type_atom = self.atom("_NET_WM_WINDOW_TYPE")?;
        let reply = self
            .conn
            .get_property(false, window, type_atom, AtomEnum::ATOM, 0, 32)?
            .reply()?;
        let types: Vec<Atom> = reply.value32().map(|v| v.collect()).unwrap_or_default();
        if types.is_empty() {
            return Ok(true);
        }
        let normal = self.atom("_NET_WM_WINDOW_TYPE_NORMAL")?;
        let dialog = self.atom("_NET_WM_WINDOW_TYPE_DIALOG")?;
        Ok(types.iter().any(|t| *t == normal || *t == dialog))
    }

    /// The window's client area in root coordinates, clipped to the screen.
    fn rect(&self, window: Window) -> ResultType<Option<(i32, i32, usize, usize)>> {
        let attrs = self.conn.get_window_attributes(window)?.reply()?;
        if attrs.map_state != x11rb::protocol::xproto::MapState::VIEWABLE {
            return Ok(None);
        }
        let geo = self.conn.get_geometry(window)?.reply()?;
        let pos = self
            .conn
            .translate_coordinates(window, self.root, 0, 0)?
            .reply()?;
        let x0 = (pos.dst_x as i32).max(0);
        let y0 = (pos.dst_y as i32).max(0);
        let x1 = (pos.dst_x as i32 + geo.width as i32).min(self.width as i32);
        let y1 = (pos.dst_y as i32 + geo.height as i32).min(self.height as i32);
        // Encoders need even dimensions.
        let w = (x1 - x0) & !1;
        let h = (y1 - y0) & !1;
        if w < 2 || h < 2 {
            return Ok(None);
        }
        Ok(Some((x0, y0, w as usize, h as usize)))
    }

    fn activate(&self, window: Window) -> ResultType<()> {
        let active = self.atom("_NET_ACTIVE_WINDOW")?;
        // Source 2: a request from a pager-like tool, which window managers honor.
        let event = ClientMessageEvent::new(32, window, active, [2u32, 0, 0, 0, 0]);
        self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        )?;
        self.conn.flush()?;
        Ok(())
    }
}

pub fn list() -> AppWindows {
    if !crate::platform::linux::is_x11() {
        return AppWindows::default();
    }
    let windows = match list_windows() {
        Ok(windows) => windows,
        Err(e) => {
            log::error!("app mode: failed to list windows: {e}");
            return AppWindows::default();
        }
    };
    let selected = SELECTED
        .lock()
        .unwrap()
        .as_ref()
        .map_or(0, |s| s.window as i64);
    AppWindows {
        supported: true,
        windows,
        selected,
        ..Default::default()
    }
}

fn list_windows() -> ResultType<Vec<AppWindow>> {
    let x = X::connect()?;
    let mut list = Vec::new();
    for window in x.windows()? {
        if !x.is_normal(window).unwrap_or(false) {
            continue;
        }
        if x.rect(window).ok().flatten().is_none() {
            continue;
        }
        let title = x.title(window).unwrap_or_default();
        if title.is_empty() {
            continue;
        }
        list.push(AppWindow {
            id: window as i64,
            title,
            ..Default::default()
        });
    }
    Ok(list)
}

/// `id` 0 returns to the whole desktop. Returns false if the window does not exist.
pub fn select(conn_id: i32, id: i64) -> bool {
    let mut selected = SELECTED.lock().unwrap();
    if id == 0 {
        *selected = None;
        log::info!("app mode off (#{conn_id})");
        return true;
    }
    let window = id as Window;
    let x = match X::connect() {
        Ok(x) => x,
        Err(e) => {
            log::error!("app mode: {e}");
            return false;
        }
    };
    if !matches!(x.rect(window), Ok(Some(_))) {
        return false;
    }
    if let Err(e) = x.activate(window) {
        log::warn!("app mode: failed to activate window: {e}");
    }
    let title = x.title(window).unwrap_or_default();
    *selected = Some(Selected { conn_id, window });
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
/// off when the window is gone or unmapped.
fn current_rect() -> Option<(i32, i32, usize, usize)> {
    let mut selected = SELECTED.lock().unwrap();
    let window = selected.as_ref()?.window;
    let rect = X::connect()
        .and_then(|x| x.rect(window))
        .unwrap_or_else(|e| {
            log::warn!("app mode: {e}");
            None
        });
    if rect.is_none() {
        log::info!("app mode off: window closed or hidden");
        *selected = None;
    }
    rect
}

/// The selected window's rectangle clipped to the display that holds its top-left
/// corner, with that display's index.
fn capture_rect() -> Option<((i32, i32, usize, usize), usize)> {
    let (x, y, w, h) = current_rect()?;
    let displays = scrap::Display::all().ok()?;
    let idx = displays
        .iter()
        .position(|d| {
            let (ox, oy) = d.origin();
            x >= ox && y >= oy && x < ox + d.width() as i32 && y < oy + d.height() as i32
        })
        .unwrap_or(0);
    let d = displays.get(idx)?;
    let (ox, oy) = d.origin();
    let x1 = (x + w as i32).min(ox + d.width() as i32);
    let y1 = (y + h as i32).min(oy + d.height() as i32);
    let (x0, y0) = (x.max(ox), y.max(oy));
    // Encoders need even dimensions.
    let (w, h) = ((x1 - x0) & !1, (y1 - y0) & !1);
    if w < 2 || h < 2 {
        return None;
    }
    Some(((x0, y0, w as usize, h as usize), idx))
}

pub(super) fn capturer(current: usize) -> ResultType<Option<CapturerInfo>> {
    let Some(((x, y, width, height), idx)) = capture_rect() else {
        return Ok(None);
    };
    let mut displays = scrap::Display::all()?;
    let ndisplay = displays.len();
    if idx >= ndisplay {
        return Ok(None);
    }
    let display = displays.remove(idx);
    let (ox, oy) = display.origin();
    let capturer = WindowCapturer {
        inner: scrap::Capturer::new(display)?,
        offset: ((x - ox) as usize, (y - oy) as usize),
        size: (width, height),
        data: Vec::new(),
    };
    log::info!("app mode capture: {width}x{height} at ({x}, {y}) on display {idx}");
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
    let ((x, y, width, height), _) = capture_rect()?;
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

/// Crops the window out of the regular (MIT-SHM) display capture, which is much
/// faster than GetImage and reports unchanged frames as WouldBlock.
struct WindowCapturer {
    inner: scrap::Capturer,
    offset: (usize, usize),
    size: (usize, usize),
    data: Vec<u8>,
}

impl TraitCapturer for WindowCapturer {
    fn frame<'a>(&'a mut self, timeout: Duration) -> io::Result<Frame<'a>> {
        let Self {
            inner,
            offset: (dx, dy),
            size: (w, h),
            data,
        } = self;
        let (dx, dy, w, h) = (*dx, *dy, *w, *h);
        let pixfmt = match inner.frame(timeout)? {
            Frame::PixelBuffer(pb) => {
                let stride = pb.stride().first().copied().unwrap_or(pb.width() * 4);
                let src = pb.data();
                let row = w * 4;
                if (dy + h - 1) * stride + (dx * 4) + row > src.len() {
                    return Err(io::Error::new(
                        io::ErrorKind::Other,
                        "window is outside the captured display",
                    ));
                }
                data.resize(row * h, 0);
                for (i, dst) in data.chunks_exact_mut(row).enumerate() {
                    let s = (dy + i) * stride + dx * 4;
                    dst.copy_from_slice(&src[s..s + row]);
                }
                pb.pixfmt()
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::Other,
                    "unexpected texture frame",
                ))
            }
        };
        Ok(Frame::PixelBuffer(PixelBuffer::new(data, pixfmt, w, h)))
    }

    #[cfg(feature = "vram")]
    fn device(&self) -> scrap::AdapterDevice {
        scrap::AdapterDevice::default()
    }

    #[cfg(feature = "vram")]
    fn set_output_texture(&mut self, _texture: bool) {}
}
