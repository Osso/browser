//! Deterministic operation sequences checked against panel-layout invariants.

use std::collections::HashSet;

use super::{AuxiliaryPanel, AuxiliaryPanelKind, MoveRule, NewTabButton, Panel, PanelLayout};
use crate::tabs::PanelId;

const SEEDS: u64 = 1024;
const STEPS: usize = 40;
const ROUND_TRIP_INTERVAL: usize = 10;
const MISSING: PanelId = PanelId::MAX;
const CONTAINERS: [&str; 3] = ["", "work", "personal"];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }

    fn pick(&mut self, ids: &[PanelId]) -> PanelId {
        ids.get(self.below(ids.len())).copied().unwrap_or(MISSING)
    }
}

#[derive(Debug)]
enum Operation {
    Insert,
    RemoveTabs(PanelId),
    Restore(PanelId),
    SaveAuxiliary(PanelId, AuxiliaryPanelKind),
    RemoveAuxiliary(PanelId),
    ConvertToBookmarks(PanelId),
    ConvertToTabs(PanelId),
    Reorder(PanelId, PanelId),
    EditTabs(PanelId, bool),
    AssignContainer(PanelId, &'static str),
    ClearContainer(&'static str),
    SetExcludedDestination(PanelId, Option<PanelId>),
}

impl Operation {
    fn apply(&self, layout: &mut PanelLayout) -> Result<(), String> {
        match *self {
            Self::Insert => {
                layout.insert(Panel::default());
            }
            Self::RemoveTabs(id) => {
                let exists = layout.find(id).is_some() && layout.panels().len() > 1;
                layout.remove(id);
                if !exists {
                    return Err("no removable tab panel".into());
                }
            }
            Self::Restore(id) => {
                layout.restore_missing_panel(Panel {
                    id,
                    ..Panel::default()
                })?;
            }
            Self::SaveAuxiliary(id, kind) => save_auxiliary(layout, id, kind),
            Self::RemoveAuxiliary(id) => layout.remove_auxiliary(id),
            Self::ConvertToBookmarks(id) => layout.replace_tabs_with_bookmarks(
                id,
                AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks),
            )?,
            Self::ConvertToTabs(id) => convert_to_tabs(layout, id)?,
            Self::Reorder(source, target) => layout.reorder(source, target),
            Self::EditTabs(..) | Self::AssignContainer(..) | Self::SetExcludedDestination(..) => {
                self.edit_tabs(layout)?;
            }
            Self::ClearContainer(container) => layout.clear_container(container),
        }
        Ok(())
    }

    fn edit_tabs(&self, layout: &mut PanelLayout) -> Result<(), String> {
        let id = match *self {
            Self::EditTabs(id, _)
            | Self::AssignContainer(id, _)
            | Self::SetExcludedDestination(id, _) => id,
            _ => unreachable!(),
        };
        let Some(mut panel) = layout.find(id).cloned() else {
            layout.update(Panel {
                id,
                ..Panel::default()
            });
            return Err("no tab panel to edit".into());
        };
        match *self {
            Self::EditTabs(_, locked) => {
                panel.name = format!("Edited {id}");
                panel.locked_panel = locked;
                panel.no_empty = !locked;
            }
            Self::AssignContainer(_, container) => assign_container(&mut panel, container),
            Self::SetExcludedDestination(_, destination) => panel.move_excluded_to = destination,
            _ => unreachable!(),
        }
        layout.update(panel);
        Ok(())
    }
}

fn save_auxiliary(layout: &mut PanelLayout, id: PanelId, kind: AuxiliaryPanelKind) {
    let mut panel = layout
        .find_auxiliary(id)
        .cloned()
        .unwrap_or_else(|| AuxiliaryPanel::new(kind));
    panel.hidden = !panel.hidden;
    panel.name = format!("{} edited", panel.name);
    layout.save_auxiliary(panel);
}

fn convert_to_tabs(layout: &mut PanelLayout, id: PanelId) -> Result<(), String> {
    let saved = layout
        .find_auxiliary(id)
        .and_then(|panel| panel.source_tabs.clone());
    let tabs = saved.unwrap_or_else(|| Panel {
        id,
        ..Panel::default()
    });
    layout.replace_bookmarks_with_tabs(tabs)
}

fn assign_container(panel: &mut Panel, container: &str) {
    let assigned = Some(container.to_owned());
    panel.default_container = assigned.clone();
    panel.drop_container = assigned.clone();
    panel.move_rules = vec![MoveRule {
        url: "example.org".into(),
        container: assigned.clone(),
        ..MoveRule::default()
    }];
    panel.new_tab_buttons = vec![NewTabButton {
        url: Some("https://example.org/".into()),
        container: assigned,
    }];
}

struct Fuzz {
    layout: PanelLayout,
    rng: Rng,
    issued: HashSet<PanelId>,
}

impl Fuzz {
    fn new(seed: u64) -> Self {
        let layout = PanelLayout::default();
        let issued = layout.expanded_nav_ids().into_iter().collect();
        Self {
            layout,
            rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            issued,
        }
    }

    fn operation(&mut self) -> Operation {
        let tabs: Vec<_> = self.layout.panels().iter().map(|panel| panel.id).collect();
        let auxiliary: Vec<_> = self
            .layout
            .auxiliary_panels()
            .iter()
            .map(|panel| panel.id)
            .collect();
        let ids = self.layout.expanded_nav_ids();
        let tab = self.rng.pick(&tabs);
        let aux = self.rng.pick(&auxiliary);
        let target = self.rng.pick(&ids);
        let container = CONTAINERS[self.rng.below(CONTAINERS.len())];
        match self.rng.below(12) {
            0 => Operation::Insert,
            1 => Operation::RemoveTabs(if self.rng.below(4) == 0 { target } else { tab }),
            2 => Operation::Restore(self.restore_id(&ids)),
            3 => Operation::SaveAuxiliary(
                if self.rng.below(2) == 0 { aux } else { MISSING },
                self.auxiliary_kind(),
            ),
            4 => Operation::RemoveAuxiliary(aux),
            5 => Operation::ConvertToBookmarks(target),
            6 => Operation::ConvertToTabs(if self.rng.below(4) == 0 { tab } else { aux }),
            7 => Operation::Reorder(tab, target),
            8 => Operation::EditTabs(target, self.rng.below(2) == 0),
            9 => Operation::AssignContainer(tab, container),
            10 => Operation::ClearContainer(container),
            _ => Operation::SetExcludedDestination(tab, (self.rng.below(3) != 0).then_some(target)),
        }
    }

    fn auxiliary_kind(&mut self) -> AuxiliaryPanelKind {
        [AuxiliaryPanelKind::Bookmarks, AuxiliaryPanelKind::History][self.rng.below(2)]
    }

    fn restore_id(&mut self, ids: &[PanelId]) -> PanelId {
        match self.rng.below(4) {
            0 => MISSING,
            1 => self.rng.pick(ids),
            // Explicit snapshot restoration may intentionally restore a removed ID.
            // For allocator checks, use a previously unissued saved identity instead.
            _ => self.issued.iter().max().copied().unwrap_or(0) + 3,
        }
    }

    fn check_step(&mut self, operation: &Operation, step: usize) -> Result<(), String> {
        let before = self.layout.clone();
        let result = operation.apply(&mut self.layout);
        if let Err(error) = result {
            if self.layout != before {
                return Err(format!("failed operation changed layout: {error}"));
            }
        }
        self.layout.validate()?;
        self.check_new_ids(&before)?;
        check_references(&self.layout)?;
        if step % ROUND_TRIP_INTERVAL == 0 {
            check_round_trip(&self.layout)?;
        }
        Ok(())
    }

    fn check_new_ids(&mut self, before: &PanelLayout) -> Result<(), String> {
        let previous: HashSet<_> = before.expanded_nav_ids().into_iter().collect();
        for id in self.layout.expanded_nav_ids() {
            if !previous.contains(&id) && !self.issued.insert(id) {
                return Err(format!("reused removed panel ID {id}"));
            }
        }
        Ok(())
    }
}

fn check_references(layout: &PanelLayout) -> Result<(), String> {
    let ids: HashSet<_> = layout.expanded_nav_ids().into_iter().collect();
    for panel in layout.panels() {
        check_destination(panel, &ids)?;
    }
    for panel in layout.auxiliary_panels() {
        if let Some(source) = &panel.source_tabs {
            if source.id != panel.id {
                return Err(format!(
                    "converted panel {} has source {}",
                    panel.id, source.id
                ));
            }
            check_destination(source, &ids)?;
        }
    }
    Ok(())
}

fn check_destination(panel: &Panel, ids: &HashSet<PanelId>) -> Result<(), String> {
    if let Some(destination) = panel.move_excluded_to {
        if !ids.contains(&destination) {
            return Err(format!(
                "panel {} references removed destination {destination}",
                panel.id
            ));
        }
    }
    Ok(())
}

fn check_round_trip(layout: &PanelLayout) -> Result<(), String> {
    let encoded = toml::to_string(layout).map_err(|error| error.to_string())?;
    let decoded: PanelLayout = toml::from_str(&encoded).map_err(|error| error.to_string())?;
    if &decoded != layout {
        return Err(format!("TOML round-trip changed layout:\n{encoded}"));
    }
    Ok(())
}

#[test]
fn random_operation_sequences_keep_panel_layout_invariants() {
    for seed in 1..=SEEDS {
        let mut fuzz = Fuzz::new(seed);
        let mut log = Vec::new();
        for step in 1..=STEPS {
            let operation = fuzz.operation();
            log.push(format!("{step}: {operation:?}"));
            if let Err(problem) = fuzz.check_step(&operation, step) {
                panic!("seed {seed}: {problem}\n{}", log.join("\n"));
            }
        }
    }
}
