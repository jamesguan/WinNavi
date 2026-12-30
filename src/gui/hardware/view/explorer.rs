use super::*;
use iced::widget::column;
use space::{Action as Explore, Mode, LIMIT, PAGE};

fn control(label: &'static str, active: bool, action: Explore) -> Item {
    select(label, active, Action::Space(action))
}

pub(super) fn launcher(letters: &str, p: &ThemePaint) -> Item {
    let mut actions = Row::new().spacing(8);
    for letter in letters.split_whitespace() {
        actions = actions.push(
            button(text(format!("Analyze {letter}")).size(14))
                .padding([8, 13])
                .style(theme::btn_primary)
                .on_press(Action::Space(Explore::Scan(format!("{letter}\\").into()))),
        );
    }
    actions = actions.push(control(
        "Choose folder…",
        letters.is_empty(),
        Explore::Choose,
    ));
    card(
        p,
        column![
            text("Space explorer").size(18).font(bold()),
            text("Find the largest folders and files on a volume or in a folder. Read-only scan.")
                .size(14)
                .color(p.text_muted),
            actions.wrap()
        ],
    )
}

fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    for unit in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        value /= 1024.;
        if value < 1024. {
            return format!("{value:.2} {unit}");
        }
    }
    unreachable!()
}

fn path_label(path: &std::path::Path, p: &ThemePaint) -> Item {
    text(path.display().to_string())
        .size(13)
        .color(p.text_muted)
        .wrapping(text::Wrapping::Glyph)
        .into()
}

fn totals(stats: space::Stats) -> String {
    format!(
        "{}   ·   {} files   ·   {} folders   ·   {} skipped",
        size(stats.bytes),
        stats.files,
        stats.folders,
        stats.skipped
    )
}

pub(super) fn panel(state: &space::State, p: &ThemePaint) -> Option<Item> {
    if let Some(path) = &state.pending {
        let failed = state.error.is_some();
        return Some(card(
            p,
            column![
                text(if failed {
                    "Couldn’t analyze this location"
                } else {
                    "Scanning folders…"
                })
                .size(18)
                .font(bold()),
                path_label(path, p),
                text(
                    state
                        .error
                        .clone()
                        .unwrap_or_else(|| totals(state.progress))
                )
                .size(15),
                control(
                    if failed { "Back" } else { "Stop scan" },
                    false,
                    Explore::Back
                )
            ],
        ));
    }
    let report = state.current()?;
    let mut controls = row![control("Drive overview", false, Explore::Close)].spacing(8);
    if state.can_back() {
        controls = controls.push(control("Back", false, Explore::Back));
    }
    controls = controls.push(control("Rescan folder", false, Explore::Rescan));
    let stats = report.stats;
    let mut modes = Row::new().spacing(6);
    for (label, m) in [
        ("By folder", Mode::Children),
        ("Largest folders", Mode::Folders),
        ("Largest files", Mode::Files),
    ] {
        modes = modes.push(control(label, report.mode == m, Explore::Mode(m)));
    }
    let note = match report.mode {
        Mode::Children => format!(
            "Immediate folders include all their contents. Files directly in this location use {}.",
            size(stats.direct)
        ),
        Mode::Folders => {
            "Includes nested folders. Parent totals include their subfolders, so sizes overlap."
                .into()
        }
        Mode::Files => "Individual files across all subfolders, ranked by logical size.".into(),
    };
    let mut body = column![
        controls.wrap(),
        text("Space explorer  ·  Scan complete").size(18).font(bold()),
        path_label(&report.root,p),
        text(totals(stats)).size(16).font(bold()),
        text("Logical sizes can differ from disk usage. Hard links count per path. Inaccessible entries, links to other locations and offline items are skipped.").size(13).color(p.text_muted),
        rule::horizontal(1),
        modes.wrap(),
        text(note).size(14).color(p.text_muted),
    ];
    let rows = report.rows();
    let start = report.page * PAGE;
    let end = (start + PAGE).min(rows.len());
    if rows.is_empty() {
        body = body.push(text("No non-empty items in this view.").size(15));
    } else {
        let mut nav = Row::new().spacing(8).align_y(Alignment::Center).push(
            text(format!(
                "{}–{end} of {}   ·   Top {LIMIT} by size",
                start + 1,
                rows.len()
            ))
            .size(14)
            .width(Length::Fill),
        );
        if start > 0 {
            nav = nav.push(control("Previous", false, Explore::Page(report.page - 1)));
        }
        if end < rows.len() {
            nav = nav.push(control("Next", false, Explore::Page(report.page + 1)));
        }
        body = body.push(nav);
    }
    let folders = report.mode != Mode::Files;
    for entry in &rows[start..end] {
        let percent = 100. * entry.bytes as f64 / stats.bytes as f64;
        let name = entry
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut line = row![
            text(name)
                .wrapping(text::Wrapping::Glyph)
                .width(Length::Fill)
                .size(15)
                .font(bold()),
            text(format!("{}   ·   {percent:.1}%", size(entry.bytes)))
                .size(14)
                .font(bold()),
        ]
        .align_y(Alignment::Center)
        .spacing(10);
        if folders {
            line = line.push(control("Explore", false, Explore::Scan(entry.path.clone())));
        }
        body = body.push(rule::horizontal(1)).push(line).push(meter(
            percent,
            if folders { TEAL } else { BLUE },
            p,
        ));
        if report.mode == Mode::Children {
            body = body.push(
                text(format!("{} files", entry.files))
                    .size(13)
                    .color(p.text_muted),
            );
        } else {
            body = body.push(path_label(&entry.path, p));
        }
    }
    Some(card(p, body))
}
