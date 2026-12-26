//! Small binary layout. Leaves are tab indexes, never session credentials.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tree {
    Leaf(usize),
    Cut {
        down: bool,
        pct: u8,
        children: Box<[Tree; 2]>,
    },
}

impl Tree {
    pub fn pair(a: usize, b: usize, down: bool, pct: u8) -> Self {
        Self::branch(Self::Leaf(a), Self::Leaf(b), down, pct)
    }
    pub fn branch(a: Self, b: Self, down: bool, pct: u8) -> Self {
        Self::Cut {
            down,
            pct: pct.clamp(20, 80),
            children: Box::new([a, b]),
        }
    }
    pub fn visit(&self, f: &mut impl FnMut(usize)) {
        match self {
            Self::Leaf(i) => f(*i),
            Self::Cut { children, .. } => {
                children[0].visit(f);
                children[1].visit(f);
            }
        }
    }
    pub fn leaves(&self) -> [Option<usize>; 4] {
        let mut list = [None; 4];
        let mut i = 0;
        self.visit(&mut |k| {
            if i < 4 {
                list[i] = Some(k);
            }
            i += 1;
        });
        list
    }
    pub fn valid(&self, active: usize, count: usize) -> bool {
        let mut seen = [None; 4];
        let mut n = 0;
        let mut valid = true;
        self.visit(&mut |k| {
            if n >= 4 || k >= count || seen.contains(&Some(k)) {
                valid = false;
            } else {
                seen[n] = Some(k);
                n += 1;
            }
        });
        valid && n >= 2 && seen.contains(&Some(active))
    }
    pub fn contains(&self, index: usize) -> bool {
        self.leaves().contains(&Some(index))
    }
    fn find_mut(&mut self, index: usize) -> Option<&mut Self> {
        match self {
            Self::Leaf(i) if *i != index => None,
            Self::Leaf(_) => Some(self),
            Self::Cut { children, .. } => {
                children.iter_mut().find_map(|child| child.find_mut(index))
            }
        }
    }
    pub fn split(&mut self, at: usize, new: usize, down: bool) -> bool {
        let ids = self.leaves();
        if ids[3].is_some() || ids.contains(&Some(new)) {
            return false;
        }
        if let Some(leaf) = self.find_mut(at) {
            *leaf = Self::pair(at, new, down, 50);
            true
        } else {
            false
        }
    }
    pub fn remap(&self, f: &impl Fn(usize) -> Option<usize>) -> Option<Self> {
        match self {
            Self::Leaf(i) => f(*i).map(Self::Leaf),
            Self::Cut {
                down,
                pct,
                children,
            } => match (children[0].remap(f), children[1].remap(f)) {
                (Some(a), Some(b)) => Some(Self::branch(a, b, *down, *pct)),
                (a, b) => a.or(b),
            },
        }
    }
    pub fn next(&self, active: usize, back: bool) -> usize {
        let ids = self.leaves();
        let len = ids.iter().flatten().count();
        let i = ids.iter().position(|k| *k == Some(active)).unwrap_or(0);
        ids[(i + if back { len - 1 } else { 1 }) % len].unwrap_or(active)
    }
    pub fn encode(&self) -> String {
        match self {
            Self::Leaf(i) => i.to_string(),
            Self::Cut {
                down,
                pct,
                children,
            } => format!(
                "{}{pct},{},{}",
                if *down { 'v' } else { 'h' },
                children[0].encode(),
                children[1].encode()
            ),
        }
    }
    pub fn decode(text: &str) -> Option<Self> {
        fn read<'a>(tokens: &mut impl Iterator<Item = &'a str>, depth: u8) -> Option<Tree> {
            let t = tokens.next()?;
            if t.starts_with(['v', 'h']) {
                if depth >= 3 {
                    return None;
                }
                let pct = t[1..].parse().ok()?;
                Some(Tree::branch(
                    read(tokens, depth + 1)?,
                    read(tokens, depth + 1)?,
                    t.starts_with('v'),
                    pct,
                ))
            } else {
                Some(Tree::Leaf(t.parse().ok()?))
            }
        }
        if text.len() > 100 {
            return None;
        }
        let node = read(&mut text.split(','), 0)?;
        let first = node.leaves()[0]?;
        (node.valid(first, usize::MAX) && node.encode() == text).then_some(node)
    }
    pub fn set_ratio(&mut self, id: u8, value: i16) {
        if let Self::Cut { pct, children, .. } = self {
            if id == 1 {
                *pct = value.clamp(20, 80) as u8;
            } else if id > 1 {
                // Path bits after the highest bit identify left/right branches.
                let bit = 1 << (id.ilog2() - 1);
                children[usize::from(id & bit != 0)].set_ratio(bit | (id & (bit - 1)), value);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Drag {
    pub id: u8,
    pub down: bool,
    pub start: f32,
    pub span: f32,
}

impl Workspace {
    pub(crate) fn visible(&self) -> [Option<usize>; 4] {
        if !self.layout.maximized
            && let Some(tree) = &self.split
        {
            return tree.leaves();
        }
        [Some(self.active), None, None, None]
    }
    pub(crate) fn other(&self) -> Option<usize> {
        self.split.as_ref().map(|t| t.next(self.active, false))
    }
    pub(crate) fn stack(&self) -> bool {
        matches!(self.split, Some(Tree::Cut { down: true, .. }))
    }
    pub(crate) fn split_ratio(&self) -> u8 {
        if let Some(Tree::Cut { pct, .. }) = self.split {
            pct
        } else {
            self.board.percent()
        }
    }
    pub(crate) fn adjust_tiles(&mut self, delta: i8) {
        let next = i16::from(self.split_ratio()) + i16::from(delta);
        self.board.adjust(delta);
        if let Some(t) = &mut self.split {
            t.set_ratio(1, next);
        }
        self.layout.reveal_layout = true;
    }
    pub(crate) fn pick_tile(&mut self, index: usize) {
        self.layout.divider_drag = None;
        if self.split.as_ref().is_some_and(|tree| tree.contains(index)) {
            let groups = &mut self.paint.tab_names.groups;
            groups.remember(self.active, self.split.as_ref());
            groups.focus(index);
            return;
        }
        let parked = self.park_other_project(index);
        if self.pick_group(index) {
            return;
        }
        if parked
            || self
                .tabs
                .get(index)
                .and_then(Tab::desk)
                .is_some_and(|desk| desk.parked.is_some())
        {
            self.split = None;
            self.layout.maximized = false;
            return;
        }
        let docked_terminal = self.project_terminal() == Some(self.active);
        let focused_editor = docked_terminal.then(|| self.peer_index()).flatten();
        if let Some(t) = &mut self.split
            && !t.contains(index)
        {
            // Opening another file in a multi-pane workspace replaces the code
            // view, preserving the SSH and serial consoles.
            let old = if (docked_terminal || t.leaves()[2].is_some())
                && matches!(
                    self.tabs.get(index).map(|t| &t.content),
                    Some(Content::Code(_))
                )
                && !matches!(
                    self.tabs.get(self.active).map(|t| &t.content),
                    Some(Content::Code(_))
                ) {
                focused_editor
                    .filter(|&i| t.contains(i))
                    .or_else(|| {
                        t.leaves()
                            .into_iter()
                            .flatten()
                            .find(|i| matches!(self.tabs[*i].content, Content::Code(_)))
                    })
                    .unwrap_or(self.active)
            } else {
                self.active
            };
            if let Some(leaf) = t.find_mut(old) {
                *leaf = Tree::Leaf(index);
            }
        }
    }
    pub(crate) fn show_pair(&mut self, shell: usize) {
        if let Some(t) = &mut self.split
            && t.leaves()[2].is_some()
        {
            if !t.contains(shell)
                && let Some(slot) = t.leaves().into_iter().flatten().find(|i| {
                    *i != self.active && matches!(self.tabs[*i].content, Content::Shell(_))
                })
                && let Some(leaf) = t.find_mut(slot)
            {
                *leaf = Tree::Leaf(shell);
            }
            return;
        }
        self.layout.maximized = false;
        self.layout.split_zoom_manual = [false, false];
        let pct = match self.board.percent() {
            50 => 54,
            custom => custom,
        };
        self.split = (!self.prefs.ft_tab && self.active != shell)
            .then(|| Tree::pair(shell, self.active, false, pct));
        self.paint.motion.enter_right = self.split.is_some();
    }
    pub(crate) fn single(&mut self) {
        self.paint.tab_names.groups.ungroup(self.active);
        self.forget_ft_pair();
        self.split = None;
        self.layout.maximized = false;
        self.layout.divider_drag = None;
        self.layout.reveal_layout = true;
    }
    pub(crate) fn toggle_max(&mut self) {
        if self.split.is_some() && self.project_terminal().is_none() {
            self.layout.maximized = !self.layout.maximized;
            self.layout.reveal_layout = true;
        }
    }
    pub(crate) fn next_tile(&mut self, back: bool) {
        if let Some(t) = &self.split {
            self.select(t.next(self.active, back));
        }
    }
    pub(crate) fn detach_pane(&mut self) {
        let active = self.active;
        let dock = self.project_terminal();
        if dock == Some(active) || (dock.is_some() && self.visible_all()[2].is_none()) {
            return;
        }
        self.paint.tab_names.groups.ungroup(active);
        let Some(tree) = self.split.take() else {
            return;
        };
        let mut next = tree.next(active, false);
        if Some(next) == dock
            && let Some(editor) = tree
                .leaves()
                .into_iter()
                .flatten()
                .find(|&i| i != active && matches!(self.tabs[i].content, Content::Code(_)))
        {
            next = editor;
        }
        self.split = tree
            .remap(&|i| (i != active).then_some(i))
            .filter(|t| matches!(t, Tree::Cut { .. }));
        self.layout.maximized = false;
        self.select(next);
    }
    pub(crate) fn split_here(&mut self, down: bool) {
        let n = self.tabs.len();
        if n == 0 {
            return;
        }
        let ids = self.visible_all();
        if ids[3].is_some() {
            self.status = "最多同时显示四个窗格".into();
            return;
        }
        let dock = self.project_terminal();
        let anchor = if dock == Some(self.active) {
            let Some(editor) = self.peer_index().filter(|i| ids.contains(&Some(*i))) else {
                return;
            };
            editor
        } else {
            self.active
        };
        let entries = self.tab_strip_entries();
        let Some(next) = (1..n).map(|d| (d + self.active) % n).find(|&i| {
            !ids.contains(&Some(i))
                && self.paint.tab_names.groups.group(i).is_none()
                && entries.contains(&i)
                && dock.is_none_or(|shell| {
                    matches!(&self.tabs[i].content, Content::Code(e)
                            if e.origin.peer().is_some_and(|(_, owner)|
                                self.tabs[shell].desk().is_some_and(|d| d.owner().ptr_eq(owner))))
                })
        }) else {
            self.status = if dock.is_some() {
                "请在当前会话的文件树中双击文件，新增代码窗格"
            } else {
                "请先打开另一个标签，再拆分当前窗格"
            }
            .into();
            return;
        };
        self.paint.tab_names.groups.ungroup(anchor);
        self.forget_ft_pair();
        self.layout.maximized = false;
        if let Some(t) = &mut self.split {
            t.split(anchor, next, down);
        } else {
            self.split = Some(Tree::pair(self.active, next, down, self.board.percent()));
        }
        self.layout.reveal_layout = true;
    }
    pub(crate) fn visible_all(&self) -> [Option<usize>; 4] {
        self.split
            .as_ref()
            .map_or([Some(self.active), None, None, None], Tree::leaves)
    }
    pub(crate) fn preset(&mut self, triple: bool) {
        let ids = std::iter::once(self.active).chain(0..self.tabs.len());
        let current = self.desk_index();
        let ssh = current.or_else(|| {
            ids.clone()
                .find(|&i| self.tabs.get(i).is_some_and(|t| t.desk().is_some()))
        });
        let terminal=ssh.or_else(||(!triple).then(||ids.clone().find(|&i|matches!(self.tabs.get(i).map(|t|&t.content),Some(Content::Shell(sh)) if sh.term.serial_log().is_none()))).flatten());
        let code = current
            .and_then(|i| if self.active == i { self.peer_index() } else { Some(self.active) })
            .or_else(|| {
                ids.clone().find(|&i| {
                    matches!(self.tabs.get(i).map(|t| &t.content), Some(Content::Code(e))
                        if e.origin.peer().is_none_or(|(_, owner)|
                            ssh.and_then(|j| self.tabs[j].desk()).is_some_and(|d| d.owner().ptr_eq(owner))))
                })
            });
        let serial=ids.clone().find(|&i|matches!(self.tabs.get(i).map(|t|&t.content),Some(Content::Shell(sh)) if sh.term.serial_log().is_some()));
        let (Some(shell), Some(editor)) = (terminal, code) else {
            self.status = if triple {
                "请先打开代码、SSH 和串口标签"
            } else {
                "请先打开终端和代码标签"
            }
            .into();
            return;
        };
        let layout = if triple {
            let Some(port) = serial else {
                self.status = "请先连接串口，再选择嵌入式三格".into();
                return;
            };
            Tree::branch(
                Tree::Leaf(editor),
                Tree::pair(shell, port, true, 50),
                false,
                56,
            )
        } else {
            Tree::pair(shell, editor, false, 50)
        };
        let active = if layout.contains(self.active) {
            self.active
        } else {
            editor
        };
        layout.visit(&mut |i| self.paint.tab_names.groups.ungroup(i));
        self.forget_ft_pair();
        self.split = Some(layout);
        self.layout.maximized = false;
        self.select(active);
    }
}

#[cfg(test)]
mod tests {
    use super::Tree;
    #[test]
    fn balanced_and_nested_branches_have_a_four_view_limit() {
        let mut t = Tree::pair(3, 4, false, 60);
        assert!(t.split(4, 8, true));
        assert!(!t.split(8, 8, false));
        assert!(t.split(8, 9, false));
        assert!(!t.split(3, 0, true));
        assert!(t.valid(8, 10));
        assert_eq!(t.next(3, true), 9);
        assert_eq!(t.next(9, false), 3);
        assert_eq!(t.next(4, false), 8);
        assert_eq!(Tree::decode(&t.encode()), Some(t.clone()));
        let left = t
            .remap(&|i| match i {
                4 => None,
                5.. => Some(i - 1),
                _ => Some(i),
            })
            .unwrap();
        assert_eq!(left.encode(), "h60,3,h50,7,8");
        assert_eq!(left.remap(&|i| (i == 3).then_some(i)), Some(Tree::Leaf(3)));
    }
    #[test]
    fn divider_ids_and_extreme_ratios_stay_local() {
        let mut t = Tree::pair(0, 1, false, 52);
        t.split(1, 2, true);
        t.split(2, 3, false);
        t.set_ratio(7, 99);
        t.set_ratio(3, -1);
        assert_eq!(t.encode(), "h52,0,v20,1,h80,2,3");
        assert!(Tree::decode("h60,0,v50,0,2").is_none());
        assert!(Tree::decode("v20,1,h80,2,3,4").is_none());
        assert!(Tree::decode("h20,2,2").is_none());
    }
}
