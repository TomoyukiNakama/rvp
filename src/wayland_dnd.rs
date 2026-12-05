//! File drag-and-drop on Wayland.
//!
//! winit 0.30 implements drag-and-drop only for X11. On Wayland we join
//! winit's connection (the same approach smithay-clipboard uses for the
//! clipboard), create our own `wl_data_device` on a private event queue, and
//! dispatch it on a background thread. Dropped `text/uri-list` payloads are
//! turned into paths and sent to the app.
//!
//! Dragging a playlist row out of the window ([`start_drag_out`]) makes rvp a drag
//! source: a `wl_data_source` offering `text/uri-list` (+ the plain path), started with
//! the serial of the pointer press that began the drag (tracked by our own
//! `wl_pointer`, which receives the same events as winit's).
//!
//! The same connection is used for a stall diagnostic ([`kick_surface`]): the watchdog
//! commits the window's surface with a frame callback of our own and the answer is
//! logged. (On GNOME 50 + NVIDIA the compositor was seen withholding all frame
//! callbacks for hours; the fix is the patched winit in third_party/.)

use std::ffi::{OsString, c_void};
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use anyhow::Context as _;
use crossbeam_channel::Sender;
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_data_source::{self, WlDataSource};
use wayland_client::protocol::wl_pointer::{self, WlPointer};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};

const URI_LIST: &str = "text/uri-list";
const TEXT_PLAIN: &str = "text/plain;charset=utf-8";

pub enum DndEvent {
    /// A drag carrying files entered (`true`) or left (`false`) the window.
    Hover(bool),
    Drop(Vec<PathBuf>),
}

struct State {
    tx: Sender<DndEvent>,
    repaint: egui::Context,
    /// Offer of the drag currently over our surface.
    current: Option<WlDataOffer>,
}

impl State {
    fn send(&self, ev: DndEvent) {
        let _ = self.tx.send(ev);
        self.repaint.request_repaint();
    }
}

#[derive(Default)]
struct OfferMimes(Mutex<Vec<String>>);

/// Shared with the UI and watchdog threads (proxies are thread-safe).
struct Shared {
    conn: Connection,
    qh: QueueHandle<State>,
    manager: WlDataDeviceManager,
    device: WlDataDevice,
    /// The main window's surface (stall recovery, drag origin).
    surface: Option<WlSurface>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();
/// Serial of the last pointer button press (needed to start a drag).
static PRESS_SERIAL: AtomicU32 = AtomicU32::new(0);
static PRESSED: AtomicBool = AtomicBool::new(false);
/// Our own drag is in progress: don't accept it as a drop onto ourselves.
static DRAGGING_OUT: AtomicBool = AtomicBool::new(false);

/// Starts a system drag of `paths` (Wayland only, while the pointer button is still
/// held). Returns `false` if not possible; the caller then keeps its own drag.
pub fn start_drag_out(paths: &[PathBuf]) -> bool {
    let Some(sh) = SHARED.get() else { return false };
    let Some(surface) = &sh.surface else { return false };
    if !PRESSED.load(Ordering::Relaxed) || paths.is_empty() {
        return false;
    }
    let uris: String = paths.iter().map(|p| crate::reveal::file_uri(p) + "\r\n").collect();
    let plain = paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n");
    let source = sh.manager.create_data_source(&sh.qh, SourceData { uris, plain });
    source.offer(URI_LIST.into());
    source.offer(TEXT_PLAIN.into());
    if sh.manager.version() >= 3 {
        source.set_actions(DndAction::Copy);
    }
    DRAGGING_OUT.store(true, Ordering::Relaxed);
    sh.device.start_drag(Some(&source), surface, None, PRESS_SERIAL.load(Ordering::Relaxed));
    if let Err(e) = sh.conn.flush() {
        log::warn!("wayland: starting the drag failed: {e}");
        DRAGGING_OUT.store(false, Ordering::Relaxed);
        return false;
    }
    log::debug!("dnd: drag out started ({} file(s))", paths.len());
    true
}

/// What our drag source hands out.
struct SourceData {
    uris: String,
    plain: String,
}
/// Recovery frame callbacks sent / answered.
static KICKS_SENT: AtomicU32 = AtomicU32::new(0);
static KICKS_DONE: AtomicU32 = AtomicU32::new(0);

/// Stall recovery: commits the window surface with a frame callback of our own.
/// Returns `false` when not on Wayland. The answer (if any) is logged.
pub fn kick_surface() -> bool {
    let Some(k) = SHARED.get() else { return false };
    let Some(surface) = &k.surface else { return false };
    let n = KICKS_SENT.fetch_add(1, Ordering::Relaxed) + 1;
    surface.frame(&k.qh, n);
    surface.commit();
    if let Err(e) = k.conn.flush() {
        log::warn!("wayland: flushing the recovery commit failed: {e}");
    }
    true
}

/// Starts listening for drops. `display` is winit's `wl_display`, `surface` the main
/// window's `wl_surface` (for [`kick_surface`]).
///
/// # Safety
/// `display` must be a valid `wl_display` and `surface` a valid `wl_surface` of it, both
/// outliving the process' use of this module (true for the main window).
pub unsafe fn start(
    display: NonNull<c_void>,
    surface: Option<NonNull<c_void>>,
    tx: Sender<DndEvent>,
    repaint: egui::Context,
) -> anyhow::Result<()> {
    // SAFETY: guaranteed by the caller.
    let backend = unsafe { Backend::from_foreign_display(display.as_ptr().cast()) };
    let conn = Connection::from_backend(backend);
    let (globals, mut queue) = registry_queue_init::<State>(&conn).context("wayland registry")?;
    let qh = queue.handle();
    let surface = surface.and_then(|ptr| {
        // SAFETY: guaranteed by the caller.
        unsafe { ObjectId::from_ptr(WlSurface::interface(), ptr.as_ptr().cast()) }
            .ok()
            .and_then(|id| WlSurface::from_id(&conn, id).ok())
    });
    if surface.is_none() {
        log::warn!("wayland: window surface not usable; no stall recovery or drag out");
    }
    let manager: WlDataDeviceManager = globals.bind(&qh, 1..=3, ()).context("wl_data_device_manager")?;
    let seat: WlSeat = globals.bind(&qh, 1..=1, ()).context("wl_seat")?;
    let device = manager.get_data_device(&seat, &qh, ());
    let pointer = seat.get_pointer(&qh, ());
    let _ = SHARED.set(Shared { conn: conn.clone(), qh: qh.clone(), manager: manager.clone(), device: device.clone(), surface });

    let mut state = State { tx, repaint, current: None };
    std::thread::Builder::new().name("rvp-dnd".into()).spawn(move || {
        crate::diag::register_thread("rvp-dnd");
        // Keep the protocol objects alive for the lifetime of the thread.
        let _keep = (manager, seat, device, pointer);
        loop {
            if let Err(e) = queue.blocking_dispatch(&mut state) {
                log::warn!("wayland dnd: dispatch failed: {e}");
                break;
            }
        }
    })?;
    log::info!("wayland drag-and-drop enabled");
    Ok(())
}

/// Parses a `text/uri-list` payload into local paths.
fn parse_uri_list(list: &str) -> Vec<PathBuf> {
    list.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.strip_prefix("file://"))
        // `file://host/path` → `/path` (host is normally empty or localhost).
        .map(|rest| &rest[rest.find('/').unwrap_or(0)..])
        .map(|p| PathBuf::from(OsString::from_vec(percent_decode(p))))
        .collect()
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

fn has_uri_list(offer: &WlDataOffer) -> bool {
    offer
        .data::<OfferMimes>()
        .is_some_and(|m| m.0.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|t| t == URI_LIST))
}

fn read_offer(offer: &WlDataOffer, conn: &Connection) -> std::io::Result<String> {
    let (mut reader, writer) = std::io::pipe()?;
    offer.receive(URI_LIST.into(), writer.as_fd());
    drop(writer); // the source writes into its own copy of the fd
    conn.flush().map_err(std::io::Error::other)?;
    let mut text = String::new();
    reader.read_to_string(&mut text)?;
    Ok(text)
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        state: &mut Self,
        _device: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::Enter { serial, id, .. } => {
                if let Some(old) = state.current.take() {
                    old.destroy();
                }
                let Some(offer) = id else {
                    log::debug!("dnd: enter without offer");
                    return;
                };
                log::debug!(
                    "dnd: enter (offer v{}, types {:?})",
                    offer.version(),
                    offer.data::<OfferMimes>().map(|m| m.0.lock().unwrap_or_else(|e| e.into_inner()).clone())
                );
                if DRAGGING_OUT.load(Ordering::Relaxed) {
                    // Our own drag passing over the window: not a drop target.
                    offer.accept(serial, None);
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::empty(), DndAction::empty());
                    }
                } else if has_uri_list(&offer) {
                    offer.accept(serial, Some(URI_LIST.into()));
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::Copy, DndAction::Copy);
                    }
                    state.send(DndEvent::Hover(true));
                } else {
                    offer.accept(serial, None);
                }
                state.current = Some(offer);
            }
            wl_data_device::Event::Leave => {
                log::debug!("dnd: leave");
                if let Some(offer) = state.current.take() {
                    offer.destroy();
                }
                state.send(DndEvent::Hover(false));
            }
            wl_data_device::Event::Drop => {
                let Some(offer) = state.current.take() else {
                    log::debug!("dnd: drop without offer");
                    return;
                };
                log::debug!("dnd: drop, reading {URI_LIST}");
                state.send(DndEvent::Hover(false));
                if DRAGGING_OUT.load(Ordering::Relaxed) {
                    log::debug!("dnd: ignoring a drop of our own drag");
                } else if has_uri_list(&offer) {
                    match read_offer(&offer, conn) {
                        Ok(text) => {
                            log::debug!("dnd: read {} bytes", text.len());
                            let paths = parse_uri_list(&text);
                            if !paths.is_empty() {
                                state.send(DndEvent::Drop(paths));
                            }
                        }
                        Err(e) => log::warn!("wayland dnd: reading drop failed: {e}"),
                    }
                    if offer.version() >= 3 {
                        offer.finish();
                    }
                }
                offer.destroy();
                log::debug!("dnd: drop done");
            }
            wl_data_device::Event::Selection { id: Some(offer) } => {
                // Clipboard offers to *our* device are unused (egui has its own).
                offer.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, OfferMimes::default()),
    ]);
}

impl Dispatch<WlDataOffer, OfferMimes> for State {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        mimes: &OfferMimes,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            mimes.0.lock().unwrap_or_else(|e| e.into_inner()).push(mime_type);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlCallback, u32> for State {
    fn event(state: &mut Self, _: &WlCallback, event: wl_callback::Event, n: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let wl_callback::Event::Done { .. } = event {
            KICKS_DONE.fetch_add(1, Ordering::Relaxed);
            log::warn!("wayland: compositor answered recovery frame callback #{n}");
            state.repaint.request_repaint();
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(_: &mut Self, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_pointer::Event::Button { serial, state, .. } = event {
            let pressed = matches!(state, wayland_client::WEnum::Value(wl_pointer::ButtonState::Pressed));
            if pressed {
                PRESS_SERIAL.store(serial, Ordering::Relaxed);
            }
            PRESSED.store(pressed, Ordering::Relaxed);
        }
    }
}

impl Dispatch<WlDataSource, SourceData> for State {
    fn event(
        _: &mut Self,
        source: &WlDataSource,
        event: wl_data_source::Event,
        data: &SourceData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                let body = if mime_type == URI_LIST { &data.uris } else { &data.plain };
                if let Err(e) = std::fs::File::from(fd).write_all(body.as_bytes()) {
                    log::warn!("dnd: sending {mime_type} failed: {e}");
                }
                log::debug!("dnd: drag out sent {mime_type}");
            }
            wl_data_source::Event::Cancelled => {
                log::debug!("dnd: drag out cancelled");
                DRAGGING_OUT.store(false, Ordering::Relaxed);
                source.destroy();
            }
            wl_data_source::Event::DndFinished => {
                log::debug!("dnd: drag out finished");
                DRAGGING_OUT.store(false, Ordering::Relaxed);
                source.destroy();
            }
            wl_data_source::Event::DndDropPerformed => {
                // v3+: the target has the data or will ask for it; `DndFinished` follows.
                DRAGGING_OUT.store(false, Ordering::Relaxed);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(_: &mut Self, _: &WlSeat, _: wayland_client::protocol::wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlDataDeviceManager,
        _: wayland_client::protocol::wl_data_device_manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_list_parsing() {
        let list = "# comment\r\nfile:///home/me/My%20Videos/%E5%8B%95%E7%94%BB.mkv\r\nfile://localhost/tmp/a.mp4\r\nhttps://example.com/x.mp4\r\n";
        assert_eq!(
            parse_uri_list(list),
            vec![PathBuf::from("/home/me/My Videos/動画.mkv"), PathBuf::from("/tmp/a.mp4")]
        );
    }
}
