//! Shows the pictures of Osso engine processes on GPUI's native Wayland subsurfaces.
//!
//! The pictures are in shared memory. The thread of a tab attaches them; the event thread here
//! tells the engine when a picture is on the screen and when nothing reads it any more.

use std::fs::File;
use std::os::fd::AsFd as _;
use std::sync::Arc;

use serde_json::json;
use wayland_client::backend::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::{self, WlBuffer};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};

use super::socket::{MemorySize, Socket};
use crate::presenter::WaylandObject;

const MAX_SIDE: i32 = 16384;
const MAX_PICTURES: i32 = 8;

/// The connection that all Osso tabs share.
#[derive(Clone)]
pub(super) struct Screen {
    connection: Connection,
    queue: QueueHandle<Events>,
    shm: WlShm,
}

impl Screen {
    pub fn open(connection: Connection) -> Result<Self, String> {
        let (globals, mut events) = registry_queue_init::<Events>(&connection)
            .map_err(|error| format!("registry: {error}"))?;
        let queue = events.handle();
        let shm = globals
            .bind(&queue, 1..=1, ())
            .map_err(|error| format!("wl_shm: {error}"))?;
        std::thread::Builder::new()
            .name("osso-present".into())
            .spawn(move || {
                // The presenter of WebKit reports the end of the connection.
                while events.blocking_dispatch(&mut Events).is_ok() {}
            })
            .map_err(|error| format!("start the event thread: {error}"))?;
        Ok(Self {
            connection,
            queue,
            shm,
        })
    }

    pub fn surface(&self, surface: WaylandObject) -> Result<WlSurface, String> {
        // SAFETY: GPUI keeps the surface until the engine answers `Closed` or a move.
        unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.0 as *mut _) }
            .and_then(|id| WlSurface::from_id(&self.connection, id))
            .map_err(|error| format!("wl_surface: {error}"))
    }

    fn import(
        &self,
        size: MemorySize,
        file: &File,
        socket: &Arc<Socket>,
    ) -> Result<Memory, String> {
        let MemorySize {
            number,
            width,
            height,
            count,
        } = size;
        // A wrong size is a protocol error, which would end the connection of all windows.
        let is_usual = (1..=MAX_SIDE).contains(&width)
            && (1..=MAX_SIDE).contains(&height)
            && (1..=MAX_PICTURES).contains(&count);
        let length = i64::from(width) * i64::from(height) * 4;
        let total = i32::try_from(length * i64::from(count))
            .ok()
            .filter(|_| is_usual);
        let total = total.ok_or("the pictures are too large")?;
        let available = file.metadata().map_err(|error| error.to_string())?.len();
        if available < total as u64 {
            return Err("the memory is too short".into());
        }
        let pool = self.shm.create_pool(file.as_fd(), total, &self.queue, ());
        let buffer = |picture: i32| {
            let place = BufferPlace {
                socket: socket.clone(),
                memory: number,
                picture,
            };
            let (offset, format) = (picture * length as i32, wl_shm::Format::Xrgb8888);
            pool.create_buffer(offset, width, height, width * 4, format, &self.queue, place)
        };
        let buffers = (0..count).map(buffer).collect();
        pool.destroy();
        Ok(Memory { number, buffers })
    }
}

struct Memory {
    number: u32,
    buffers: Vec<WlBuffer>,
}

impl Drop for Memory {
    fn drop(&mut self) {
        self.buffers.iter().for_each(WlBuffer::destroy);
    }
}

/// Where a tab shows its pictures.
pub(super) struct Output {
    screen: Screen,
    socket: Arc<Socket>,
    surface: WlSurface,
    is_visible: bool,
    /// The memory of the last picture, and a newer one that has no picture yet.
    memories: Vec<Memory>,
    /// The last picture, when the surface does not have it yet.
    held: Option<WlBuffer>,
    last: Option<WlBuffer>,
}

impl Output {
    pub fn new(screen: Screen, socket: Arc<Socket>, surface: WlSurface, is_visible: bool) -> Self {
        Self {
            screen,
            socket,
            surface,
            is_visible,
            memories: Vec::new(),
            held: None,
            last: None,
        }
    }

    pub fn add_memory(&mut self, size: MemorySize, file: &File) -> Result<(), String> {
        let memory = self.screen.import(size, file, &self.socket)?;
        self.memories.push(memory);
        Ok(())
    }

    /// The engine waits with the next picture until this one is on the screen.
    pub fn show(&mut self, memory: u32, picture: usize) -> Result<(), String> {
        let place = self.memories.iter().position(|one| one.number == memory);
        let place = place.ok_or("a picture in an unknown memory")?;
        let buffer = self.memories[place].buffers.get(picture);
        let buffer = buffer.ok_or("an unknown picture")?.clone();
        self.last = Some(buffer.clone());
        self.held = Some(buffer);
        self.present();
        // The surface has a picture of this memory now, or none is visible.
        self.memories.drain(..place);
        Ok(())
    }

    pub fn set_visible(&mut self, is_visible: bool) {
        self.is_visible = is_visible;
        if !is_visible {
            return;
        }
        if self.held.is_none() {
            // The new subsurface takes its place only with a commit, see `Page::show`. The last
            // frame event can be lost while the surface was hidden.
            self.surface.commit();
            self.socket.send(&json!("shown"));
        }
        self.present();
        self.flush();
    }

    pub fn retarget(&mut self, surface: WlSurface) {
        self.surface = surface;
        self.is_visible = false;
        self.held = self.last.clone();
    }

    fn present(&mut self) {
        if !self.is_visible {
            return;
        }
        if let Some(buffer) = self.held.take() {
            self.surface.attach(Some(&buffer), 0, 0);
            self.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
            self.surface.frame(&self.screen.queue, self.socket.clone());
            self.surface.commit();
            self.flush();
        }
    }

    fn flush(&self) {
        if let Err(error) = self.screen.connection.flush() {
            log::error!("osso engine: flush: {error}");
        }
    }
}

struct BufferPlace {
    socket: Arc<Socket>,
    memory: u32,
    picture: i32,
}

struct Events;

impl Dispatch<WlBuffer, BufferPlace> for Events {
    fn event(
        _: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        place: &BufferPlace,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            let order = json!({ "released": [place.memory, place.picture] });
            place.socket.send(&order);
        }
    }
}

impl Dispatch<WlCallback, Arc<Socket>> for Events {
    fn event(
        _: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        socket: &Arc<Socket>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            socket.send(&json!("shown"));
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Events {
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

delegate_noop!(Events: ignore WlShm);
delegate_noop!(Events: WlShmPool);
