//! The Appearance page: the highlight and the size of Browser's own controls.

use gpui_widgets::{INTERFACE_SIZES, Palette, group, highlight_row, interface_size_row};

use super::*;
use crate::prefs::appearance::{HIGHLIGHT, HIGHLIGHT_BLUE, HIGHLIGHT_SYSTEM, INTERFACE_SIZE};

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
            [HIGHLIGHT, INTERFACE_SIZE].into_iter().filter_map(|name| {
                let error = self.errors.get(name)?.clone();
                Some(error_text().child(error))
            }),
        )
    }
}
