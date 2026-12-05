//! Random operation sequences checked against structural, round-trip and view invariants.

use std::collections::HashSet;

use super::commands::TreeMove;
use super::pinned::PinSlot;
use super::restore::ClosedPosition;
use super::{
    CloseChildren, ClosePolicy, Drop, Expansion, PanelId, Placement, Row, TabId, TabTree, Zone,
    drop_target,
};

const SEEDS: u64 = 2000;
const STEPS: usize = 60;

/// Xorshift64; deterministic so that a failing seed can be replayed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn coin(&mut self) -> bool {
        self.below(2) == 0
    }

    fn pick(&mut self, ids: &[TabId]) -> Option<TabId> {
        (!ids.is_empty()).then(|| ids[self.below(ids.len())])
    }
}

struct Fuzz {
    tree: TabTree,
    rng: Rng,
    next_id: TabId,
    closed: Vec<ClosedPosition>,
}

impl Fuzz {
    fn new(seed: u64) -> Self {
        Self {
            tree: TabTree::new(),
            rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            next_id: 0,
            closed: Vec::new(),
        }
    }

    fn step(&mut self) -> String {
        let ids: Vec<_> = self.tree.ordered_ids().collect();
        let id = self.rng.pick(&ids).unwrap_or(0);
        match self.rng.below(3) {
            0 => self.lifecycle_step(id),
            1 => self.move_step(id, &ids),
            _ => self.command_step(id),
        }
    }

    fn lifecycle_step(&mut self, id: TabId) -> String {
        let panel = self.rng.below(2);
        match self.rng.below(4) {
            0 | 1 => {
                self.next_id += 1;
                let placement = match self.rng.below(6) {
                    0 => Placement::PanelStart,
                    1 => Placement::PanelEnd,
                    2 => Placement::BeforeOpener(id),
                    3 => Placement::AfterOpenerBranch(id),
                    4 => Placement::FirstChildOf(id),
                    _ => Placement::LastChildOf(id),
                };
                self.tree.insert(self.next_id, panel, placement);
                format!("insert({}, {panel}, {placement:?})", self.next_id)
            }
            2 => self.close(id),
            _ => self.restore(),
        }
    }

    fn close(&mut self, id: TabId) -> String {
        let (children, name) = [
            (CloseChildren::All, "All"),
            (CloseChildren::Folded, "Folded"),
            (CloseChildren::None, "None"),
        ][self.rng.below(3)];
        let policy = ClosePolicy {
            children,
            promote_first_child: self.rng.coin(),
            ..ClosePolicy::default()
        };
        let Some(plan) = self.tree.plan_close(id, policy) else {
            return "noop".into();
        };
        let doomed = HashSet::from([id]);
        if !self.tree.is_pinned(id) {
            self.closed.push(self.tree.closed_position(id, &doomed));
        }
        self.tree.remove(plan);
        format!(
            "close({id}, {name}, promote_first_child: {})",
            policy.promote_first_child
        )
    }

    fn restore(&mut self) -> String {
        let Some(position) = self.closed.pop() else {
            return "noop".into();
        };
        self.next_id += 1;
        self.tree
            .insert(self.next_id, position.panel, Placement::PanelEnd);
        self.tree.restore_position(self.next_id, position, None);
        format!("restore({} as {})", position.id, self.next_id)
    }

    fn move_step(&mut self, id: TabId, ids: &[TabId]) -> String {
        let panel = self.rng.below(2);
        let picked: Vec<_> = (0..1 + self.rng.below(3))
            .filter_map(|_| self.rng.pick(ids))
            .collect();
        let choice = self.rng.below(6);
        if choice >= 3 {
            let Some(drop) = self.row_drop() else {
                return "noop".into();
            };
            match choice {
                3 => {
                    self.tree.move_branch(id, drop);
                }
                4 => {
                    self.tree.move_command_items(&picked, drop);
                }
                _ => self.tree.move_branch_set(&picked, drop),
            }
            return format!("move {choice} {id} {picked:?} to {drop:?}");
        }
        match choice {
            0 => {
                let start = self.rng.coin();
                self.tree.move_to_panel(id, panel, start);
                format!("move_to_panel({id}, {panel}, {start})")
            }
            1 => {
                self.tree.move_single_tab_to_panel_end(id, panel);
                format!("move_single_tab_to_panel_end({id}, {panel})")
            }
            _ => {
                self.tree.transfer_panel_tabs(panel, 1 - panel);
                format!("transfer_panel_tabs({panel}, {})", 1 - panel)
            }
        }
    }

    /// Builds a destination the way pointer drops do: from visible rows.
    fn row_drop(&mut self) -> Option<Drop> {
        let rows = self.tree.rows(self.rng.below(2));
        if rows.is_empty() {
            return None;
        }
        let row = self.rng.below(rows.len());
        let zone = [Zone::Before, Zone::Inside, Zone::After][self.rng.below(3)];
        let level_offset = self.rng.below(3) as i32 - 1;
        Some(drop_target(&rows, row, zone, level_offset))
    }

    fn command_step(&mut self, id: TabId) -> String {
        let panel = self.rng.below(2);
        match self.rng.below(9) {
            0 => {
                let pinned = !self.tree.is_pinned(id);
                self.tree.set_pinned(id, pinned);
                format!("set_pinned({id}, {pinned})")
            }
            1 => self.pin_at(id),
            2 => {
                let folded = self.rng.coin();
                self.tree.set_folded(id, folded);
                format!("set_folded({id}, {folded})")
            }
            3 => self.reposition(id),
            4 => {
                let limit = [None, Some(1), Some(2), Some(4)][self.rng.below(4)];
                self.tree.set_depth_limit(limit);
                format!("set_depth_limit({limit:?})")
            }
            5 => {
                self.tree.flatten(&[id]);
                format!("flatten([{id}])")
            }
            6 => {
                self.tree.sort_subtrees(&[id], |a, b| b.cmp(&a));
                format!("sort_subtrees([{id}])")
            }
            7 => {
                self.tree.collapse_inactive(panel, id);
                format!("collapse_inactive({panel}, {id})")
            }
            _ => {
                self.tree.fold_inactive(panel, id);
                format!("fold_inactive({panel}, {id})")
            }
        }
    }

    fn pin_at(&mut self, id: TabId) -> String {
        let pins = self.tree.pinned();
        let slot = match (self.rng.below(3), self.rng.pick(&pins)) {
            (0, Some(pin)) => PinSlot::Before(pin),
            (1, Some(pin)) => PinSlot::After(pin),
            _ => PinSlot::End,
        };
        self.tree.pin_at(&[id], slot);
        self.tree.expand(id, Expansion::default());
        format!("pin_at([{id}], {slot:?})")
    }

    fn reposition(&mut self, id: TabId) -> String {
        const MOVES: [(TreeMove, &str); 6] = [
            (TreeMove::Up, "Up"),
            (TreeMove::Down, "Down"),
            (TreeMove::Indent, "Indent"),
            (TreeMove::Outdent, "Outdent"),
            (TreeMove::Start, "Start"),
            (TreeMove::End, "End"),
        ];
        let (movement, name) = MOVES[self.rng.below(MOVES.len())];
        self.tree.reposition(id, movement);
        format!("reposition({id}, {name})")
    }
}

/// Returns the first broken structural invariant, if any.
fn violation(tree: &TabTree) -> Option<String> {
    let mut seen = HashSet::new();
    let mut pins_done = false;
    let mut ancestors: Vec<TabId> = Vec::new();
    for (index, node) in tree.nodes.iter().enumerate() {
        if !seen.insert(node.id) {
            return Some(format!("duplicate id {}", node.id));
        }
        if let Some(problem) = node_violation(tree, index, pins_done) {
            return Some(problem);
        }
        if node.pinned {
            continue;
        }
        pins_done = true;
        while ancestors
            .last()
            .is_some_and(|&ancestor| Some(ancestor) != node.parent)
        {
            ancestors.pop();
        }
        if let Some(problem) = parent_violation(tree, node.id, node.parent, &ancestors) {
            return Some(problem);
        }
        ancestors.push(node.id);
        if tree
            .depth_limit
            .is_some_and(|limit| ancestors.len() > limit + 1)
        {
            return Some(format!("tab {} exceeds the depth limit", node.id));
        }
    }
    None
}

fn node_violation(tree: &TabTree, index: usize, pins_done: bool) -> Option<String> {
    let node = &tree.nodes[index];
    if node.folded && !tree.is_parent_at(index) {
        return Some(format!("tab {} is folded without children", node.id));
    }
    (node.pinned && (pins_done || node.parent.is_some()))
        .then(|| format!("pin {} is not a leading root", node.id))
}

fn parent_violation(
    tree: &TabTree,
    id: TabId,
    parent: Option<TabId>,
    ancestors: &[TabId],
) -> Option<String> {
    let parent = parent?;
    if ancestors.last() != Some(&parent) {
        return Some(format!("tab {id} is outside its parent's branch"));
    }
    let parent = tree.nodes.iter().find(|node| node.id == parent)?;
    let child = tree.nodes.iter().find(|node| node.id == id)?;
    (parent.panel != child.panel || parent.pinned)
        .then(|| format!("tab {id} has a parent in another panel or a pin"))
}

type SavedNode = (TabId, PanelId, Option<TabId>, bool, bool);

fn saved_nodes(tree: &TabTree) -> impl Iterator<Item = SavedNode> + '_ {
    tree.nodes
        .iter()
        .map(|node| (node.id, node.panel, node.parent, node.pinned, node.folded))
}

fn session_violation(tree: &TabTree) -> Option<String> {
    let restored = TabTree::from_session(tree.session_nodes());
    if saved_nodes(tree).eq(saved_nodes(&restored)) {
        return None;
    }
    Some(format!(
        "session round trip: expected {:?}, restored {:?}",
        saved_nodes(tree).collect::<Vec<_>>(),
        saved_nodes(&restored).collect::<Vec<_>>()
    ))
}

fn window_violation(tree: &TabTree, rng: &mut Rng) -> Option<String> {
    let mut source = tree.clone();
    let (selected, remaining): (HashSet<_>, HashSet<_>) = tree.ids().partition(|_| rng.coin());
    let ids: Vec<_> = tree.ids().filter(|id| selected.contains(id)).collect();
    let moved = source.detach_tabs(&ids);
    let mut target = TabTree::new();
    let check = |stage: &str, tree: &TabTree, expected: &HashSet<TabId>| {
        window_stage_violation(tree, expected)
            .map(|problem| format!("window move {ids:?}, {stage}: {problem}"))
    };
    if let Some(problem) = check("source after detach", &source, &remaining)
        .or_else(|| check("detached tabs", &moved, &selected))
    {
        return Some(problem);
    }
    target.append_tabs(moved);
    if let Some(problem) = check("destination after append", &target, &selected) {
        return Some(problem);
    }
    let returned = target.detach_tabs(&ids);
    if let Some(problem) = check("detached return", &returned, &selected) {
        return Some(problem);
    }
    source.append_tabs(returned);
    check("destination after return", &target, &HashSet::new())
        .or_else(|| check("source after return", &source, &tree.ids().collect()))
}

fn window_stage_violation(tree: &TabTree, expected: &HashSet<TabId>) -> Option<String> {
    if let Some(problem) = violation(tree) {
        return Some(problem);
    }
    if tree.ids().collect::<HashSet<_>>() != *expected {
        return Some(format!(
            "expected ids {expected:?}, found {:?}",
            tree.ids().collect::<Vec<_>>()
        ));
    }
    None
}

fn row_violation(tree: &TabTree, row: &Row, earlier: &[Row]) -> Option<String> {
    let expected_level = match tree.parent_tab(row.id) {
        None => 0,
        Some(parent) => match earlier.iter().find(|row| row.id == parent) {
            Some(parent_row) => parent_row.level + 1,
            None => return Some(format!("row {} missing parent row {parent}", row.id)),
        },
    };
    let descendants = tree.branch(row.id).len() - 1;
    if row.level != expected_level || row.branch_len != descendants {
        return Some(format!(
            "row {row:?}: expected level {expected_level}, branch_len {descendants}"
        ));
    }
    if row.is_parent != (descendants > 0) || row.folded != tree.is_folded(row.id) {
        return Some(format!(
            "row {row:?}: parent or fold flag differs from tree"
        ));
    }
    None
}

fn panel_view_violation(tree: &TabTree, panel: PanelId) -> Option<String> {
    let unfolded = tree.unfolded_rows(panel);
    let rows = tree.rows(panel);
    let panel_ids = tree
        .nodes
        .iter()
        .filter(|node| node.panel == panel && !node.pinned);
    if !unfolded
        .iter()
        .map(|row| row.id)
        .eq(panel_ids.map(|node| node.id))
    {
        return Some(format!(
            "unfolded rows missing, extra or out of order: {unfolded:?}"
        ));
    }
    for (index, row) in unfolded.iter().enumerate() {
        if let Some(problem) = row_violation(tree, row, &unfolded[..index]) {
            return Some(problem);
        }
    }
    let expected: Vec<_> = unfolded
        .iter()
        .copied()
        .filter(|row| !tree.ancestors(row.id).any(|parent| tree.is_folded(parent)))
        .collect();
    if rows != expected {
        return Some(format!(
            "expected visible rows {expected:?}, found {rows:?}"
        ));
    }
    tree.ids().find_map(|id| {
        let expected_index = rows.iter().position(|row| row.id == id);
        let actual_index = tree.visible_row_index(panel, id);
        (actual_index != expected_index).then(|| {
            format!("visible_row_index({panel}, {id}): expected {expected_index:?}, found {actual_index:?}")
        })
    })
}

fn view_violation(tree: &TabTree) -> Option<String> {
    (0..2).find_map(|panel| {
        panel_view_violation(tree, panel).map(|problem| format!("panel {panel}: {problem}"))
    })
}

/// Duplicate and paste place a new tab at `position(source).after()`, which must
/// make it the source's next sibling: after the source's branch, or the next pin.
fn duplicate_violation(tree: &TabTree, rng: &mut Rng) -> Option<String> {
    let ids: Vec<_> = tree.ordered_ids().collect();
    let source = rng.pick(&ids)?;
    let copy = ids.iter().max()? + 1;
    let mut probe = tree.clone();
    let position = probe.position(source)?.after();
    probe.insert(copy, position.panel, Placement::PanelEnd);
    probe.place_tab(copy, position);
    if let Some(problem) = violation(&probe) {
        return Some(format!("duplicate of {source}: {problem}"));
    }
    let source_index = probe.index(source)?;
    let expected = if probe.is_pinned(source) {
        source_index + 1
    } else {
        probe.branch_end_at(source_index)
    };
    let placed = probe.index(copy)?;
    let same_parent = probe.parent_tab(copy) == probe.parent_tab(source);
    let same_pin = probe.is_pinned(copy) == probe.is_pinned(source);
    (placed != expected || !same_parent || !same_pin).then(|| {
        format!("duplicate of {source} landed at {placed}, expected next sibling at {expected}")
    })
}

#[test]
fn random_operation_sequences_keep_tree_invariants() {
    for seed in 1..=SEEDS {
        let mut fuzz = Fuzz::new(seed);
        let mut log = Vec::new();
        // Keep window selection independent of the existing operation sequence.
        let mut window_rng = Rng(fuzz.rng.0.rotate_left(32));
        for _ in 0..STEPS {
            log.push(fuzz.step());
            let problem = violation(&fuzz.tree)
                .or_else(|| session_violation(&fuzz.tree))
                .or_else(|| window_violation(&fuzz.tree, &mut window_rng))
                .or_else(|| view_violation(&fuzz.tree))
                .or_else(|| duplicate_violation(&fuzz.tree, &mut window_rng));
            if let Some(problem) = problem {
                panic!("seed {seed}: {problem}\n{}", log.join("\n"));
            }
        }
    }
}
