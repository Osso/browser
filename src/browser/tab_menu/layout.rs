use std::collections::HashMap;

use super::{Action, Browser, Entry, Menu, Row, Tool};
use crate::prefs::menu::{LayoutEntry, read_layout};

pub(super) type NamedRow = (&'static str, Row);
pub(super) type NamedTool = (&'static str, Tool);

impl Browser {
    pub(super) fn build_tab_context_menu(
        &self,
        pref: &'static str,
        tools: Vec<NamedTool>,
        rows: impl IntoIterator<Item = NamedRow>,
    ) -> Menu {
        let prefs = self.prefs.borrow();
        let layout =
            read_layout(pref, prefs.str(pref)).expect("menu layout preference is validated");
        let show_icons = prefs.bool("menu.show_icons");
        let show_disabled = prefs.bool("menu.show_disabled");
        let mut available: HashMap<_, _> = rows.into_iter().collect();
        available.insert(
            "edit_layout",
            Row::action("Edit menu layout…", Action::EditMenu(pref)),
        );
        let tools = distribute_tools(&layout, tools, &mut available);
        let tools = if show_icons {
            tools
        } else {
            move_tools_to_submenu(tools, &mut available)
        };
        let mut rows = arrange_layout(layout, &mut available);
        prepare_menu_rows(&mut rows, show_disabled, show_icons);
        let tools = tools
            .into_iter()
            .filter(|tool| show_disabled || tool.action.is_some())
            .collect();
        Menu { tools, rows }
    }
}

fn distribute_tools(
    layout: &[LayoutEntry],
    tools: Vec<NamedTool>,
    available: &mut HashMap<&'static str, Row>,
) -> Vec<Tool> {
    let grouped = has_action(layout, "tools");
    let mut header = Vec::new();
    for (key, tool) in tools {
        if has_action(layout, key) {
            available.insert(key, tool.into_row());
        } else if grouped {
            header.push(tool);
        }
    }
    header
}

fn has_action(layout: &[LayoutEntry], key: &str) -> bool {
    layout.iter().any(|entry| match entry {
        LayoutEntry::Action(action) => action == key,
        LayoutEntry::Submenu { items, .. } => has_action(items, key),
    })
}

fn move_tools_to_submenu(
    tools: Vec<Tool>,
    available: &mut HashMap<&'static str, Row>,
) -> Vec<Tool> {
    let rows = tools.into_iter().map(Tool::into_row).collect();
    available.insert("tools", Row::submenu("Quick actions", rows));
    Vec::new()
}

fn arrange_layout(layout: Vec<LayoutEntry>, available: &mut HashMap<&str, Row>) -> Vec<Row> {
    layout
        .into_iter()
        .filter_map(|entry| match entry {
            LayoutEntry::Action(key) if key == "-" => Some(Row::Separator),
            LayoutEntry::Action(key) => available.remove(key.as_str()),
            LayoutEntry::Submenu { name, items } => {
                Some(Row::submenu(name, arrange_layout(items, available)))
            }
        })
        .collect()
}

fn prepare_menu_rows(rows: &mut Vec<Row>, show_disabled: bool, show_icons: bool) {
    rows.retain_mut(|row| match row {
        Row::Item(item) => {
            if !show_icons {
                item.color = None;
            }
            match &mut item.entry {
                #[cfg(feature = "containers")]
                Entry::Info => true,
                Entry::Run(action) => show_disabled || action.is_some(),
                Entry::Submenu(menu) => {
                    prepare_menu_rows(&mut menu.rows, show_disabled, show_icons);
                    !menu.rows.is_empty()
                }
            }
        }
        Row::Separator => true,
    });
    rows.dedup_by(|right, left| matches!((right, left), (Row::Separator, Row::Separator)));
    if matches!(rows.first(), Some(Row::Separator)) {
        rows.remove(0);
    }
    if matches!(rows.last(), Some(Row::Separator)) {
        rows.pop();
    }
}

impl Tool {
    fn into_row(self) -> Row {
        Row::run(self.label, self.action)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::{Item, Menu, tab_tools};
    use super::{
        Action, Entry, Row, arrange_layout, distribute_tools, move_tools_to_submenu,
        prepare_menu_rows,
    };
    use crate::prefs::menu::{LayoutEntry, TAB_LAYOUT, read_layout};

    fn item(label: &'static str, color: Option<u32>, entry: Entry) -> Row {
        Row::Item(Item {
            label: label.into(),
            color,
            icon: None,
            entry,
        })
    }

    /// Labels with `#` for a kept color and `-` for separators.
    fn describe(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Item(item) if item.color.is_some() => format!("{}#", item.label),
                Row::Item(item) => item.label.to_string(),
                Row::Separator => "-".into(),
            })
            .collect()
    }

    #[test]
    fn layout_tools_become_rows_and_the_rest_fill_the_header_only_when_placed() {
        let layout = vec![
            LayoutEntry::Action("tools".into()),
            LayoutEntry::Submenu {
                name: "Page".into(),
                items: vec![LayoutEntry::Action("reload".into())],
            },
        ];
        let mut available = HashMap::new();
        let header = distribute_tools(&layout, tab_tools(true, false), &mut available);
        let labels: Vec<_> = header.iter().map(|tool| tool.label).collect();
        #[cfg(feature = "bookmarks")]
        assert_eq!(labels, ["Undo close tab", "Mute", "Add to bookmarks"]);
        #[cfg(not(feature = "bookmarks"))]
        assert_eq!(labels, ["Undo close tab", "Mute"]);
        assert_eq!(available.keys().copied().collect::<Vec<_>>(), ["reload"]);

        // Without a "tools" entry, unplaced tools are not shown at all.
        let layout = vec![LayoutEntry::Action("close".into())];
        let mut available = HashMap::new();
        assert!(distribute_tools(&layout, tab_tools(true, false), &mut available).is_empty());
        assert!(available.is_empty());
    }

    #[test]
    fn hidden_tool_icons_move_into_a_quick_actions_row_in_tool_order() {
        let tools = tab_tools(true, false);
        let labels: Vec<_> = tools.iter().map(|(_, tool)| tool.label).collect();
        let mut available = HashMap::new();
        assert!(
            move_tools_to_submenu(
                tools.into_iter().map(|(_, tool)| tool).collect(),
                &mut available
            )
            .is_empty()
        );
        let Some(Row::Item(quick)) = available.remove("tools") else {
            panic!("quick actions row is missing")
        };
        assert_eq!(quick.label.as_ref(), "Quick actions");
        let Entry::Submenu(menu) = quick.entry else {
            panic!("quick actions is not a submenu")
        };
        assert_eq!(describe(&menu.rows), labels);
        assert!(available.is_empty());
    }

    #[test]
    fn prepared_rows_drop_hidden_items_empty_submenus_and_stray_separators() {
        let rows = || {
            let disabled = || item("Off", None, Entry::Run(None));
            vec![
                Row::Separator,
                item("Blue", Some(1), Entry::Run(Some(Action::Reload))),
                Row::Separator,
                Row::Separator,
                disabled(),
                Row::Separator,
                item(
                    "Nested",
                    None,
                    Entry::Submenu(Menu {
                        tools: Vec::new(),
                        rows: vec![disabled()],
                    }),
                ),
                #[cfg(feature = "containers")]
                item("Info", None, Entry::Info),
                Row::Separator,
            ]
        };
        let mut hidden = rows();
        prepare_menu_rows(&mut hidden, false, false);
        assert_eq!(
            describe(&hidden),
            [
                "Blue",
                #[cfg(feature = "containers")]
                "-",
                #[cfg(feature = "containers")]
                "Info"
            ]
        );
        let mut shown = rows();
        prepare_menu_rows(&mut shown, true, true);
        assert_eq!(
            describe(&shown),
            [
                "Blue#",
                "-",
                "Off",
                "-",
                "Nested",
                #[cfg(feature = "containers")]
                "Info",
            ]
        );
    }

    #[test]
    fn customized_menu_orders_actions_and_hides_unavailable_rows() {
        let layout = read_layout(
            TAB_LAYOUT,
            r#"["close","-",{"name":"Save","items":["copy_titles","duplicate"]},"pin"]"#,
        )
        .unwrap();
        let mut rows = HashMap::from([
            ("close", Row::action("Close", Action::Close)),
            ("pin", Row::conditional("Pin", false, Action::Pin(true))),
            ("duplicate", Row::action("Duplicate", Action::Duplicate)),
            (
                "copy_titles",
                Row::action("Copy title", Action::Copy(super::super::CopyField::Title)),
            ),
            ("unload", Row::action("Unload", Action::Unload)),
        ]);
        let mut menu = arrange_layout(layout, &mut rows);
        prepare_menu_rows(&mut menu, false, true);
        let [Row::Item(close), Row::Separator, Row::Item(save)] = menu.as_slice() else {
            panic!("incorrect visible rows")
        };
        assert_eq!(close.label.as_ref(), "Close");
        assert_eq!(save.label.as_ref(), "Save");
        let Entry::Submenu(save) = &save.entry else {
            panic!("Save is not a submenu")
        };
        let [Row::Item(copy), Row::Item(duplicate)] = save.rows.as_slice() else {
            panic!("incorrect submenu rows")
        };
        assert_eq!(copy.label.as_ref(), "Copy title");
        assert_eq!(duplicate.label.as_ref(), "Duplicate");
    }
}
