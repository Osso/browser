use super::{Browser, PanelId};
use crate::panel_layout::AuxiliaryPanel;

impl Browser {
    pub(in crate::browser) fn active_auxiliary_panel(&self) -> Option<AuxiliaryPanel> {
        None
    }

    pub(in crate::browser) fn panel_picker_open(&self) -> bool {
        false
    }
}
