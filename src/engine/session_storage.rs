//! `sessionStorage` of a tab. WebKit keeps it only in memory and drops it with the page, so Browser
//! saves it with the tab: a site must have the same data after a restart, a crash or a sleep.

use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_char, c_void};
use std::ptr;
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use futures::channel::{mpsc::UnboundedSender, oneshot};
use glib::object::{ObjectExt as _, ObjectType as _};
use glib::subclass::SignalId;
use glib::translate::from_glib_full;
use glib::{GString, types::StaticType as _};
use wpe_webkit::WebView;

use super::{Event, TabId, engine_function, send_event};

/// Joins the changes of a page load into one read.
const READ_DELAY: Duration = Duration::from_millis(500);

type Callback = unsafe extern "C" fn(
    *mut glib::gobject_ffi::GObject,
    *mut gio::ffi::GAsyncResult,
    glib::ffi::gpointer,
);
type GetSessionStorage = unsafe extern "C" fn(
    *mut c_void,
    *mut gio::ffi::GCancellable,
    Option<Callback>,
    glib::ffi::gpointer,
);
type GetSessionStorageFinish = unsafe extern "C" fn(
    *mut c_void,
    *mut gio::ffi::GAsyncResult,
    *mut *mut glib::ffi::GError,
) -> *mut c_char;
type RestoreSessionStorage =
    unsafe extern "C" fn(*mut c_void, *const c_char) -> glib::ffi::gboolean;

/// The storage of one tab as JSON, in the form that the engine gives it.
#[derive(Clone, Default)]
pub(super) struct SessionStorage(Rc<Storage>);

#[derive(Default)]
struct Storage {
    json: RefCell<Option<String>>,
    is_scheduled: Cell<bool>,
}

impl SessionStorage {
    pub(super) fn json(&self) -> Option<String> {
        self.0.json.borrow().clone()
    }

    /// Follows the storage of a new view. Only the patched engine has the signal
    /// (`prototypes/wpe-webgpu/session-storage.patch`).
    pub(super) fn follow(tab: TabId, view: &WebView, events: &UnboundedSender<Event>) -> Self {
        const SIGNAL: &str = "session-storage-changed";
        let storage = Self::default();
        if SignalId::lookup(SIGNAL, WebView::static_type()).is_none() {
            return storage;
        }
        let (changed, events) = (storage.clone(), events.clone());
        view.connect_local(SIGNAL, false, move |values| {
            match values[0].get::<WebView>() {
                Ok(view) => changed.schedule_read(tab, view, events.clone()),
                Err(error) => log::error!("tab {tab}: session storage signal: {error}"),
            }
            None
        });
        storage
    }

    fn schedule_read(&self, tab: TabId, view: WebView, events: UnboundedSender<Event>) {
        if self.0.is_scheduled.replace(true) {
            return;
        }
        let storage = self.clone();
        let view = view.downgrade();
        glib::MainContext::ref_thread_default().spawn_local(async move {
            glib::timeout_future(READ_DELAY).await;
            storage.0.is_scheduled.set(false);
            let Some(view) = view.upgrade() else { return };
            match read(&view).await {
                Ok(json) => storage.replace(tab, json, &events),
                Err(error) => log::warn!("tab {tab}: read session storage: {error:#}"),
            }
        });
    }

    fn replace(&self, tab: TabId, json: String, events: &UnboundedSender<Event>) {
        self.0.json.replace(Some(json.clone()));
        send_event(events, Event::SessionStorage { tab, json });
    }

    /// Call this before the first load of the view.
    pub(super) fn restore(&self, tab: TabId, view: &WebView, json: String) {
        match restore(view, &json) {
            Ok(()) => {
                self.0.json.replace(Some(json));
            }
            Err(error) => log::warn!("tab {tab}: restore session storage: {error:#}"),
        }
    }
}

fn restore(view: &WebView, json: &str) -> Result<()> {
    let function = engine_function(c"webkit_web_view_restore_session_storage")
        .context("this WebKit build cannot restore session storage")?;
    let json = CString::new(json)?;
    // SAFETY: the symbol comes from `session-storage.patch` with this signature. The view and the
    // string are alive during the call.
    let is_valid = unsafe {
        let function = std::mem::transmute::<*mut c_void, RestoreSessionStorage>(function);
        function(view.as_ptr().cast(), json.as_ptr())
    };
    ensure!(is_valid != glib::ffi::GFALSE, "the saved data is not valid");
    Ok(())
}

struct Reading {
    finish: GetSessionStorageFinish,
    done: oneshot::Sender<Result<GString, glib::Error>>,
}

async fn read(view: &WebView) -> Result<String> {
    let missing = "this WebKit build cannot read session storage";
    let start = engine_function(c"webkit_web_view_get_session_storage").context(missing)?;
    let finish = engine_function(c"webkit_web_view_get_session_storage_finish").context(missing)?;
    let (done, json) = oneshot::channel();
    // SAFETY: both symbols come from `session-storage.patch` with these signatures. `view` is
    // alive, and the callback, which runs once, takes back the boxed `Reading`.
    unsafe {
        let start = std::mem::transmute::<*mut c_void, GetSessionStorage>(start);
        let finish = std::mem::transmute::<*mut c_void, GetSessionStorageFinish>(finish);
        start(
            view.as_ptr().cast(),
            ptr::null_mut(),
            Some(finish_reading),
            Box::into_raw(Box::new(Reading { finish, done })).cast(),
        );
    }
    Ok(json.await.context("the page closed")??.into())
}

unsafe extern "C" fn finish_reading(
    view: *mut glib::gobject_ffi::GObject,
    result: *mut gio::ffi::GAsyncResult,
    reading: glib::ffi::gpointer,
) {
    // SAFETY: `read` boxed `reading`; WebKit passes the view and result of that call, and gives
    // the string or the error to the caller.
    let (reading, json) = unsafe {
        let reading = Box::from_raw(reading.cast::<Reading>());
        let mut error = ptr::null_mut();
        let json = (reading.finish)(view.cast(), result, &mut error);
        let json = if error.is_null() {
            Ok(from_glib_full(json))
        } else {
            Err(from_glib_full(error))
        };
        (reading, json)
    };
    if reading.done.send(json).is_err() {
        log::debug!("the tab closed before its session storage arrived");
    }
}
