//! Exercise the undo stack and tree together, using independent saved parent/ID records.

use std::collections::{HashMap, HashSet};

use super::{CloseEntry, ClosedTab, ClosedTabs};
use crate::engine::TabId;
use crate::tabs::{
    CloseChildren, ClosePolicy, ClosedPosition, PanelId, Placement, TabTree, Zone, drop_target,
};

const SEEDS: u64 = 1000;
const STEPS: i64 = 40;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn coin(&mut self) -> bool {
        self.below(2) == 0
    }
}

#[derive(Clone, Copy, Debug)]
struct Saved {
    id: TabId,
    panel: PanelId,
    parent: Option<TabId>,
    pinned: bool,
}

type ExpectedEntry = (i64, Vec<Saved>);

struct Fuzz {
    rng: Rng,
    tree: TabTree,
    stack: ClosedTabs,
    expected: Vec<ExpectedEntry>,
    next_id: TabId,
    log: Vec<String>,
}

impl Fuzz {
    fn new(seed: u64) -> Self {
        Self {
            rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            tree: TabTree::new(),
            stack: ClosedTabs::default(),
            expected: Vec::new(),
            next_id: 0,
            log: Vec::new(),
        }
    }

    fn allocate_id(&mut self) -> TabId {
        self.next_id += 1;
        self.next_id
    }

    fn step(&mut self, time: i64) -> Result<(), String> {
        let ids: Vec<_> = self.tree.ordered_ids().collect();
        if ids.is_empty() {
            if self.rng.coin() && !self.expected.is_empty() {
                return self.restore();
            }
            self.insert(0);
            return Ok(());
        }
        let id = ids[self.rng.below(ids.len())];
        match self.rng.below(12) {
            0..=3 => self.insert(id),
            4..=6 => self.close(id, time),
            7 | 8 => return self.restore(),
            9 => self.fold(id),
            10 => self.pin(id),
            _ => self.move_branch(id),
        }
        Ok(())
    }

    fn insert(&mut self, opener: TabId) {
        let panel = if self.rng.coin() {
            self.tree.panel(opener).unwrap_or(0)
        } else {
            self.rng.below(2)
        };
        let placement = [
            Placement::PanelStart,
            Placement::PanelEnd,
            Placement::BeforeOpener(opener),
            Placement::AfterOpenerBranch(opener),
            Placement::FirstChildOf(opener),
            Placement::LastChildOf(opener),
        ][self.rng.below(6)];
        let id = self.allocate_id();
        self.log
            .push(format!("insert({id}, {panel}, {placement:?})"));
        self.tree.insert(id, panel, placement);
    }

    fn fold(&mut self, id: TabId) {
        let folded = !self.tree.is_folded(id);
        self.log.push(format!("fold({id}, {folded})"));
        self.tree.set_folded(id, folded);
    }

    fn pin(&mut self, id: TabId) {
        let pinned = !self.tree.is_pinned(id);
        self.log.push(format!("pin({id}, {pinned})"));
        self.tree.set_pinned(id, pinned);
    }

    fn move_branch(&mut self, id: TabId) {
        let panel = self.rng.below(2);
        let rows = self.tree.rows(panel);
        let drop = if rows.is_empty() {
            crate::tabs::Drop {
                panel,
                parent: None,
                before: None,
            }
        } else {
            let row = self.rng.below(rows.len());
            let zone = [Zone::Before, Zone::Inside, Zone::After][self.rng.below(3)];
            drop_target(&rows, row, zone, 0)
        };
        self.log.push(format!("move_branch({id}, {drop:?})"));
        self.tree.move_branch(id, drop);
    }

    fn close(&mut self, id: TabId, time: i64) {
        let (children, mode) = [
            (CloseChildren::All, "All"),
            (CloseChildren::Folded, "Folded"),
            (CloseChildren::None, "None"),
        ][self.rng.below(3)];
        let policy = ClosePolicy {
            children,
            promote_first_child: self.rng.coin(),
            ..ClosePolicy::default()
        };
        let plan = self.tree.plan_close(id, policy).unwrap();
        self.log.push(format!(
            "close({id}, {mode}, promote={}) -> {:?}",
            policy.promote_first_child, plan.doomed
        ));
        let doomed: HashSet<_> = plan.doomed.iter().copied().collect();
        self.remember_close(time, &doomed);
        self.tree.remove(plan);
    }

    fn remember_close(&mut self, time: i64, doomed: &HashSet<TabId>) {
        let expected = self
            .tree
            .ordered_ids()
            .filter(|id| doomed.contains(id))
            .map(|id| Saved {
                id,
                panel: self.tree.panel(id).unwrap(),
                parent: self.tree.parent_tab(id),
                pinned: self.tree.is_pinned(id),
            })
            .collect();
        self.expected.push((time, expected));
        let tabs = self
            .tree
            .closed_positions_in_tree_order(doomed)
            .map(snapshot)
            .collect();
        self.stack.push(CloseEntry {
            closed_at: time,
            tabs,
        });
    }

    fn choose_restore(&mut self) -> Vec<Saved> {
        let Some((_, tabs)) = self.expected.last() else {
            return Vec::new();
        };
        if self.rng.coin() {
            return tabs.clone();
        }
        let required = self.rng.below(tabs.len());
        tabs.iter()
            .enumerate()
            .filter(|(index, _)| *index == required || self.rng.coin())
            .map(|(_, tab)| *tab)
            .collect()
    }

    fn restore(&mut self) -> Result<(), String> {
        let selected = self.choose_restore();
        let pairs: Vec<_> = selected
            .iter()
            .map(|tab| (tab.id, self.allocate_id()))
            .collect();
        self.log.push(format!("restore({pairs:?})"));
        if selected.is_empty() {
            return Ok(());
        }
        let replacements: HashMap<_, _> = pairs.iter().copied().collect();
        let ids: Vec<_> = selected.iter().map(|tab| tab.id).collect();
        let snapshots = self.stack.snapshots_for_ids(&ids);
        if !snapshots.iter().map(|tab| tab.position.id).eq(ids) {
            return Err("restored snapshots differ from the selected rows".into());
        }
        for (tab, saved) in snapshots.iter().zip(selected) {
            self.restore_tab(tab, saved, &replacements)?;
        }
        for tab in snapshots {
            self.tree
                .set_folded(replacements[&tab.position.id], tab.position.folded);
        }
        self.stack.restore(&replacements);
        self.update_expected(&replacements);
        Ok(())
    }

    fn restore_tab(
        &mut self,
        tab: &ClosedTab,
        saved: Saved,
        replacements: &HashMap<TabId, TabId>,
    ) -> Result<(), String> {
        let id = replacements[&saved.id];
        let mut position = tab.position;
        position.remap_anchors(replacements);
        let parent = remap(saved.parent, replacements).filter(|&parent| {
            self.tree.panel(parent) == Some(saved.panel) && !self.tree.is_pinned(parent)
        });
        self.tree.insert(id, position.panel, Placement::PanelEnd);
        self.tree.restore_position(id, position, None);
        if self.tree.panel(id) != Some(saved.panel) || self.tree.is_pinned(id) != saved.pinned {
            return Err(format!(
                "restored tab {id} changed panel or pin state: {saved:?}"
            ));
        }
        if self.tree.parent_tab(id) != parent {
            return Err(format!(
                "restored tab {id} has parent {:?}, expected {parent:?}",
                self.tree.parent_tab(id)
            ));
        }
        Ok(())
    }

    fn update_expected(&mut self, replacements: &HashMap<TabId, TabId>) {
        for (_, tabs) in &mut self.expected {
            tabs.retain(|tab| !replacements.contains_key(&tab.id));
            for tab in tabs {
                tab.parent = remap(tab.parent, replacements);
            }
        }
        self.expected.retain(|(_, tabs)| !tabs.is_empty());
    }

    fn check_stack(&self) -> Result<(), String> {
        let actual: Vec<_> = self
            .stack
            .list()
            .map(|entry| {
                let ids: Vec<_> = entry.tabs.iter().map(|tab| tab.position.id).collect();
                (entry.closed_at, ids)
            })
            .collect();
        let expected: Vec<_> = self
            .expected
            .iter()
            .rev()
            .map(|(time, tabs)| (*time, tabs.iter().map(|tab| tab.id).collect::<Vec<_>>()))
            .collect();
        if actual != expected {
            return Err(format!("undo stack {actual:?}, expected {expected:?}"));
        }
        if let Some(id) = actual
            .iter()
            .flat_map(|(_, ids)| ids)
            .find(|&&id| self.tree.panel(id).is_some())
        {
            return Err(format!("closed tab {id} is still live"));
        }
        Ok(())
    }
}

fn remap(id: Option<TabId>, replacements: &HashMap<TabId, TabId>) -> Option<TabId> {
    id.map(|id| replacements.get(&id).copied().unwrap_or(id))
}

fn snapshot(position: ClosedPosition) -> ClosedTab {
    ClosedTab {
        position,
        title: format!("Tab {}", position.id).into(),
        custom_title: None,
        url: format!("https://notes.test/{}", position.id),
        container: None,
        favicon: None,
        history: None,
        session_storage: None,
    }
}

/// Same preorder and pin invariants as tabs/invariant_fuzz.rs, using the public tree API.
/// This test never configures a depth limit.
fn violation(tree: &TabTree) -> Option<String> {
    let mut seen = HashSet::new();
    let mut pins_done = false;
    let mut ancestors = Vec::new();
    for id in tree.ordered_ids() {
        if !seen.insert(id) {
            return Some(format!("duplicate tab {id}"));
        }
        if let Some(problem) = node_violation(tree, id, pins_done) {
            return Some(problem);
        }
        if tree.is_pinned(id) {
            continue;
        }
        pins_done = true;
        let parent = tree.parent_tab(id);
        while ancestors
            .last()
            .is_some_and(|&ancestor| Some(ancestor) != parent)
        {
            ancestors.pop();
        }
        if let Some(problem) = parent_violation(tree, id, parent, &ancestors) {
            return Some(problem);
        }
        ancestors.push(id);
    }
    None
}

fn node_violation(tree: &TabTree, id: TabId, pins_done: bool) -> Option<String> {
    if tree.is_folded(id) && !tree.is_parent(id) {
        return Some(format!("folded leaf {id}"));
    }
    let misplaced_pin = pins_done || tree.parent_tab(id).is_some();
    (tree.is_pinned(id) && misplaced_pin).then(|| format!("pin {id} is not a leading root"))
}

fn parent_violation(
    tree: &TabTree,
    id: TabId,
    parent: Option<TabId>,
    ancestors: &[TabId],
) -> Option<String> {
    let parent = parent?;
    (ancestors.last() != Some(&parent) || tree.panel(parent) != tree.panel(id))
        .then(|| format!("tab {id} is outside its parent's branch or panel"))
}

#[test]
fn random_close_restore_sequences_preserve_tree_and_undo_stack() {
    for seed in 1..=SEEDS {
        let mut fuzz = Fuzz::new(seed);
        for step in 1..=STEPS {
            let result = fuzz
                .step(step)
                .and_then(|()| fuzz.check_stack())
                .and_then(|()| violation(&fuzz.tree).map_or(Ok(()), Err));
            if let Err(problem) = result {
                panic!(
                    "seed {seed}, step {step}: {problem}\n{}",
                    fuzz.log.join("\n")
                );
            }
        }
    }
}
