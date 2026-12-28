//! Shows WebKit's DMA-BUF frames on GPUI's native Wayland subsurfaces.
//!
//! Each tab owns one `wl_surface` that GPUI places over the page area. The
//! presenter imports every WebKit buffer once as a `wl_buffer`
//! (`zwp_linux_dmabuf_v1`), attaches it and commits. The compositor's frame
//! callback tells WebKit the frame was shown (`wpe_view_buffer_rendered`) and
//! `wl_buffer.release` hands the buffer back (`wpe_view_buffer_released`).
//!
//! Requests go out from the WebKit thread on GPUI's `wl_display`. Their
//! events arrive on a queue of ours, read by a dedicated thread that forwards
//! them to the WebKit thread. Everything else here runs on the WebKit thread.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::os::fd::BorrowedFd;
use std::rc::Rc;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedSender;
use glib::prelude::Cast as _;
use wayland_client::backend::{Backend, ObjectId, WaylandError};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::{self, WlBuffer};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{
    Connection, Dispatch, DispatchError, EventQueue, Proxy, QueueHandle, event_created_child,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::{
    self, ZwpLinuxBufferParamsV1,
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::{
    self, ZwpLinuxDmabufV1,
};
use wpe_platform::{BufferExt as _, ViewExt as _};

use crate::stats::FrameStats;
use crate::wpe_display::{buffer_key, view_key};

pub(crate) mod failure;
mod transfer;

/// A `wl_display` or `wl_surface` of GPUI's Wayland connection, as a pointer.
/// GPUI keeps the object alive while the engine presents to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaylandObject(pub usize);

/// What the compositor reported, forwarded to the WebKit thread.
#[derive(Debug)]
pub enum PresentEvent {
    /// The frame last committed for the view with this key was shown.
    FrameDone { view: usize, serial: u64 },
    /// The compositor no longer reads this `wl_buffer`.
    Released(ObjectId),
}

/// How long a buffer import may wait for the compositor.
const IMPORT_TIMEOUT: Duration = Duration::from_secs(2);

thread_local! {
    static PRESENTER: RefCell<Option<Rc<RefCell<Presenter>>>> = const { RefCell::new(None) };
}

/// Makes `presenter` the target of the views' `render_buffer` on this thread.
pub fn install(presenter: Rc<RefCell<Presenter>>) {
    PRESENTER.with(|slot| *slot.borrow_mut() = Some(presenter));
}

pub(crate) fn log_start_failure(display: WaylandObject) {
    // SAFETY: GPUI keeps the display live until the engine thread returns.
    if let Some(errno) = unsafe { failure::display_failure_errno(display) } {
        failure::exit_display_failure(errno);
    }
    failure::log_diagnostics("presenter could not start", None);
}

fn installed() -> Result<Rc<RefCell<Presenter>>, String> {
    PRESENTER
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| "no presenter on this thread".into())
}

/// `WPEView::render_buffer` of our views.
pub fn render(
    view: &wpe_platform::View,
    buffer: &wpe_platform::Buffer,
    damage: &[wpe_platform::ffi::WPERectangle],
) -> Result<(), String> {
    let presenter = installed()?;
    let rendered = presenter.borrow_mut().render(view, buffer, damage);
    if rendered.is_err() {
        // WebKit ends the frame after an error, but keeps its buffer in use. Without this, each
        // refused frame costs the page process a buffer, until it has no file descriptors left.
        view.buffer_released(buffer);
    }
    for notify in rendered? {
        notify.send();
    }
    Ok(())
}

/// `WPEView::buffers_changed` of our views: `current` are the buffer keys
/// still in use; the others' `wl_buffer`s are destroyed.
pub fn buffers_changed(view: &wpe_platform::View, current: &[usize]) {
    match installed() {
        Ok(presenter) => presenter.borrow_mut().retain_buffers(view, current),
        Err(error) => log::error!("buffers changed: {error}"),
    }
}

struct Imported {
    buffer: wpe_platform::Buffer,
    wl_buffer: WlBuffer,
    reading: bool,
    previous_readers: Vec<WlBuffer>,
    obsolete: bool,
}

struct Target {
    view: wpe_platform::View,
    surface: WlSurface,
    imported: HashMap<usize, Imported>,
    front: Option<usize>,
    needs_seed: bool,
    /// The committed buffer whose frame callback is outstanding.
    pending: Option<(u64, wpe_platform::Buffer)>,
}

pub struct Presenter {
    connection: Connection,
    queue: QueueHandle<Dispatcher>,
    dmabuf: ZwpLinuxDmabufV1,
    targets: HashMap<usize, Target>,
    pending: HashSet<usize>,
    /// The `wl_surface`s the UI shows, by pointer.
    shown: HashSet<usize>,
    stats: FrameStats,
    frame_serial: u64,
}

impl Presenter {
    /// Binds `zwp_linux_dmabuf_v1` on GPUI's `display` and starts the thread
    /// that reads our events into `events`.
    pub fn new(
        display: WaylandObject,
        events: UnboundedSender<Result<PresentEvent, String>>,
    ) -> Result<Self, String> {
        // SAFETY: GPUI's wl_display outlives the process's windows and us.
        let backend = unsafe { Backend::from_foreign_display(display.0 as *mut _) };
        let connection = Connection::from_backend(backend);
        let (globals, event_queue) = registry_queue_init::<Dispatcher>(&connection)
            .map_err(|error| format!("registry: {error}"))?;
        let queue = event_queue.handle();
        let dmabuf: ZwpLinuxDmabufV1 = globals
            .bind(&queue, 3..=3, ())
            .map_err(|error| format!("zwp_linux_dmabuf_v1 v3: {error}"))?;
        failure::record_client_id(dmabuf.id().protocol_id());
        spawn_event_reader(display, event_queue, events)?;
        Ok(Self {
            connection,
            queue,
            dmabuf,
            targets: HashMap::new(),
            pending: HashSet::new(),
            shown: HashSet::new(),
            stats: FrameStats::new("present"),
            frame_serial: 0,
        })
    }

    /// Presents `view`'s frames on `surface`.
    pub fn add(&mut self, view: &wpe_platform::View, surface: WaylandObject) -> Result<(), String> {
        let surface = self.lookup_surface(surface)?;
        let key = view_key(view);
        self.pending.remove(&key);
        self.targets.insert(
            key,
            Target {
                view: view.clone(),
                surface,
                imported: HashMap::new(),
                front: None,
                needs_seed: false,
                pending: None,
            },
        );
        Ok(())
    }

    fn lookup_surface(&self, surface: WaylandObject) -> Result<WlSurface, String> {
        // SAFETY: GPUI keeps its surfaces alive until the presenter lets go.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.0 as *mut _) }
            .map_err(|error| format!("wl_surface: {error}"))?;
        WlSurface::from_id(&self.connection, id).map_err(|error| format!("wl_surface: {error}"))
    }

    pub fn resolve_move(
        &self,
        view: &wpe_platform::View,
        surface: WaylandObject,
    ) -> Result<WlSurface, String> {
        if !self.targets.contains_key(&view_key(view)) {
            return Err("view has no surface to move".into());
        }
        self.lookup_surface(surface)
    }

    /// Switches the Wayland target but keeps the WPE view and buffer release tracking.
    pub fn retarget(&mut self, view: &wpe_platform::View, surface: WlSurface) {
        let target = self
            .targets
            .get_mut(&view_key(view))
            .expect("move validated the target");
        target.surface = surface;
        target.needs_seed = true;
    }

    /// Records that the UI showed or hid `surface`. A hidden surface may get
    /// no frame callback, so its outstanding frame is finished at once and
    /// later frames are held. A shown surface is committed again, seeded with
    /// the frame drawn while it was hidden or moved.
    pub fn set_shown(
        &mut self,
        surface: WaylandObject,
        visible: bool,
    ) -> Result<Option<Notify>, String> {
        let key = self
            .targets
            .iter()
            .find_map(|(&key, target)| (surface_key(&target.surface) == surface.0).then_some(key));
        if !visible {
            self.shown.remove(&surface.0);
            return Ok(key.and_then(|key| self.targets.get_mut(&key)?.finish_frame()));
        }
        self.shown.insert(surface.0);
        let Some(key) = key else {
            return Ok(None);
        };
        self.seed_moved_surface(key)?;
        self.targets[&key].surface.commit();
        self.flush()?;
        Ok(None)
    }

    pub fn is_shown(&self, surface: WaylandObject) -> bool {
        self.shown.contains(&surface.0)
    }

    pub fn connection(&self) -> Connection {
        self.connection.clone()
    }

    /// Registers a page-created view before the UI has made its surface.
    pub fn add_pending(&mut self, view: &wpe_platform::View) -> Result<(), String> {
        let key = view_key(view);
        if self.targets.contains_key(&key) || !self.pending.insert(key) {
            return Err("view is already registered".into());
        }
        Ok(())
    }

    /// Stops tracking a page-created view that never got a surface.
    pub fn remove_pending(&mut self, view: &wpe_platform::View) {
        self.pending.remove(&view_key(view));
    }

    /// Stops presenting `view`; its surface is no longer touched.
    pub fn remove(&mut self, view: &wpe_platform::View) {
        let key = view_key(view);
        self.pending.remove(&key);
        if let Some(target) = self.targets.remove(&key) {
            for imported in target.imported.into_values() {
                imported.destroy();
            }
        }
    }

    fn render(
        &mut self,
        view: &wpe_platform::View,
        buffer: &wpe_platform::Buffer,
        damage: &[wpe_platform::ffi::WPERectangle],
    ) -> Result<Vec<Notify>, String> {
        let started = Instant::now();
        let key = view_key(view);
        if !self.targets.contains_key(&key) {
            if self.pending.contains(&key) {
                return Ok(vec![Notify::Unpresented(view.clone(), buffer.clone())]);
            }
            return Err("view has no surface".into());
        }
        let target = self.targets.get(&key).ok_or("view has no surface")?;
        let shown = self.shown.contains(&surface_key(&target.surface));
        let buffer_key = buffer_key(buffer);
        let wl_buffer = match target.imported.get(&buffer_key) {
            Some(imported) => imported.wl_buffer.clone(),
            None => self.import(key, buffer)?,
        };
        let target = &mut self.targets.get_mut(&key).ok_or("view has no surface")?;
        if !shown {
            return Ok(target.hold_hidden_frame(buffer_key));
        }
        target.surface.attach(Some(&wl_buffer), 0, 0);
        if damage.is_empty() {
            target
                .surface
                .damage_buffer(0, 0, buffer.width(), buffer.height());
        }
        for rect in damage {
            target
                .surface
                .damage_buffer(rect.x, rect.y, rect.width, rect.height);
        }
        self.frame_serial += 1;
        let serial = self.frame_serial;
        let callback = target.surface.frame(&self.queue, (key, serial));
        failure::record_client_id(callback.id().protocol_id());
        target.surface.commit();
        target.pending = Some((serial, buffer.clone()));
        let released = target.present_front(buffer_key);
        self.flush()?;
        self.stats.record(started.elapsed());
        Ok(released.into_iter().collect())
    }

    fn flush(&self) -> Result<(), String> {
        self.connection
            .flush()
            .map_err(|error| format!("flush: {error}"))
    }

    /// Imports a WebKit buffer as a `wl_buffer` of `key`'s view.
    fn import(&mut self, key: usize, buffer: &wpe_platform::Buffer) -> Result<WlBuffer, String> {
        let wl_buffer = self.import_buffer(buffer)?;
        let target = self.targets.get_mut(&key).ok_or("view has no surface")?;
        target.imported.insert(
            buffer_key(buffer),
            Imported {
                buffer: buffer.clone(),
                wl_buffer: wl_buffer.clone(),
                reading: false,
                previous_readers: Vec::new(),
                obsolete: false,
            },
        );
        Ok(wl_buffer)
    }

    fn import_buffer(&self, buffer: &wpe_platform::Buffer) -> Result<WlBuffer, String> {
        let dmabuf = buffer
            .downcast_ref::<wpe_platform::BufferDMABuf>()
            .ok_or("WebKit rendered a buffer that is not a DMA-BUF")?;
        let wl_buffer = self.create_wl_buffer(buffer, dmabuf)?;
        log::info!(
            "imported {}x{} {} modifier {:#x} as {}",
            buffer.width(),
            buffer.height(),
            String::from_utf8_lossy(&dmabuf.format().to_le_bytes()),
            dmabuf.modifier(),
            wl_buffer.id(),
        );
        Ok(wl_buffer)
    }

    /// Asks the compositor for a `wl_buffer` of the DMA-BUF and waits for
    /// its answer.
    fn create_wl_buffer(
        &self,
        buffer: &wpe_platform::Buffer,
        dmabuf: &wpe_platform::BufferDMABuf,
    ) -> Result<WlBuffer, String> {
        let (reply, answer) = mpsc::channel();
        let params = self
            .dmabuf
            .create_params(&self.queue, Mutex::new(Some(reply)));
        failure::record_client_id(params.id().protocol_id());
        add_planes(&params, dmabuf);
        params.create(
            buffer.width(),
            buffer.height(),
            dmabuf.format(),
            zwp_linux_buffer_params_v1::Flags::empty(),
        );
        self.flush()?;
        let created = answer.recv_timeout(IMPORT_TIMEOUT);
        params.destroy();
        created.map_err(|error| format!("DMA-BUF import: {error}"))?
    }

    fn retain_buffers(&mut self, view: &wpe_platform::View, current: &[usize]) {
        let Some(target) = self.targets.get_mut(&view_key(view)) else {
            return;
        };
        target.retain_webkit_buffers(current);
    }

    /// Tells WebKit at once that `view`'s outstanding frame was shown, for a
    /// view whose surface is being removed.
    pub fn finish_frame(&mut self, view: &wpe_platform::View) -> Option<Notify> {
        self.targets.get_mut(&view_key(view))?.finish_frame()
    }

    /// The WebKit call an event leads to, made by the caller once this
    /// presenter is no longer borrowed.
    pub fn handle(&mut self, event: PresentEvent) -> Option<Notify> {
        match event {
            PresentEvent::FrameDone { view, serial } => {
                let target = self.targets.get_mut(&view)?;
                if target.pending.as_ref()?.0 != serial {
                    return None;
                }
                Some(Notify::Rendered(
                    target.view.clone(),
                    target.pending.take()?.1,
                ))
            }
            PresentEvent::Released(id) => self
                .targets
                .values_mut()
                .find_map(|target| target.release_reader(&id)),
        }
    }
}

fn surface_key(surface: &WlSurface) -> usize {
    surface.id().as_ptr() as usize
}

fn add_planes(params: &ZwpLinuxBufferParamsV1, dmabuf: &wpe_platform::BufferDMABuf) {
    let modifier = dmabuf.modifier();
    let (modifier_hi, modifier_lo) = ((modifier >> 32) as u32, modifier as u32);
    for plane in 0..dmabuf.n_planes() {
        // SAFETY: the buffer owns the fd and outlives the request.
        let fd = unsafe { BorrowedFd::borrow_raw(dmabuf.fd(plane)) };
        let (offset, stride) = (dmabuf.offset(plane), dmabuf.stride(plane));
        params.add(fd, plane, offset, stride, modifier_hi, modifier_lo);
    }
}

/// Reads the presenter queue's events on their own thread, forever.
fn spawn_event_reader(
    display: WaylandObject,
    mut event_queue: EventQueue<Dispatcher>,
    events: UnboundedSender<Result<PresentEvent, String>>,
) -> Result<(), String> {
    let mut dispatcher = Dispatcher { events };
    let read_events = move || {
        loop {
            if let Err(error) = event_queue.blocking_dispatch(&mut dispatcher) {
                dispatcher.report_failure(display, error);
                return;
            }
        }
    };
    std::thread::Builder::new()
        .name("wayland-present".into())
        .spawn(read_events)
        .map(drop)
        .map_err(|error| format!("spawn presenter thread: {error}"))
}

pub enum Notify {
    Rendered(wpe_platform::View, wpe_platform::Buffer),
    Released(wpe_platform::View, wpe_platform::Buffer),
    Unpresented(wpe_platform::View, wpe_platform::Buffer),
}

impl Notify {
    pub fn send(self) {
        match self {
            Notify::Rendered(view, buffer) => view.buffer_rendered(&buffer),
            Notify::Released(view, buffer) => view.buffer_released(&buffer),
            Notify::Unpresented(view, buffer) => {
                view.buffer_rendered(&buffer);
                view.buffer_released(&buffer);
            }
        }
    }
}

/// State of the event-reading thread.
struct Dispatcher {
    events: UnboundedSender<Result<PresentEvent, String>>,
}

impl Dispatcher {
    fn forward(&self, event: PresentEvent) {
        // The WebKit thread is gone only when the process is exiting.
        let _ = self.events.unbounded_send(Ok(event));
    }

    fn report_failure(&self, display: WaylandObject, error: DispatchError) {
        let message = format!("presenter events: {error}");
        log::error!("{message}");
        // SAFETY: The queue borrows GPUI's display while GPUI runs.
        if let Some(errno) = unsafe { failure::display_failure_errno(display) } {
            failure::exit_unless_gpui_quits(errno);
        }
        let errno = match error {
            DispatchError::Backend(WaylandError::Io(error)) => error.raw_os_error(),
            _ => None,
        };
        failure::log_diagnostics("presenter event reader stopped", errno);
        let _ = self.events.unbounded_send(Err(message));
    }
}

type ImportReply = Mutex<Option<mpsc::Sender<Result<WlBuffer, String>>>>;

impl Dispatch<WlRegistry, GlobalListContents> for Dispatcher {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpLinuxDmabufV1, ()> for Dispatcher {
    // Format and modifier announcements: WebKit picks formats from EGL.
    fn event(
        _: &mut Self,
        _: &ZwpLinuxDmabufV1,
        _: zwp_linux_dmabuf_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpLinuxBufferParamsV1, ImportReply> for Dispatcher {
    fn event(
        _: &mut Self,
        _: &ZwpLinuxBufferParamsV1,
        event: zwp_linux_buffer_params_v1::Event,
        reply: &ImportReply,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let result = match event {
            zwp_linux_buffer_params_v1::Event::Created { buffer } => Ok(buffer),
            zwp_linux_buffer_params_v1::Event::Failed => {
                Err("the compositor rejected the buffer".to_string())
            }
            _ => return,
        };
        if let Some(reply) = reply.lock().ok().and_then(|mut reply| reply.take()) {
            // The importer gave up waiting only after its timeout.
            let _ = reply.send(result);
        }
    }

    event_created_child!(Dispatcher, ZwpLinuxBufferParamsV1, [
        zwp_linux_buffer_params_v1::EVT_CREATED_OPCODE => (WlBuffer, ()),
    ]);
}

impl Dispatch<WlBuffer, ()> for Dispatcher {
    fn event(
        state: &mut Self,
        buffer: &WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            state.forward(PresentEvent::Released(buffer.id()));
        }
    }
}

impl Dispatch<WlCallback, (usize, u64)> for Dispatcher {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        &(view, serial): &(usize, u64),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.forward(PresentEvent::FrameDone { view, serial });
        }
    }
}
