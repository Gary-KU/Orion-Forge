//! Pure model for expandable Incoming/Outgoing call hierarchy trees.
//! Cycle detection tracks `(path, line, name)` along the active ancestor chain
//! so recursive calls terminate without suppressing valid diamond graphs.

/// Maximum number of rows emitted by [`CallHierarchyModel::flatten`].
pub const MAX_VISIBLE_ROWS: usize = 512;

/// Maximum nesting depth emitted by [`CallHierarchyModel::flatten`] (root is depth 0).
pub const MAX_DEPTH: usize = 16;

/// Direction of the call hierarchy query rooted at [`CallHierarchyModel::root`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CallDir {
    #[default]
    Incoming,
    Outgoing,
}

/// A single symbol node in the call hierarchy tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallNode {
    pub id: u64,
    pub name: String,
    pub file_label: String,
    pub path: String,
    pub line: usize,
    pub col: usize,
    pub detail: Option<String>,
    pub expanded: bool,
    pub loading: bool,
    pub children: Vec<CallNode>,
    pub is_cycle: bool,
}

/// Flattened, pre-order row ready for list/tree rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatCallRow {
    pub id: u64,
    pub depth: usize,
    pub name: String,
    pub file_label: String,
    pub line: usize,
    pub expanded: bool,
    pub loading: bool,
    pub is_cycle: bool,
    pub has_children: bool,
}

/// State model for the desktop call hierarchy view.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CallHierarchyModel {
    pub direction: CallDir,
    pub root: Option<CallNode>,
    pub selected_id: Option<u64>,
}

struct Ancestor<'a> {
    path: &'a str,
    line: usize,
    name: &'a str,
    parent: Option<&'a Ancestor<'a>>,
}

impl<'a> Ancestor<'a> {
    fn contains(&self, path: &str, line: usize, name: &str) -> bool {
        if self.line == line && self.path == path && self.name == name {
            return true;
        }
        self.parent.is_some_and(|p| p.contains(path, line, name))
    }
}

impl CallHierarchyModel {
    /// Creates an empty model with the given direction.
    pub fn new(direction: CallDir) -> Self {
        Self {
            direction,
            root: None,
            selected_id: None,
        }
    }

    /// Replaces the root symbol, selects it, and enforces cycle invariants on any pre-populated subtree.
    pub fn set_root(&mut self, mut root: CallNode) {
        root.is_cycle = false;
        let root_id = root.id;
        let root_ancestor = Ancestor {
            path: &root.path,
            line: root.line,
            name: &root.name,
            parent: None,
        };
        for child in &mut root.children {
            mark_cycles(child, &root_ancestor);
        }
        self.selected_id = Some(root_id);
        self.root = Some(root);
    }

    /// Switches between [`CallDir::Incoming`] and [`CallDir::Outgoing`].
    ///
    /// When the direction changes, previously loaded children belong to the
    /// opposite direction and are cleared while selection resets to the root.
    /// Passing the current direction is a no-op.
    pub fn set_direction(&mut self, direction: CallDir) {
        if self.direction == direction {
            return;
        }
        self.direction = direction;
        if let Some(root) = self.root.as_mut() {
            root.children.clear();
            root.expanded = false;
            root.loading = false;
            root.is_cycle = false;
            self.selected_id = Some(root.id);
        } else {
            self.selected_id = None;
        }
    }

    /// Attaches `children` to the node with `parent_id`.
    ///
    /// Clears `loading` on the parent and automatically marks any descendant
    /// whose `(path, line, name)` matches an ancestor along the active chain as
    /// `is_cycle = true` (stripping any nested children under that cycle node).
    ///
    /// Returns `false` if `parent_id` is not found or if the target node is
    /// itself marked as a cycle.
    pub fn set_children(&mut self, parent_id: u64, children: Vec<CallNode>) -> bool {
        let Some(root) = self.root.as_mut() else {
            return false;
        };
        let root_id = root.id;
        let mut children = Some(children);
        let Some(applied) = attach_children(root, parent_id, &mut children, None) else {
            return false;
        };
        if applied
            && let Some(selected) = self.selected_id
            && !self
                .root
                .as_ref()
                .is_some_and(|node| contains_id(node, selected))
        {
            self.selected_id = Some(root_id);
        }
        applied
    }

    /// Toggles the expanded state of the node with `id`.
    ///
    /// Returns `None` if no node with `id` exists. Cycle nodes cannot be
    /// expanded and always remain collapsed (`Some(false)`).
    pub fn toggle_expand(&mut self, id: u64) -> Option<bool> {
        let root = self.root.as_mut()?;
        toggle_node(root, id)
    }

    /// Flattens the visible tree in pre-order DFS, capped at
    /// [`MAX_VISIBLE_ROWS`] rows and [`MAX_DEPTH`] depth.
    pub fn flatten(&self) -> Vec<FlatCallRow> {
        let mut rows = Vec::new();
        if let Some(root) = self.root.as_ref() {
            flatten_node(root, 0, &mut rows);
        }
        rows
    }
}

fn mark_cycles(node: &mut CallNode, ancestors: &Ancestor<'_>) {
    let is_cycle = node.is_cycle || ancestors.contains(&node.path, node.line, &node.name);
    node.is_cycle = is_cycle;
    if is_cycle {
        node.children.clear();
        node.expanded = false;
        node.loading = false;
        return;
    }
    let here = Ancestor {
        path: &node.path,
        line: node.line,
        name: &node.name,
        parent: Some(ancestors),
    };
    for child in &mut node.children {
        mark_cycles(child, &here);
    }
}

fn attach_children(
    node: &mut CallNode,
    parent_id: u64,
    children: &mut Option<Vec<CallNode>>,
    parent_ancestor: Option<&Ancestor<'_>>,
) -> Option<bool> {
    if node.id == parent_id {
        node.loading = false;
        if node.is_cycle {
            node.children.clear();
            node.expanded = false;
            return Some(false);
        }
        let mut new_children = children.take().unwrap_or_default();
        let here = Ancestor {
            path: &node.path,
            line: node.line,
            name: &node.name,
            parent: parent_ancestor,
        };
        for child in &mut new_children {
            mark_cycles(child, &here);
        }
        node.children = new_children;
        return Some(true);
    }
    if node.is_cycle {
        return None;
    }
    let here = Ancestor {
        path: &node.path,
        line: node.line,
        name: &node.name,
        parent: parent_ancestor,
    };
    for child in &mut node.children {
        if let Some(applied) = attach_children(child, parent_id, children, Some(&here)) {
            return Some(applied);
        }
    }
    None
}

fn contains_id(node: &CallNode, target_id: u64) -> bool {
    if node.id == target_id {
        return true;
    }
    node.children.iter().any(|child| contains_id(child, target_id))
}

fn toggle_node(node: &mut CallNode, target_id: u64) -> Option<bool> {
    if node.id == target_id {
        if node.is_cycle {
            node.expanded = false;
            return Some(false);
        }
        node.expanded = !node.expanded;
        return Some(node.expanded);
    }
    for child in &mut node.children {
        if let Some(expanded) = toggle_node(child, target_id) {
            return Some(expanded);
        }
    }
    None
}

fn flatten_node(node: &CallNode, depth: usize, rows: &mut Vec<FlatCallRow>) {
    if rows.len() >= MAX_VISIBLE_ROWS || depth > MAX_DEPTH {
        return;
    }
    rows.push(FlatCallRow {
        id: node.id,
        depth,
        name: node.name.clone(),
        file_label: node.file_label.clone(),
        line: node.line,
        expanded: node.expanded,
        loading: node.loading,
        is_cycle: node.is_cycle,
        has_children: !node.children.is_empty() && !node.is_cycle,
    });
    if !node.expanded || node.is_cycle || depth >= MAX_DEPTH {
        return;
    }
    for child in &node.children {
        if rows.len() >= MAX_VISIBLE_ROWS {
            break;
        }
        flatten_node(child, depth + 1, rows);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u64, name: &str, path: &str, line: usize) -> CallNode {
        CallNode {
            id,
            name: name.to_owned(),
            file_label: path.to_owned(),
            path: path.to_owned(),
            line,
            col: 0,
            detail: None,
            expanded: false,
            loading: false,
            children: Vec::new(),
            is_cycle: false,
        }
    }

    fn expanded_node(id: u64, name: &str, path: &str, line: usize) -> CallNode {
        let mut n = node(id, name, path, line);
        n.expanded = true;
        n
    }

    #[test]
    fn empty_model_defaults_and_noops() {
        let mut model = CallHierarchyModel::default();
        assert_eq!(model.direction, CallDir::Incoming);
        assert!(model.root.is_none());
        assert!(model.selected_id.is_none());
        assert!(model.flatten().is_empty());
        assert_eq!(model.toggle_expand(1), None);
        assert!(!model.set_children(1, vec![node(2, "child", "a.rs", 2)]));
        model.set_direction(CallDir::Outgoing);
        assert_eq!(model.direction, CallDir::Outgoing);
        assert!(model.selected_id.is_none());
    }

    #[test]
    fn set_root_selects_root_and_flattens_row_fields() {
        let mut model = CallHierarchyModel::new(CallDir::Outgoing);
        let mut root = node(10, "entry", "src/main.rs", 42);
        root.file_label = "main.rs".to_owned();
        root.loading = true;
        root.is_cycle = true; // root cannot be a cycle to nothing
        model.set_root(root);

        assert_eq!(model.selected_id, Some(10));
        let rows = model.flatten();
        assert_eq!(
            rows,
            vec![FlatCallRow {
                id: 10,
                depth: 0,
                name: "entry".to_owned(),
                file_label: "main.rs".to_owned(),
                line: 42,
                expanded: false,
                loading: true,
                is_cycle: false,
                has_children: false,
            }]
        );
    }

    #[test]
    fn direction_switch_clears_stale_children_and_resets_selection() {
        let mut model = CallHierarchyModel::default();
        model.set_root(expanded_node(1, "target", "a.rs", 10));
        assert!(model.set_children(1, vec![node(2, "caller", "b.rs", 20)]));
        model.selected_id = Some(2);
        assert_eq!(model.flatten().len(), 2);

        model.set_direction(CallDir::Outgoing);
        assert_eq!(model.direction, CallDir::Outgoing);
        assert_eq!(model.selected_id, Some(1));
        let rows = model.flatten();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, 1);
        assert!(!rows[0].expanded);
        assert!(!rows[0].has_children);
    }

    #[test]
    fn direction_switch_same_direction_is_noop() {
        let mut model = CallHierarchyModel::new(CallDir::Incoming);
        model.set_root(expanded_node(1, "target", "a.rs", 10));
        assert!(model.set_children(1, vec![node(2, "caller", "b.rs", 20)]));
        model.selected_id = Some(2);

        model.set_direction(CallDir::Incoming);
        assert_eq!(model.selected_id, Some(2));
        assert_eq!(model.flatten().len(), 2);
    }

    #[test]
    fn nested_expansion_and_flatten_preorder() {
        let mut model = CallHierarchyModel::default();
        model.set_root(expanded_node(1, "root", "main.rs", 1));
        assert!(model.set_children(
            1,
            vec![
                expanded_node(2, "a", "a.rs", 10),
                expanded_node(3, "b", "b.rs", 20),
            ],
        ));
        assert!(model.set_children(
            2,
            vec![node(4, "a1", "a1.rs", 1), node(5, "a2", "a2.rs", 2)],
        ));
        assert!(model.set_children(3, vec![node(6, "b1", "b1.rs", 3)]));

        let rows: Vec<(u64, usize, bool)> = model
            .flatten()
            .into_iter()
            .map(|r| (r.id, r.depth, r.has_children))
            .collect();
        assert_eq!(
            rows,
            vec![
                (1, 0, true),
                (2, 1, true),
                (4, 2, false),
                (5, 2, false),
                (3, 1, true),
                (6, 2, false),
            ]
        );

        // Collapse branch `a` -> hides a1, a2 while preserving b, b1.
        assert_eq!(model.toggle_expand(2), Some(false));
        let ids: Vec<u64> = model.flatten().into_iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![1, 2, 3, 6]);

        // Re-expand branch `a` -> restores full pre-order sequence.
        assert_eq!(model.toggle_expand(2), Some(true));
        let ids: Vec<u64> = model.flatten().into_iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![1, 2, 4, 5, 3, 6]);
    }

    #[test]
    fn toggle_expand_handles_unknown_and_empty_lazy_node() {
        let mut model = CallHierarchyModel::default();
        model.set_root(node(1, "root", "main.rs", 1));
        assert_eq!(model.toggle_expand(999), None);
        assert_eq!(model.toggle_expand(1), Some(true));
        assert_eq!(model.toggle_expand(1), Some(false));
    }

    #[test]
    fn set_children_clears_loading_preserves_expanded_and_fixes_dangling_selection() {
        let mut model = CallHierarchyModel::default();
        let mut root = node(1, "root", "main.rs", 1);
        root.loading = true;
        model.set_root(root);

        assert!(model.set_children(1, vec![node(2, "old_child", "a.rs", 10)]));
        let root_ref = model.root.as_ref().unwrap();
        assert!(!root_ref.loading);
        assert!(!root_ref.expanded);

        model.selected_id = Some(2);
        assert!(model.set_children(1, vec![node(3, "new_child", "b.rs", 20)]));
        assert_eq!(model.selected_id, Some(1));
    }

    #[test]
    fn direct_self_recursion_marked_as_cycle_and_cannot_expand() {
        let mut model = CallHierarchyModel::default();
        model.set_root(expanded_node(1, "fact", "math.rs", 5));
        assert!(model.set_children(1, vec![expanded_node(2, "fact", "math.rs", 5)]));

        let rows = model.flatten();
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].is_cycle);
        assert!(rows[1].is_cycle);
        assert!(!rows[1].has_children);
        assert!(!rows[1].expanded);

        assert_eq!(model.toggle_expand(2), Some(false));
        assert!(!model.set_children(2, vec![node(3, "other", "math.rs", 20)]));
        assert_eq!(model.flatten().len(), 2);
    }

    #[test]
    fn indirect_cycle_and_nested_prepopulated_cycle_are_stopped() {
        let mut model = CallHierarchyModel::default();
        model.set_root(expanded_node(1, "a", "x.rs", 1));
        assert!(model.set_children(1, vec![expanded_node(2, "b", "x.rs", 2)]));
        assert!(model.set_children(2, vec![expanded_node(3, "c", "x.rs", 3)]));

        let mut back_to_b = expanded_node(4, "b", "x.rs", 2);
        back_to_b.children.push(node(5, "should_be_dropped", "x.rs", 99));
        let back_to_a = expanded_node(6, "a", "x.rs", 1);

        assert!(model.set_children(3, vec![back_to_b, back_to_a]));
        let rows = model.flatten();
        let summary: Vec<(u64, usize, bool, bool)> = rows
            .iter()
            .map(|r| (r.id, r.depth, r.is_cycle, r.has_children))
            .collect();
        assert_eq!(
            summary,
            vec![
                (1, 0, false, true),
                (2, 1, false, true),
                (3, 2, false, true),
                (4, 3, true, false),
                (6, 3, true, false),
            ]
        );
    }

    #[test]
    fn same_name_with_different_path_or_line_is_not_a_cycle() {
        let mut model = CallHierarchyModel::default();
        model.set_root(expanded_node(1, "run", "a.rs", 10));
        assert!(model.set_children(
            1,
            vec![
                node(2, "run", "b.rs", 10),
                node(3, "run", "a.rs", 42),
            ],
        ));
        let rows = model.flatten();
        assert!(!rows[1].is_cycle);
        assert!(!rows[2].is_cycle);
    }

    #[test]
    fn diamond_graph_is_not_treated_as_cycle() {
        let mut model = CallHierarchyModel::default();
        model.set_root(expanded_node(1, "top", "t.rs", 1));
        assert!(model.set_children(
            1,
            vec![
                expanded_node(2, "left", "l.rs", 2),
                expanded_node(3, "right", "r.rs", 3),
            ],
        ));
        assert!(model.set_children(2, vec![node(4, "shared", "s.rs", 4)]));
        assert!(model.set_children(3, vec![node(5, "shared", "s.rs", 4)]));

        let rows = model.flatten();
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().all(|r| !r.is_cycle));
    }

    #[test]
    fn max_depth_capped_at_16() {
        let mut model = CallHierarchyModel::default();
        model.set_root(expanded_node(0, "fn_0", "chain.rs", 0));
        for depth in 0..25u64 {
            let child = expanded_node(depth + 1, &format!("fn_{}", depth + 1), "chain.rs", (depth + 1) as usize);
            assert!(model.set_children(depth, vec![child]));
        }

        let rows = model.flatten();
        assert_eq!(rows.len(), MAX_DEPTH + 1);
        assert_eq!(rows.first().map(|r| r.depth), Some(0));
        assert_eq!(rows.last().map(|r| r.depth), Some(MAX_DEPTH));
        assert!(rows.iter().all(|r| r.depth <= MAX_DEPTH));
    }

    #[test]
    fn max_visible_rows_capped_at_512() {
        let mut model = CallHierarchyModel::default();
        model.set_root(expanded_node(0, "root", "wide.rs", 0));
        let children: Vec<CallNode> = (1..=600u64)
            .map(|i| node(i, &format!("callee_{i}"), "wide.rs", i as usize))
            .collect();
        assert!(model.set_children(0, children));

        let rows = model.flatten();
        assert_eq!(rows.len(), MAX_VISIBLE_ROWS);
        assert_eq!(rows[0].id, 0);
        assert_eq!(rows[511].id, 511);
    }
}
