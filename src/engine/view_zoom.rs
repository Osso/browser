use std::{cell::RefCell, rc::Rc};

use wpe_webkit::{LoadEvent, WebView, WebViewExt as _};

use super::site_zoom::{SiteZoom, default_level};

pub(super) struct ViewZoom {
    store: Rc<RefCell<SiteZoom>>,
    committed_uri: Rc<RefCell<Option<String>>>,
}

impl ViewZoom {
    pub(super) fn connect(view: &WebView, store: Rc<RefCell<SiteZoom>>) -> Self {
        view.set_zoom_level(default_level());
        let zoom = Self {
            store,
            committed_uri: Rc::default(),
        };
        let store = zoom.store.clone();
        let committed_uri = zoom.committed_uri.clone();
        view.connect_load_changed(move |view, event| {
            if event == LoadEvent::Committed {
                let uri = view.uri().map(String::from);
                let level = uri
                    .as_deref()
                    .map_or_else(default_level, |uri| store.borrow().level(uri));
                view.set_zoom_level(level);
                committed_uri.replace(uri);
            }
        });
        zoom
    }

    pub(super) fn adjust(&self, view: &WebView, factor: f64) -> anyhow::Result<()> {
        let level = super::site_zoom::normalize_level(view.zoom_level() * factor);
        view.set_zoom_level(level);
        if let Some(uri) = self.committed_uri.borrow().as_deref() {
            self.store.borrow_mut().remember(uri, level)?;
        }
        Ok(())
    }
}
