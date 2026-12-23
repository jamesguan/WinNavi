use super::*;
#[cfg(test)]
mod tests;
use iced::widget::{column, container, scrollable, Space};
use std::collections::HashMap;

pub struct Node {
    parent: usize,
    label: String,
    children: Vec<usize>,
}
#[derive(Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    // One folder per hit, in the report's final sort order.
    folders: Vec<usize>,
}
impl Tree {
    pub fn build(report: &Report) -> Self {
        let mut tree = Tree {
            nodes: vec![Node {
                parent: 0,
                label: "All files".into(),
                children: vec![],
            }],
            folders: Vec::with_capacity(report.hits.len()),
        };
        let mut by_name = HashMap::new();
        for hit in &report.hits {
            let mut parent = 0;
            let mut add = |label: &str| {
                if matches!(label, "" | "." | "..") {
                    return;
                }
                let key = (parent, label.to_lowercase());
                if let Some(&existing) = by_name.get(&key) {
                    parent = existing;
                    return;
                }
                let index = tree.nodes.len();
                // Limit the secondary index for damaged or adversarial directory records.
                if index >= 500_000 {
                    return;
                }
                tree.nodes.push(Node {
                    parent,
                    label: label.to_owned(),
                    children: vec![],
                });
                tree.nodes[parent].children.push(index);
                by_name.insert(key, index);
                parent = index;
            };
            if matches!(hit.kind, "Signature" | "Text fragment") {
                add("Found by signature");
                if let Some((_, ext)) = hit.name.rsplit_once('.') {
                    add(&ext.to_ascii_uppercase())
                }
            } else {
                if let Some(base) = hit.base {
                    add(&format!("NTFS at byte {base}"))
                }
                if let Some(path) = report.original_paths.get(&hit.pos) {
                    if let Some((folders, _)) = path.rsplit_once('\\') {
                        for component in folders.split('\\').take(65) {
                            add(component)
                        }
                    }
                } else if hit.kind.to_ascii_lowercase().contains("bin") {
                    add("Recycle Bin · unknown path");
                } else {
                    add("Unknown location")
                }
            }
            tree.folders.push(parent);
        }
        // Sort only child links. Parents always precede children in the arena.
        for i in 0..tree.nodes.len() {
            let mut children = std::mem::take(&mut tree.nodes[i].children);
            children.sort_by_cached_key(|&id| tree.nodes[id].label.to_lowercase());
            tree.nodes[i].children = children;
        }
        tree
    }
}

#[derive(Default)]
pub struct Browser {
    pub current: usize,
    pub hidden: bool,
    pub direct_only: bool,
    expanded: BTreeSet<usize>,
    pub offsets: HashMap<usize, usize>,
    counts: Vec<usize>,
    checked: Vec<usize>,
    matches: Vec<usize>,
}
const BATCH: usize = 40;
impl Browser {
    pub fn apply(
        &mut self,
        tree: &Tree,
        files: &mut Vec<usize>,
        review: bool,
        selected: &BTreeSet<usize>,
    ) {
        if tree.nodes.is_empty() {
            return;
        }
        self.counts.clear();
        self.counts.resize(tree.nodes.len(), 0);
        for &i in files.iter() {
            self.counts[tree.folders[i]] += 1
        }
        if !self.direct_only {
            for i in (1..tree.nodes.len()).rev() {
                self.counts[tree.nodes[i].parent] += self.counts[i];
            }
        }
        self.matches.clone_from(files);
        self.recount(tree, selected);
        if review {
            return;
        }
        if self.current == 0 && !self.direct_only {
            return;
        }
        self.restrict(tree, self.current, files);
    }
    fn restrict(&self, tree: &Tree, id: usize, files: &mut Vec<usize>) {
        let mut inside = vec![false; tree.nodes.len()];
        inside[id] = true;
        if !self.direct_only {
            for i in 1..tree.nodes.len() {
                if inside[tree.nodes[i].parent] {
                    inside[i] = true
                }
            }
        }
        files.retain(|&i| inside[tree.folders[i]]);
    }
    pub fn mark(&mut self, tree: &Tree, id: usize, on: bool, selected: &mut BTreeSet<usize>) {
        if id >= tree.nodes.len() {
            return;
        }
        let mut files = self.matches.clone();
        self.restrict(tree, id, &mut files);
        for i in files {
            if on {
                selected.insert(i);
            } else {
                selected.remove(&i);
            }
        }
        self.recount(tree, selected);
    }
    pub fn recount(&mut self, tree: &Tree, selected: &BTreeSet<usize>) {
        self.checked.clear();
        self.checked.resize(tree.nodes.len(), 0);
        if selected.is_empty() {
            return;
        }
        for i in &self.matches {
            if selected.contains(i) {
                self.checked[tree.folders[*i]] += 1
            }
        }
        if !self.direct_only {
            for i in (1..tree.nodes.len()).rev() {
                self.checked[tree.nodes[i].parent] += self.checked[i]
            }
        }
    }
    pub fn open(&mut self, tree: &Tree, id: usize) {
        self.current = id;
        let mut at = id;
        while at != 0 {
            self.expanded.insert(at);
            at = tree.nodes[at].parent
        }
    }
    pub fn expand(&mut self, id: usize) {
        if !self.expanded.remove(&id) {
            self.expanded.insert(id);
        }
    }
    fn branch<'a>(
        &self,
        tree: &'a Tree,
        parent: usize,
        depth: usize,
        mut list: iced::widget::Column<'a, Action>,
    ) -> iced::widget::Column<'a, Action> {
        let children = &tree.nodes[parent].children;
        let start = self.offsets.get(&parent).copied().unwrap_or(0);
        let indent = (depth.min(6) * 11) as f32;
        if start > 0 {
            list = list.push(
                btn(
                    "Earlier folders",
                    Action::MoreFolders(parent, start.saturating_sub(BATCH)),
                    false,
                )
                .padding(5),
            );
        }
        for &id in children.iter().skip(start).take(BATCH) {
            let node = &tree.nodes[id];
            let expanded = self.expanded.contains(&id);
            let mut line = row![Space::new().width(indent)]
                .spacing(3)
                .align_y(iced::Alignment::Center);
            if node.children.is_empty() {
                line = line.push(Space::new().width(23));
            } else {
                line = line.push(
                    btn(if expanded { "−" } else { "+" }, Action::Expand(id), false)
                        .padding([4, 6])
                        .width(23),
                );
            }
            let icon = text("\u{e8b7}")
                .font(iced::Font::with_name("Segoe MDL2 Assets"))
                .size(14);
            let total = self.counts[id];
            let checked = self.checked[id];
            let mut mark = iced::widget::checkbox(total > 0 && checked == total).size(16);
            if total > 0 {
                mark = mark.on_toggle(move |on| Action::MarkFolder(id, on))
            }
            line = line.push(mark);
            let title = row![
                icon,
                text(&node.label)
                    .size(13)
                    .width(Length::Fill)
                    .wrapping(iced::widget::text::Wrapping::Glyph),
                text(if checked > 0 && checked < total {
                    format!("{checked}/{total}")
                } else {
                    total.to_string()
                })
                .size(12)
            ]
            .spacing(6)
            .align_y(iced::Alignment::Center);
            line = line.push(
                button(title)
                    .width(Length::Fill)
                    .padding([6, 6])
                    .style(if id == self.current {
                        theme::btn_primary
                    } else {
                        theme::btn_secondary
                    })
                    .on_press(Action::OpenFolder(id)),
            );
            list = list.push(line);
            if expanded {
                list = self.branch(tree, id, depth + 1, list)
            }
        }
        if start + BATCH < children.len() {
            list = list.push(
                btn(
                    format!("More folders ({})", children.len() - start - BATCH),
                    Action::MoreFolders(parent, start + BATCH),
                    false,
                )
                .padding(5),
            )
        }
        list
    }
    pub fn toolbar<'a>(&self, tree: &'a Tree, review: bool) -> Element<'a, Action> {
        if tree.nodes.is_empty() {
            return Space::new().into();
        }
        if review {
            return text("Reviewing all selected files across folders")
                .size(14)
                .font(bold())
                .into();
        }
        let mut path = vec![];
        let mut at = self.current;
        while at != 0 {
            path.push(at);
            at = tree.nodes[at].parent;
        }
        let mut crumbs =
            row![btn("All files", Action::OpenFolder(0), self.current == 0).padding([5, 8])]
                .spacing(5)
                .align_y(iced::Alignment::Center);
        for id in path.into_iter().rev() {
            crumbs = crumbs.push(text("›")).push(
                btn(
                    &tree.nodes[id].label,
                    Action::OpenFolder(id),
                    id == self.current,
                )
                .padding([5, 8]),
            )
        }
        column![
            row![
                btn(
                    if self.hidden {
                        "Show folders"
                    } else {
                        "Hide folders"
                    },
                    Action::TreeVisible(self.hidden),
                    false
                ),
                btn(
                    "Up",
                    Action::OpenFolder(tree.nodes[self.current].parent),
                    false
                )
                .on_press_maybe(
                    (self.current != 0)
                        .then_some(Action::OpenFolder(tree.nodes[self.current].parent))
                ),
                iced::widget::checkbox(!self.direct_only)
                    .label("Include subfolders")
                    .on_toggle(Action::Recursive)
            ]
            .spacing(10)
            .align_y(iced::Alignment::Center)
            .wrap(),
            crumbs.wrap()
        ]
        .spacing(8)
        .into()
    }
    pub fn panel<'a>(&self, tree: &'a Tree, compact: bool) -> Element<'a, Action> {
        let list = column![btn(
            format!("All files  ({})", self.counts[0]),
            Action::OpenFolder(0),
            self.current == 0
        )
        .width(Length::Fill)]
        .spacing(3);
        let content = self.branch(tree, 0, 0, list);
        container(
            scrollable(content.padding(iced::Padding::new(0.).right(12))).height(if compact {
                200.
            } else {
                455.
            }),
        )
        .width(if compact {
            Length::Fill
        } else {
            Length::Fixed(228.)
        })
        .into()
    }
}
