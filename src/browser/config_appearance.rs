//! The Appearance page: the color scheme, the highlight and the size of Browser's own controls.

use gpui_widgets::{
    INTERFACE_SIZES, Palette, group, highlight_row, interface_size_row, row, segmented,
};

use super::*;
use crate::prefs::appearance::{
    COLOR_SCHEME, DARK, HIGHLIGHT, HIGHLIGHT_BLUE, HIGHLIGHT_SYSTEM, INTERFACE_SIZE, LIGHT, SYSTEM,
};

impl ConfigPage {
    pub(super) fn render_appearance(&self, cx: &mut Context<Self>) -> Div {
        let p = Palette::of(cx);
        let (highlight, size) = {
            let prefs = self.prefs.borrow();
            let highlight = match prefs.str(HIGHLIGHT) {
                HIGHLIGHT_BLUE => HIGHLIGHT_BLUE,
                _ => HIGHLIGHT_SYSTEM,
            };
            (highlight, prefs.int(INTERFACE_SIZE))
        };
        let options = [
            (
                HIGHLIGHT_SYSTEM,
                "System".into(),
                style::system_accent().into(),
            ),
            (HIGHLIGHT_BLUE, "Blue".into(), style::blue_accent().into()),
        ];
        let highlight_page = cx.entity();
        let size_page = cx.entity();
        let rows = vec![
            self.render_color_scheme(&p, cx),
            highlight_row(
                &p,
                "System follows the Noctalia colors.",
                options,
                highlight,
                move |choice, window, cx| {
                    highlight_page.update(cx, |page, cx| {
                        page.set(HIGHLIGHT, PrefValue::Str(choice.into()), window, cx);
                    });
                },
            ),
            interface_size_row(
                &p,
                &INTERFACE_SIZES,
                u16::try_from(size).expect("the preference is 70 to 130"),
                style::text_scale() as f32,
                move |size, window, cx| {
                    size_page.update(cx, |page, cx| {
                        page.set(INTERFACE_SIZE, PrefValue::Int(size.into()), window, cx);
                    });
                },
            ),
        ];
        v_flex().gap_3().child(group(&p, None, rows)).children(
            [COLOR_SCHEME, HIGHLIGHT, INTERFACE_SIZE]
                .into_iter()
                .filter_map(|name| {
                    let error = self.errors.get(name)?.clone();
                    Some(error_text().child(error))
                }),
        )
    }

    fn render_color_scheme(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let choices = [(SYSTEM, "System"), (LIGHT, "Light"), (DARK, "Dark")];
        let chosen = self.prefs.borrow().str(COLOR_SCHEME).to_owned();
        let (picked, _) = choices
            .into_iter()
            .find(|(choice, _)| *choice == chosen)
            .unwrap_or(choices[0]);
        let page = cx.entity();
        let control = segmented(
            "color-scheme",
            p,
            choices.map(|(choice, label)| (choice, label.into())),
            picked,
            move |choice, window, cx| {
                page.update(cx, |page, cx| {
                    page.set(COLOR_SCHEME, PrefValue::Str(choice.into()), window, cx);
                });
            },
        );
        row(
            p,
            "Theme",
            "System follows the desktop. Websites always do.",
            control,
        )
    }
}
