//! Asks the user before a page gets the microphone or the camera.

use futures::channel::{mpsc::UnboundedSender, oneshot};
use glib::object::{Cast as _, ObjectExt as _};
use wpe_webkit::{PermissionRequestExt as _, UserMediaPermissionRequest, WebView, WebViewExt};

use super::{Event, TabId, emit_event, shared_view};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Devices {
    Microphone,
    Camera,
    Both,
}

impl Devices {
    /// None for a screen, which Browser does not share.
    fn of(request: &UserMediaPermissionRequest) -> Option<Self> {
        let microphone = request.property("is-for-audio-device");
        let camera = request.property("is-for-video-device");
        match (microphone, camera) {
            (true, true) => Some(Self::Both),
            (true, false) => Some(Self::Microphone),
            (false, true) => Some(Self::Camera),
            (false, false) => None,
        }
    }
}

#[derive(Debug)]
pub struct Request {
    /// The page in the tab. A frame can ask only if this page lets it.
    pub origin: String,
    pub(crate) devices: Devices,
    /// Dropping the sender blocks.
    pub allow: oneshot::Sender<bool>,
}

pub(super) fn connect(tab: TabId, web_view: &WebView, events: &UnboundedSender<Event>) {
    #[cfg(debug_assertions)]
    if std::env::var_os("BROWSER_MOCK_CAPTURE").is_some()
        && let Some(settings) = WebViewExt::settings(web_view)
    {
        settings.set_enable_mock_capture_devices(true);
    }
    let events = events.clone();
    web_view.connect_permission_request(move |view, permission| {
        // WebKit denies what this handler does not accept.
        let Some(request) = permission.downcast_ref::<UserMediaPermissionRequest>() else {
            return false;
        };
        let Some(devices) = Devices::of(request) else {
            return false;
        };
        let Some(origin) = view.uri().as_deref().and_then(shared_view::origin) else {
            return false;
        };
        let (allow, answer) = oneshot::channel();
        let request = Request {
            origin,
            devices,
            allow,
        };
        emit_event(&events, Event::MediaPermission { tab, request });
        let permission = permission.clone();
        glib::MainContext::ref_thread_default().spawn_local(async move {
            if answer.await == Ok(true) {
                permission.allow();
            } else {
                permission.deny();
            }
        });
        true
    });
}
