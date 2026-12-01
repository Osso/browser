//! A native popup with the same editable panel form as the sidebar and settings page.

use gpui_kit::*;

use super::{Browser, PanelPopup, PanelSettingsTarget, settings::focus_form};

const TITLE: &str = "Panel settings";
const WIDTH: f32 = 720.;
const HEIGHT: f32 = 640.;

struct SettingsWindow {
    browser: WeakEntity<Browser>,
    id: WindowId,
    _observe: Subscription,
}

impl Browser {
    pub(in crate::browser) fn open_panel_settings_window(
        &mut self,
        target: PanelSettingsTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let browser = cx.weak_entity();
        window.defer(cx, move |_, cx| {
            let Some(browser) = browser.upgrade() else {
                return;
            };
            if let Err(error) = open_window(browser, target, cx) {
                log::error!("open panel settings window: {error:#}");
            }
        });
    }
}

fn open_window(browser: Entity<Browser>, target: PanelSettingsTarget, cx: &mut App) -> Result<()> {
    let mut options = crate::browser_window_options(cx);
    options.titlebar.as_mut().expect("browser titlebar").title = Some(TITLE.into());
    options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(
        None,
        size(px(WIDTH), px(HEIGHT)),
        cx,
    )));
    options.kind = WindowKind::Floating;
    gpui_kit::open_window(options, cx, |window, cx| {
        let id = window.window_handle().window_id();
        browser.update(cx, |browser, cx| {
            let form = browser.build_settings_form(target, window, cx);
            focus_form(form.as_ref(), window, cx);
            browser
                .panel_settings_windows
                .extend(form.map(|form| (id, form)));
        });
        cx.new(|cx| SettingsWindow::new(&browser, id, cx))
    })?;
    Ok(())
}

impl SettingsWindow {
    fn new(browser: &Entity<Browser>, id: WindowId, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(browser, |_, _, cx| cx.notify());
        cx.on_release(|popup, cx| {
            let _ = popup.browser.update(cx, |browser, _| {
                browser.panel_settings_windows.remove(&popup.id);
            });
        })
        .detach();
        Self {
            browser: browser.downgrade(),
            id,
            _observe: observe,
        }
    }
}

impl SettingsWindow {
    fn release_editor_key(&self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => window.remove_window(),
            "enter" => {
                let _ = self.browser.update(cx, |browser, cx| {
                    browser.submit_popup_panel_name(self.id, window, cx);
                });
            }
            _ => {}
        }
    }
}

impl Browser {
    fn submit_popup_panel_name(
        &mut self,
        id: WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(PanelPopup::Edit(editor)) = self.panel_settings_windows.get(&id) else {
            return;
        };
        if editor.name_is_focused(window, cx) {
            self.save_panel_editor(window, cx);
        }
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = self
            .browser
            .update(cx, |browser, cx| {
                browser.render_settings_form(browser.panel_settings_windows.get(&self.id), cx)
            })
            .map(IntoElement::into_any_element)
            .unwrap_or_else(|_| div().child("Browser window closed").into_any_element());
        // A Wayland key held during window close can repeat in the next focused window.
        div()
            .size_full()
            .on_key_up(cx.listener(|this, event, window, cx| {
                this.release_editor_key(event, window, cx);
            }))
            .child(form)
    }
}
