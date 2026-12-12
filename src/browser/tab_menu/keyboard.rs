use gpui_kit::{App, Context, Window};

use super::{Browser, Entry, Item, Menu, Row, Target};
use crate::tabs::Direction;

impl Browser {
    pub(super) fn entries_for_target(&self, target: Target, cx: &App) -> Option<Menu> {
        let menu = match target {
            Target::Page(target) => target.menu(),
            Target::Tab(tab) => {
                self.tab_menu_entries(&self.selection.menu_targets(&self.tree, tab), cx)?
            }
            #[cfg(feature = "panels")]
            Target::Panel(panel) => self.panel_menu_entries(panel),
            #[cfg(any(feature = "panels", feature = "containers"))]
            Target::NewTab(panel) => self.new_tab_menu_entries(panel),
            #[cfg(feature = "panels")]
            Target::Auxiliary(_) => self.auxiliary_menu_entries(),
            #[cfg(feature = "panels")]
            Target::AddPanel => self.add_panel_menu_entries(),
            #[cfg(not(feature = "panels"))]
            Target::Panel(_) | Target::Auxiliary(_) | Target::AddPanel => Menu {
                tools: Vec::new(),
                rows: Vec::new(),
            },
        };
        Some(menu)
    }

    pub(in crate::browser) fn activate_menu_choice(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(popup) = self.tab_menu.as_ref() else {
            return false;
        };
        let Some(menu) = self.entries_for_target(popup.target.clone(), cx) else {
            return true;
        };
        let (opened, current, selection) = menu.visible_menu(&popup.trail);
        match selection.and_then(|index| current.rows.get(index)) {
            Some(Row::Item(Item {
                entry: Entry::Run(Some(action)),
                ..
            })) => self.run_menu_action(action.clone(), window, cx),
            _ => self.highlight_menu_row(opened, current.next_choice(None, Direction::Next), cx),
        }
        true
    }

    pub(in crate::browser) fn step_menu_choice(
        &mut self,
        direction: Direction,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(popup) = self.tab_menu.as_ref() else {
            return false;
        };
        if let Some(menu) = self.entries_for_target(popup.target.clone(), cx) {
            let (opened, current, selected) = menu.visible_menu(&popup.trail);
            let next = current.next_choice(selected, direction);
            self.highlight_menu_row(opened, next, cx);
        }
        true
    }
}

impl Menu {
    fn visible_menu<'a>(&'a self, trail: &[usize]) -> (usize, &'a Menu, Option<usize>) {
        let mut opened = self;
        for (depth, &choice) in trail.iter().enumerate() {
            let Some((submenu, _)) = opened.submenu_at(choice) else {
                return (depth, opened, Some(choice));
            };
            opened = submenu;
        }
        (trail.len(), opened, None)
    }

    fn next_choice(&self, selected: Option<usize>, direction: Direction) -> Option<usize> {
        let choices: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                matches!(
                    row,
                    Row::Item(Item {
                        entry: Entry::Run(Some(_)) | Entry::Submenu(_),
                        ..
                    })
                )
                .then_some(index)
            })
            .collect();
        let current =
            selected.and_then(|selection| choices.iter().position(|&index| index == selection));
        let next = match current {
            Some(index) => direction.adjacent(index, choices.len(), true),
            None => direction.edge(choices.len()),
        }?;
        Some(choices[next])
    }
}

#[cfg(test)]
mod tests {
    use super::{Direction, Menu, Row};
    use crate::browser::tab_menu::Action;

    #[test]
    fn keyboard_menu_skips_unavailable_rows_and_can_enter_an_open_submenu() {
        let menu = Menu {
            tools: vec![],
            rows: vec![
                Row::Separator,
                Row::conditional("Unload", false, Action::Unload),
                Row::action("Close", Action::Close),
                Row::submenu(
                    "Additional",
                    vec![Row::Separator, Row::action("Unload", Action::Unload)],
                ),
            ],
        };
        assert_eq!(menu.next_choice(None, Direction::Next), Some(2));
        assert_eq!(menu.next_choice(Some(2), Direction::Previous), Some(3));
        let (depth, submenu, selected) = menu.visible_menu(&[3]);
        assert_eq!(depth, 1);
        assert_eq!(submenu.next_choice(selected, Direction::Next), Some(1));
    }
}
