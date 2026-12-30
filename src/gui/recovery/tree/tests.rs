use super::*;

fn report() -> Report {
    let mut r = Report::default();
    for (id, (name, path, kind)) in [
        ("one.txt", Some(r"Users\Jamie\one.txt"), "Deleted"),
        ("two.jpg", Some(r"Users\Jamie\Photos\two.jpg"), "NTFS"),
        (
            "three.txt",
            Some(r"users\Jamie\Photos\three.txt"),
            "Deleted",
        ),
        ("lost.bin", None, "NTFS"),
        ("image.jpg", None, "Signature"),
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(s) = path {
            r.original_paths.insert(id as u64, s.into());
        }
        r.hits.push(Hit {
            name: name.into(),
            pos: id as u64,
            size: 10,
            kind,
            base: None,
            inline: None,
            parts: vec![],
        })
    }
    r.tree = Tree::build(&r);
    r
}
fn node(s: &State, label: &str) -> usize {
    s.report
        .tree
        .nodes
        .iter()
        .position(|n| n.label == label)
        .unwrap()
}
#[test]
fn expand_navigate_and_filter() {
    let mut s = State::default();
    s.report = Arc::new(report());
    s.filter();
    let jamie = node(&s, "Jamie");
    let photos = node(&s, "Photos");
    assert_eq!(s.browser.counts[node(&s, "Users")], 3);
    s.update(Action::OpenFolder(jamie));
    assert_eq!(s.filtered, [0, 1, 2]);
    s.update(Action::Recursive(false));
    assert_eq!(s.filtered, [0]);
    s.update(Action::OpenFolder(photos));
    assert_eq!(s.filtered, [1, 2]);
    s.update(Action::Expand(jamie));
    assert!(!s.browser.expanded.contains(&jamie));
    assert_eq!(s.browser.current, photos);
    s.update(Action::Search(".txt".into()));
    assert_eq!(s.filtered, [2]);
    s.update(Action::Search(String::new()));
    s.update(Action::OpenFolder(node(&s, "Unknown location")));
    assert_eq!(s.filtered, [3]);
    s.update(Action::OpenFolder(node(&s, "JPG")));
    assert_eq!(s.filtered, [4]);
    let _ = s.browser.panel(&s.report.tree, false);
    let _ = s.browser.toolbar(&s.report.tree, false);
}
#[test]
fn folder_checks_preserve_hidden_selection() {
    let mut s = State::default();
    s.report = Arc::new(report());
    let jamie = node(&s, "Jamie");
    s.update(Action::Toggle(4));
    s.update(Action::Search(".txt".into()));
    s.update(Action::MarkFolder(jamie, true));
    assert_eq!(s.selected, BTreeSet::from([0, 2, 4]));
    s.update(Action::Search(String::new()));
    assert_eq!(s.browser.checked[jamie], 2);
    s.update(Action::Recursive(false));
    s.update(Action::MarkFolder(jamie, false));
    assert_eq!(s.selected, BTreeSet::from([2, 4]));
    s.update(Action::SelectedOnly(true));
    assert_eq!(s.filtered, [2, 4]);
    s.update(Action::Clear);
    assert!(s.browser.matches.is_empty());
}
