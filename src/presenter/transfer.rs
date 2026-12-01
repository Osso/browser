//! Keep the latest DMA-BUF leased so a new surface can show a static page
//! before WebKit has another frame to send.

use wayland_client::Proxy as _;
use wayland_client::backend::ObjectId;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wpe_platform::BufferExt as _;

use super::{Imported, Notify, Presenter, Target};

impl Presenter {
    pub(super) fn seed_moved_surface(&mut self, key: usize) -> Result<(), String> {
        let target = &self.targets[&key];
        let Some(front) = target.front.filter(|_| target.needs_seed) else {
            return Ok(());
        };
        let imported = &target.imported[&front];
        // Wayland release events are only defined if each concurrent
        // attachment uses its own wl_buffer object.
        let alias = if imported.reading {
            Some(self.import_buffer(&imported.buffer)?)
        } else {
            None
        };
        self.targets
            .get_mut(&key)
            .expect("target still exists")
            .seed(front, alias);
        Ok(())
    }
}

impl Target {
    pub(super) fn seed(&mut self, front: usize, alias: Option<WlBuffer>) {
        let imported = self
            .imported
            .get_mut(&front)
            .expect("front buffer is retained");
        if let Some(alias) = alias {
            let previous = std::mem::replace(&mut imported.wl_buffer, alias);
            imported.previous_readers.push(previous);
        }
        imported.reading = true;
        self.surface.attach(Some(&imported.wl_buffer), 0, 0);
        self.surface
            .damage_buffer(0, 0, imported.buffer.width(), imported.buffer.height());
        self.needs_seed = false;
    }

    pub(super) fn present_front(&mut self, key: usize) -> Option<Notify> {
        self.imported
            .get_mut(&key)
            .expect("frame buffer is imported")
            .reading = true;
        self.needs_seed = false;
        let old = self.front.replace(key).filter(|&old| old != key)?;
        self.release_if_idle(old)
    }

    pub(super) fn release_reader(&mut self, id: &ObjectId) -> Option<Notify> {
        let key = self
            .imported
            .iter_mut()
            .find_map(|(&key, imported)| imported.release_reader(id).then_some(key))?;
        self.release_if_idle(key)
    }

    fn release_if_idle(&mut self, key: usize) -> Option<Notify> {
        let imported = self.imported.get(&key)?;
        if self.front == Some(key) || imported.has_readers() {
            return None;
        }
        let notify = Notify::Released(self.view.clone(), imported.buffer.clone());
        if imported.obsolete
            && let Some(imported) = self.imported.remove(&key)
        {
            imported.destroy();
        }
        Some(notify)
    }

    pub(super) fn retain_webkit_buffers(&mut self, current: &[usize]) {
        self.imported.retain(|key, imported| {
            imported.obsolete = !current.contains(key);
            let keep = !imported.obsolete || self.front == Some(*key) || imported.has_readers();
            if !keep {
                imported.wl_buffer.destroy();
            }
            keep
        });
    }
}

impl Imported {
    fn has_readers(&self) -> bool {
        self.reading || !self.previous_readers.is_empty()
    }

    fn release_reader(&mut self, id: &ObjectId) -> bool {
        if self.reading && self.wl_buffer.id() == *id {
            self.reading = false;
            return true;
        }
        let index = self
            .previous_readers
            .iter()
            .position(|buffer| buffer.id() == *id);
        let Some(index) = index else { return false };
        self.previous_readers.swap_remove(index).destroy();
        true
    }

    pub(super) fn destroy(self) {
        self.wl_buffer.destroy();
        for reader in self.previous_readers {
            reader.destroy();
        }
    }
}
