//! Same-tab view replacement for site routing and manual container changes.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use glib::object::ObjectExt as _;
use wpe_platform::ViewExt as _;
use wpe_webkit::{LoadEvent, WebView, WebViewExt as _};

use crate::containers::{ContainerId, Containers};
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

fn resolve_container(
    config: &Containers,
    url: Option<&str>,
    requested: Option<ContainerId>,
) -> Option<ContainerId> {
    let required = url.and_then(|url| config.assigned(url).cloned());
    required.or(requested)
}

/// The first candidate URL assigned to a container other than the view's own,
/// with that container. Sites assigned to the current container stay put.
fn foreign_site_route<'a, 'c>(
    config: &'c Containers,
    current: Option<&ContainerId>,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<(&'a str, &'c ContainerId)> {
    candidates.into_iter().find_map(|url| {
        let container = config.assigned(url)?;
        (Some(container) != current).then_some((url, container))
    })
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
        let container = resolve_container(&self.containers.borrow(), Some(&url), container);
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
        let container = resolve_container(&self.containers.borrow(), url.as_deref(), container);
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
        if active != Some(tab) {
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
        // A redirect blocked in WebKit's resource loader fails with the pre-redirect URL,
        // and load-changed REDIRECTED may not fire. The view URI still reports the redirect
        // target, so remember the latest URI the uncommitted load showed.
        let redirected = Rc::new(RefCell::new(None::<String>));
        let state = redirected.clone();
        web_view.connect_load_changed(move |_, event| {
            if matches!(event, LoadEvent::Started | LoadEvent::Committed) {
                state.take();
            }
        });
        let state = redirected.clone();
        web_view.connect_uri_notify(move |view| {
            if let Some(uri) = view.uri().filter(|uri| !uri.is_empty()) {
                state.replace(Some(uri.into()));
            }
        });
        let hooks = self.clone();
        web_view.connect_load_failed(move |source, _, url, error| {
            let redirect = redirected.take();
            let candidates = [Some(url), redirect.as_deref()];
            hooks.queue_site_route(tab, source, candidates.into_iter().flatten(), error)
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
    }

    #[test]
    fn assigned_site_takes_precedence_over_requested_container() {
        let config = Containers::parse(
            r#"
[[container]]
id = "work"
name = "Work"
color = "blue"
icon = "briefcase"
sites = ["work.example"]

[[container]]
id = "personal"
name = "Personal"
color = "green"
icon = "fingerprint"
"#,
        )
        .unwrap();
        let cases = [
            (
                Some("https://mail.work.example/"),
                Some("personal"),
                Some("work"),
            ),
            (Some("https://mail.work.example/"), None, Some("work")),
            (
                Some("https://unassigned.example/"),
                Some("personal"),
                Some("personal"),
            ),
            (Some("https://unassigned.example/"), None, None),
            (None, Some("personal"), Some("personal")),
        ];
        for (url, requested, expected) in cases {
            let result = resolve_container(&config, url, requested.map(String::from));
            assert_eq!(result.as_deref(), expected, "{url:?}, {requested:?}");
        }
    }
}
