use super::{Action, Browser, Container, ContainerId, Entry, Item, Row, TabId};
use crate::browser::style;
use crate::panel_layout::PanelIcon;

#[derive(PartialEq)]
enum Source<'a> {
    NoWebTabs,
    One(Option<&'a str>),
    Mixed,
}

fn common_source<'a>(mut ids: impl Iterator<Item = Option<&'a str>>) -> Source<'a> {
    let Some(first) = ids.next() else {
        return Source::NoWebTabs;
    };
    if ids.all(|id| id == first) {
        Source::One(first)
    } else {
        Source::Mixed
    }
}

impl Browser {
    fn selected_container(&self, tabs: &[TabId]) -> Source<'_> {
        common_source(
            tabs.iter()
                .filter(|id| !self.is_internal_tab(**id))
                .filter_map(|id| self.tabs.get(id).map(|tab| tab.container.as_deref())),
        )
    }

    pub(super) fn current_container_row(&self, tabs: &[TabId]) -> Option<Row> {
        if self.private {
            return None;
        }
        let (label, identity) = match self.selected_container(tabs) {
            Source::NoWebTabs => return None,
            Source::Mixed => ("Mixed containers".into(), None),
            Source::One(None) => ("No container".into(), None),
            Source::One(Some(id)) => {
                let identity = self.containers.find(id);
                let name = identity.map_or(id, |c| c.name.as_str());
                (format!("Container: {name}"), identity)
            }
        };
        Some(self.container_menu_row(label, identity, Entry::Info))
    }

    pub(super) fn container_destinations(
        &self,
        tabs: &[TabId],
        action: fn(Option<ContainerId>) -> Action,
    ) -> Vec<Row> {
        let source = self.selected_container(tabs);
        let unassigned =
            (source != Source::One(None)).then(|| Row::action("No container", action(None)));
        let named = self
            .menu_containers()
            .filter(|c| source != Source::One(Some(c.id.as_str())))
            .map(|c| {
                self.container_menu_row(
                    c.name.clone(),
                    Some(c),
                    Entry::Run(Some(action(Some(c.id.clone())))),
                )
            });
        unassigned.into_iter().chain(named).collect()
    }

    fn container_menu_row(
        &self,
        label: String,
        container: Option<&Container>,
        entry: Entry,
    ) -> Row {
        let icon = container
            .filter(|_| self.prefs.borrow().bool("menu.show_icons"))
            .map(|c| {
                (
                    PanelIcon::container_icon(&c.icon),
                    style::marker_color(c.color, style::is_dark()),
                )
            });
        Row::Item(Item {
            label: label.into(),
            color: None,
            icon,
            entry,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Source, common_source};

    fn source(ids: &[Option<&'static str>]) -> String {
        match common_source(ids.iter().copied()) {
            Source::NoWebTabs => "none".into(),
            Source::One(id) => format!("one {id:?}"),
            Source::Mixed => "mixed".into(),
        }
    }

    #[test]
    fn selected_tabs_share_a_container_only_when_every_tab_matches() {
        assert_eq!(source(&[]), "none");
        assert_eq!(source(&[None, None]), "one None");
        assert_eq!(source(&[Some("work"), Some("work")]), "one Some(\"work\")");
        assert_eq!(source(&[Some("work"), None]), "mixed");
        assert_eq!(source(&[Some("work"), Some("work"), Some("home")]), "mixed");
    }
}
