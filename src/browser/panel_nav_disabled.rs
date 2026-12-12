//! The flat sidebar has no footer or navigation bar.

use super::Browser;
use gpui_kit::{Pixels, px};

impl Browser {
    pub(super) fn sidebar_footer_height(&self) -> Pixels {
        px(0.)
    }
}
