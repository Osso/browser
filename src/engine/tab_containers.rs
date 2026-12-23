//! Same-tab view replacement for site routing and manual container changes.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use glib::object::ObjectExt as _;
use wpe_platform::ViewExt as _;
use wpe_webkit::{LoadEvent, WebView, WebViewExt as _};

use crate::containers::{AGENT_CONTAINER, ContainerId, Containers};
use crate::presenter::WaylandObject;

use super::{EngineInput, EngineState, OpenHooks, TabId, report_failure};

// WPE 2.54 exposes this through load-failed as WebKitPolicyError 104,
// but omits the content-blocker case from the public enum.
const BLOCKED_BY_CONTENT_FILTER: wpe_webkit::PolicyError = wpe_webkit::PolicyError::__Unknown(104);

pub(super) struct SiteRoute {
    tab: TabId,
    source: glib::WeakRef<WebView>,
    container: ContainerId,
    url: String,
}

/// The first candidate URL assigned to a container other than the view's own,
/// with that container. Sites assigned to the current container stay put.
fn foreign_site_route<'a, 'c>(
    config: &'c Containers,
    current: Option<&ContainerId>,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<(&'a str, &'c ContainerId)> {
    if current.is_some_and(|id| id == AGENT_CONTAINER) {
        return None;
    }
    candidates.into_iter().find_map(|url| {
        let container = config.assigned(url)?;
        (Some(container) != current).then_some((url, container))
    })
}

/// Every URI an uncommitted load showed. A redirect blocked in WebKit's resource loader
/// fails with the pre-redirect URL, and load-changed REDIRECTED may not fire. notify::uri
/// reports the redirect target, but before load-failed WebKit restores the URI of the
/// committed page, so only the full sequence still holds the target.
#[derive(Clone)]
struct ProvisionalUris(Rc<RefCell<Vec<String>>>);

impl ProvisionalUris {
    fn connect(web_view: &WebView) -> Self {
        let shown = Self(Rc::default());
        let state = shown.0.clone();
        web_view.connect_load_changed(move |_, event| {
            if matches!(event, LoadEvent::Started | LoadEvent::Committed) {
                state.borrow_mut().clear();
            }
        });
        let state = shown.0.clone();
        web_view.connect_uri_notify(move |view| {
            if let Some(uri) = view.uri().filter(|uri| !uri.is_empty()) {
                state.borrow_mut().push(uri.into());
            }
        });
        shown
    }

    /// The failed URL, then every URI the load showed, for [`foreign_site_route`].
    fn route_candidates(&self, failed: &str) -> Vec<String> {
        let mut candidates = vec![failed.to_string()];
        candidates.append(&mut self.0.borrow_mut());
        candidates
    }
}

impl EngineState {
    pub(super) async fn update_containers(
        &mut self,
        config: Arc<Containers>,
    ) -> Result<(), String> {
        let itp = self
            .sessions
            .find(None)
            .is_some_and(|session| session.network.is_itp_enabled());
        self.sessions.reconfigure(&config).await?;
        self.containers.replace(config);
        self.set_tracking_prevention(itp);
        for tab in self.tabs.values().chain(self.pending.borrow().values()) {
            if !self.is_private_window(tab.window) {
                self.refresh_tab_container_settings(&tab.web_view, tab.container.as_ref());
            }
        }
        Ok(())
    }

    fn refresh_tab_container_settings(&self, view: &WebView, container: Option<&ContainerId>) {
        if let Some(manager) = view.user_content_manager() {
            manager.remove_all_filters();
            manager.add_filter(&self.sessions.cosmetic);
            if let Some(session) = self.sessions.find(container) {
                session.add_site_filter(&manager);
            }
        }
        self.apply_container_user_agent(view, container);
    }

    pub(super) fn apply_container_user_agent(
        &self,
        view: &WebView,
        container: Option<&ContainerId>,
    ) {
        let config = self.containers.borrow();
        let entry = container.and_then(|id| config.find(id));
        let user_agent = entry
            .map(|entry| entry.user_agent.as_str())
            .filter(|agent| !agent.is_empty());
        if let Some(settings) = view.settings() {
            settings.set_user_agent(user_agent);
        }
    }

    pub(super) fn load_in_container(
        &mut self,
        tab: TabId,
        container: Option<ContainerId>,
        url: String,
    ) {
        let Some(current) = self.tabs.get(&tab) else {
            return;
        };
        if self.is_private_window(current.window) {
            current.web_view.load_uri(&url);
            return;
        }
        let container = self.containers.borrow().route(Some(&url), container);
        if current.container == container {
            current.web_view.load_uri(&url);
            return;
        }
        self.reopen(tab, container, Some(url));
    }

    pub(super) fn set_container(&mut self, tab: TabId, container: Option<ContainerId>) {
        if let Some(saved) = self.unloaded.get_mut(&tab) {
            if self.sessions.private(saved.window).is_none() {
                saved.change_container(&self.containers.borrow(), container);
            }
            return;
        }
        let Some(current) = self.tabs.get(&tab) else {
            log::warn!("webkit engine: cannot reopen missing tab {tab}");
            return;
        };
        if self.is_private_window(current.window) {
            return;
        }
        let url = current.web_view.uri().map(String::from);
        let container = self.containers.borrow().route(url.as_deref(), container);
        self.reopen(tab, container, url);
    }

    fn is_private_window(&self, window: Option<gpui_kit::WindowId>) -> bool {
        window.is_some_and(|id| self.sessions.private(id).is_some())
    }

    pub(super) fn route_tab(&mut self, route: SiteRoute) {
        let Some(source) = route.source.upgrade() else {
            return;
        };
        let tab = route.tab;
        if let Some(pending) = self.pending.borrow_mut().get_mut(&tab) {
            if pending.web_view == source {
                pending.route_after_attach = Some(route);
            }
            return;
        }
        if self
            .tabs
            .get(&tab)
            .is_some_and(|current| current.web_view == source)
        {
            self.reopen(tab, Some(route.container), Some(route.url));
        }
    }

    fn reopen(&mut self, tab: TabId, container: Option<ContainerId>, url: Option<String>) {
        let Some(current) = self
            .tabs
            .get(&tab)
            .filter(|current| current.container != container)
        else {
            return;
        };
        let (Some(window), Some(surface)) = (current.window, current.surface) else {
            report_failure(&self.events, format!("reopened tab {tab} has no surface"));
            return;
        };
        let Ok((web_view, view)) = self.build_view(window, container.as_ref()) else {
            return;
        };
        web_view.set_is_muted(current.web_view.is_muted());
        let focused = current.view.has_focus();
        if let Err(error) = self.transition_presenter(&current.view, &view, surface) {
            report_failure(&self.events, format!("reopened tab {tab} surface: {error}"));
            self.close(tab);
            return;
        }
        let hooks = self.open_hooks(container, None);
        let replacement = hooks.connect_tab(tab, web_view.clone(), view.clone());
        if let Some(previous) = self.register_attached_tab(window, tab, replacement, surface) {
            previous.close();
        }
        self.show_replacement_view(tab, &view, focused);
        if let Some(url) = url {
            web_view.load_uri(&url);
        }
    }

    fn show_replacement_view(&self, tab: TabId, view: &wpe_platform::View, focused: bool) {
        let active = self.tabs[&tab]
            .window
            .and_then(|window| self.windows.get(&window))
            .and_then(|layout| layout.active);
        if active != Some(tab) && !self.tabs[&tab].renders_in_background {
            return;
        }
        view.map();
        if focused {
            view.focus_in();
        }
    }

    fn transition_presenter(
        &self,
        previous_view: &wpe_platform::View,
        view: &wpe_platform::View,
        surface: WaylandObject,
    ) -> Result<(), String> {
        let finished = self.presenter.borrow_mut().finish_frame(previous_view);
        if let Some(notify) = finished {
            notify.send();
        }
        previous_view.unmap();
        self.presenter.borrow_mut().remove(previous_view);
        self.presenter.borrow_mut().add(view, surface)
    }
}

impl OpenHooks {
    pub(super) fn connect_site_routes(&self, tab: TabId, web_view: &WebView) {
        let shown = ProvisionalUris::connect(web_view);
        let hooks = self.clone();
        web_view.connect_load_failed(move |source, _, url, error| {
            let candidates = shown.route_candidates(url);
            hooks.queue_site_route(tab, source, candidates.iter().map(String::as_str), error)
        });
    }

    fn queue_site_route<'a>(
        &self,
        tab: TabId,
        source: &WebView,
        candidates: impl IntoIterator<Item = &'a str>,
        error: &glib::Error,
    ) -> bool {
        if !error.matches(BLOCKED_BY_CONTENT_FILTER) {
            return false;
        }
        let config = self.containers.borrow();
        let routed = foreign_site_route(&config, self.container.as_ref(), candidates);
        let Some((url, container)) = routed else {
            return false;
        };
        let route = SiteRoute {
            tab,
            source: source.downgrade(),
            container: container.clone(),
            url: url.into(),
        };
        if self
            .view_inputs
            .unbounded_send(EngineInput::SiteRoute(route))
            .is_err()
        {
            log::warn!("webkit engine: cannot route tab {tab}; engine stopped");
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_loads_route_only_to_another_assigned_container() {
        let config = Containers::parse(
            r#"
[[container]]
id = "work"
name = "Work"
color = "blue"
icon = "briefcase"
sites = ["work.example"]

[[container]]
id = "bank"
name = "Bank"
color = "green"
icon = "dollar"
sites = ["bank.example"]
"#,
        )
        .unwrap();
        let work = ContainerId::from("work");
        let route = |current: Option<&ContainerId>, urls: &[&'static str]| {
            foreign_site_route(&config, current, urls.iter().copied())
                .map(|(url, container)| (url, container.to_string()))
        };
        let redirect = [
            "https://unassigned.example/",
            "https://mail.work.example/",
            "https://bank.example/login",
        ];
        assert_eq!(
            route(None, &redirect),
            Some(("https://mail.work.example/", "work".into()))
        );
        assert_eq!(
            route(Some(&work), &redirect),
            Some(("https://bank.example/login", "bank".into()))
        );
        assert_eq!(route(Some(&work), &redirect[..2]), None);
        // Agent tabs keep their identity even on sites assigned to other containers.
        let agent = ContainerId::from(AGENT_CONTAINER);
        assert_eq!(route(Some(&agent), &redirect), None);
    }

    /// A tab in the site's container shows a committed page, then loads its own site,
    /// which redirects to a parent-domain site of another container (auth.groundcover.com
    /// redirecting to groundcover.com). The blocked redirect must still route.
    #[test]
    #[ignore = "run with scripts/wpe_test.py; requires WPE headless graphics and local networking"]
    fn blocked_redirect_after_a_committed_page_routes_to_its_site() {
        use crate::engine::page_context_menu::tests::{fixture_view, wait_for_load};
        use std::io::{Read, Write};
        use wpe_webkit::{UserContentFilterStore, UserContentManager};
        let config = Containers::parse(
            r#"
[[container]]
id = "google"
name = "Google"
color = "orange"
icon = "fingerprint"
sites = ["auth.localhost"]

[[container]]
id = "work"
name = "Work"
color = "blue"
icon = "briefcase"
sites = ["localhost"]
"#,
        )
        .unwrap();
        let google = ContainerId::from("google");
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut socket in server.incoming().map(Result::unwrap) {
                let mut request = [0; 4096];
                let n = socket.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..n]).to_lowercase();
                let reply = if request.starts_with("get / ") {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/home\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
                };
                socket.write_all(reply.as_bytes()).unwrap();
            }
        });
        glib::MainContext::default().block_on(async {
            let cache = tempfile::tempdir().unwrap();
            let rules = super::super::sessions::site_filter(&config, Some(&google)).unwrap();
            let filter = UserContentFilterStore::new(cache.path().to_str().unwrap())
                .save_future("google", &glib::Bytes::from_owned(rules.into_bytes()))
                .await
                .unwrap();
            let manager = UserContentManager::new();
            manager.add_filter(&filter);
            let display = fixture_view().wpe_view().unwrap().display().unwrap();
            let view = WebView::builder()
                .display(&display)
                .network_session(&wpe_webkit::NetworkSession::new_ephemeral())
                .user_content_manager(&manager)
                .build();
            let origin = format!("http://auth.localhost:{port}");
            wait_for_load(&view, || view.load_uri(&format!("{origin}/login"))).await;
            let shown = ProvisionalUris::connect(&view);
            let (tx, rx) = futures::channel::oneshot::channel();
            let tx = std::cell::Cell::new(Some(tx));
            view.connect_load_failed(move |_, _, url, error| {
                let candidates = shown.route_candidates(url);
                let route = foreign_site_route(
                    &config,
                    Some(&google),
                    candidates.iter().map(String::as_str),
                )
                .map(|(url, container)| (url.to_string(), container.to_string()));
                if let Some(tx) = tx.take() {
                    tx.send((error.matches(BLOCKED_BY_CONTENT_FILTER), route))
                        .ok();
                }
                true
            });
            view.load_uri(&format!("{origin}/"));
            let timeout = glib::timeout_future(std::time::Duration::from_secs(10));
            let futures::future::Either::Left((Ok(failed), _)) =
                futures::future::select(rx, timeout).await
            else {
                panic!("the redirect was not blocked");
            };
            assert_eq!(
                failed,
                (
                    true,
                    Some((format!("http://localhost:{port}/home"), "work".into()))
                )
            );
        });
    }
}
