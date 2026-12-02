//! Opt in to one selected tab from the startup restore. Saved IDs are window-local.
use crate::session::WindowSession;
use anyhow::{Context, Result, ensure};

pub(crate) struct Grant {
    pub(crate) saved_id: u64,
    pub(crate) origin: String,
}

impl Grant {
    pub(crate) fn from_args(args: impl IntoIterator<Item = String>) -> Result<Option<Self>> {
        let mut args = args.into_iter();
        let mut grant = None;
        while let Some(arg) = args.next() {
            if arg != "--share-tab" {
                continue;
            }
            ensure!(grant.is_none(), "duplicate --share-tab");
            let saved_id = args.next().context("expected saved tab ID")?.parse()?;
            let origin = args
                .next()
                .context("expected exact origin after saved tab ID")?;
            ensure!(
                crate::enpass::origin_of(&origin).as_deref() == Some(&origin),
                "expected an HTTPS or localhost origin, without a path"
            );
            grant = Some(Self { saved_id, origin });
        }
        Ok(grant)
    }

    pub(crate) fn window_index(&self, windows: &[WindowSession]) -> Result<usize> {
        let mut matches = windows.iter().enumerate().filter(|(_, window)| {
            window.active_tab == Some(self.saved_id)
                && window
                    .tabs
                    .iter()
                    .filter(|tab| tab.id == self.saved_id)
                    .count()
                    == 1
                && window.tabs.iter().any(|tab| {
                    tab.id == self.saved_id
                        && crate::enpass::origin_of(&tab.url).as_deref() == Some(&self.origin)
                })
        });
        let (index, _) = matches
            .next()
            .context("shared tab is not selected at the approved origin in the saved session")?;
        ensure!(
            matches.next().is_none(),
            "shared tab matches multiple restored windows"
        );
        Ok(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::TabSession;
    #[test]
    fn matches_only_the_selected_saved_tab_at_the_exact_origin() {
        let grant =
            Grant::from_args(["--share-tab", "9", "https://accounts.google.com"].map(String::from))
                .unwrap()
                .unwrap();
        let mut window = WindowSession {
            active_panel: "tabs".into(),
            active_tab: Some(9),
            panels: vec![],
            tabs: vec![TabSession {
                id: 9,
                url: "https://accounts.google.com/example".into(),
                ..Default::default()
            }],
        };
        assert_eq!(grant.window_index(&[window.clone()]).unwrap(), 0);
        assert!(
            grant
                .window_index(&[window.clone(), window.clone()])
                .is_err()
        );
        window.active_tab = Some(10);
        assert!(grant.window_index(&[window.clone()]).is_err());
        window.active_tab = Some(9);
        window.tabs[0].url = "https://accounts.google.com.other.test/".into();
        assert!(grant.window_index(&[window]).is_err());
    }
}
