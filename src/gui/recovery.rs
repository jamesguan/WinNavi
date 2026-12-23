mod ntfs;
mod preview;
mod progress;
mod signatures;
mod tree;
mod types;
use types::{Criteria, Types};
mod scan;
mod source;
#[cfg(test)]
mod tests;
use super::{navigation::bold, theme};
use iced::{
    widget::{button, column, pick_list, progress_bar, row, rule, text, text_input},
    Element, Length,
};
use source::Source;
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Image(PathBuf),
    Device(u32, String, bool),
}
impl std::fmt::Display for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Image(p) => write!(f, "{}", p.display()),
            Self::Device(_, s, _) => write!(f, "{s}"),
        }
    }
}
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Deep,
    Lost,
    Files,
    BinDeleted,
    BinCurrent,
    Deleted,
    Desktop,
    Documents,
    Downloads,
}
impl Mode {
    fn folder(self) -> Option<&'static str> {
        match self {
            Self::Desktop => Some("Desktop"),
            Self::Documents => Some("Documents"),
            Self::Downloads => Some("Downloads"),
            _ => None,
        }
    }
    fn bin(self) -> bool {
        matches!(self, Self::BinDeleted | Self::BinCurrent)
    }
    fn scope(self) -> &'static str {
        match self {
            Self::BinDeleted => "Deleted from Recycle Bin",
            Self::BinCurrent => "Still in Recycle Bin",
            Self::Deleted => "All deleted files",
            Self::Desktop => "Desktop",
            Self::Downloads => "Downloads",
            Self::Documents => "Documents",
            Self::Deep => "Deep scan",
            Self::Lost => "Lost partitions",
            Self::Files => "File signatures",
        }
    }
}
#[derive(Debug, Clone)]
pub enum Action {
    Refresh,
    Image,
    Choose(Input),
    Mode(Mode),
    Scan,
    Cancel,
    Search(String),
    Pattern(String),
    All,
    SelectedOnly(bool),
    Type(bool, Option<types::Kind>),
    Preview(usize),
    ClosePreview,
    Listen,
    Toggle(usize),
    Page(usize),
    Mark(bool),
    Export,
    Dismiss,
    Reveal,
    Destinations,
    Browse,
    Volume(Option<u64>),
    OpenFolder(usize),
    MarkFolder(usize, bool),
    Expand(usize),
    MoreFolders(usize, usize),
    Recursive(bool),
    TreeVisible(bool),
    Details,
    Clear,
}
struct Hit {
    name: String,
    kind: &'static str,
    size: u64,
    pos: u64,
    parts: Vec<(u64, u64)>,
    inline: Option<Vec<u8>>,
    base: Option<u64>,
}
#[derive(Default)]
struct Report {
    tree: tree::Tree,
    pattern: Criteria,
    original_paths: std::collections::HashMap<u64, String>,
    hits: Vec<Hit>,
    volumes: Vec<ntfs::Volume>,
    total: u64,
    scanned: u64,
    unread: u64,
    omitted: usize,
    aborted: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Complete,
    Stopped,
    Incomplete,
}
impl Outcome {
    fn title(self) -> &'static str {
        match self {
            Self::Complete => "Recovery complete",
            Self::Stopped => "Recovery stopped",
            Self::Incomplete => "Recovery incomplete",
        }
    }
}
enum Event {
    Progress(f32, String),
    Saving(progress::Update),
    Finished(Outcome, String),
    Found(Vec<Input>),
    Preview(usize, preview::Preview),
    Played,
    Done(Source, Arc<Report>),

    Error(String),
}
#[derive(Default)]
pub struct State {
    browser: tree::Browser,
    details: bool,
    devices: Vec<Input>,
    input: Option<Input>,
    mode: Mode,
    source: Option<Source>,
    destinations: Vec<source::Destination>,
    destination: Option<source::Destination>,

    target_status: String,
    report: Arc<Report>,
    selected: BTreeSet<usize>,
    selected_only: bool,
    scan_types: Types,
    result_types: Types,
    preview: Option<(usize, preview::Preview)>,
    pattern: String,
    filtered: Vec<usize>,
    search: String,
    volume: Option<u64>,
    page: usize,
    progress: f32,
    saving: Option<progress::Update>,
    outcome: Option<Outcome>,
    reveal_error: String,
    status: String,
    stop: Arc<AtomicBool>,
    rx: Option<mpsc::Receiver<Event>>,
}
const PAGE: usize = 12;
fn bytes(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.2} GiB", n as f64 / 1073741824.)
    } else if n >= 1 << 20 {
        format!("{:.2} MiB", n as f64 / 1048576.)
    } else if n >= 1024 {
        format!("{:.1} KiB", n as f64 / 1024.)
    } else {
        format!("{n} B")
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed)
    }
}
impl State {
    pub fn can_restart(&self) -> bool {
        self.rx.is_none() && self.source.is_none()
    }
    fn clear(&mut self) {
        self.browser = tree::Browser::default();
        self.details = false;
        self.outcome = None;
        self.reveal_error.clear();
        self.preview = None;
        self.result_types = Types::default();
        self.selected_only = false;
        self.filtered.clear();
        self.report = Arc::default();
        self.source = None;
        self.destination = None;
        self.destinations.clear();
        self.target_status.clear();
        self.status.clear();
        self.progress = 0.;
        self.saving = None;
        self.selected.clear();
        self.search.clear();
        self.volume = None;
        self.page = 0;
    }
    fn spawn(
        &mut self,
        label: &str,
        job: impl FnOnce(mpsc::Sender<Event>, Arc<AtomicBool>) -> io::Result<Event> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.stop = Arc::new(AtomicBool::new(false));
        let stop = self.stop.clone();
        self.rx = Some(rx);
        self.status = label.into();
        self.progress = 0.;
        self.saving = None;
        thread::spawn(move || {
            let event = job(tx.clone(), stop).unwrap_or_else(|e| Event::Error(e.to_string()));
            let _ = tx.send(event);
        });
    }
    pub fn poll(&mut self) {
        while let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(Event::Saving(update)) => {
                    self.saving = Some(update);
                    continue;
                }

                Ok(Event::Progress(p, s)) => {
                    self.progress = p;
                    self.status = s;
                    continue;
                }
                Ok(Event::Found(devices)) => {
                    self.status = format!("{} disks available. Select a source.", devices.len());
                    self.devices = devices;
                }
                Ok(Event::Done(src, r)) => {
                    self.progress = r.scanned as f32 / r.total as f32;
                    let end = if r.aborted {
                        "Stopped after repeated read errors"
                    } else if r.scanned < r.total {
                        "Stopped"
                    } else {
                        "Scan complete"
                    };
                    self.status=format!("{end}   ·   {} scanned   ·   {} unreadable   ·   {} omitted or unmapped records",bytes(r.scanned),bytes(r.unread),r.omitted);
                    self.report = r;
                    self.filter();
                    self.source = Some(src);
                    self.refresh_targets();
                }
                Ok(Event::Preview(i, v)) => {
                    self.preview = Some((i, v));
                    self.status = "Preview ready".into()
                }
                Ok(Event::Played) => self.status = "Preview finished".into(),
                Ok(Event::Finished(outcome, s)) => {
                    self.outcome = Some(outcome);
                    self.reveal_error.clear();
                    self.status = format!("{}   ·   {s}", outcome.title());
                    if outcome == Outcome::Complete {
                        self.selected_only = false;
                        self.selected.clear();
                        self.page = 0;
                        self.filter();
                    }
                }
                Ok(Event::Error(s)) => self.status = format!("Failed — {s}"),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => self.status = "Recovery worker ended unexpectedly.".into(),
            }
            self.saving = None;
            self.rx = None;
        }
    }
    fn matches(&self) -> impl Iterator<Item = usize> + '_ {
        self.filtered.iter().copied()
    }
    fn filter(&mut self) {
        let q = self.search.trim().to_lowercase();
        self.filtered = self
            .report
            .hits
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                (if self.selected_only {
                    self.selected.contains(&i)
                } else {
                    self.result_types.accepts(&h.name)
                        && self.volume.is_none_or(|v| h.base == Some(v))
                        && (q.is_empty()
                            || h.kind.to_lowercase().contains(&q)
                            || h.name.to_lowercase().contains(&q)
                            || self
                                .report
                                .original_paths
                                .get(&h.pos)
                                .is_some_and(|p| p.to_lowercase().contains(&q)))
                })
                .then_some(i)
            })
            .collect();
        self.browser.apply(
            &self.report.tree,
            &mut self.filtered,
            self.selected_only,
            &self.selected,
        );
    }
    fn refresh_targets(&mut self) {
        self.destination = None;
        self.destinations.clear();
        let Some(src) = &self.source else { return };
        match src.disks() {
            Ok(disks) => {
                self.destinations = source::available(&disks);
                self.target_status = if self.destinations.is_empty() {
                    format!("Source disk {disks:?} protected. Connect another physical disk and refresh.")
                } else {
                    format!("Source disk {disks:?} excluded. Choose a different disk and an existing folder.")
                }
            }
            Err(e) => {
                self.target_status = format!("Cannot verify the source disk. Saving blocked. {e}")
            }
        }
    }
    fn select_folder(&mut self, folder: PathBuf) -> bool {
        self.destination = None;
        let Some(src) = &self.source else {
            return false;
        };
        match src
            .disks()
            .and_then(|ids| source::destination(&folder, &ids))
        {
            Ok(dir) => {
                self.target_status = format!("Verified destination   ·   {dir}");
                self.destination = Some(dir);
                true
            }
            Err(e) => {
                self.target_status = format!("Saving blocked. {e}");
                false
            }
        }
    }
    fn browse(&mut self) -> bool {
        let mut dialog =
            rfd::FileDialog::new().set_title("Recover to a folder on another physical disk");
        if let Some(d) = self.destination.as_ref().or(self.destinations.first()) {
            dialog = dialog.set_directory(&d.folder);
        }
        dialog
            .pick_folder()
            .is_some_and(|path| self.select_folder(path))
    }
    pub fn update(&mut self, a: Action) {
        if self.rx.is_some() {
            if matches!(a, Action::Cancel) {
                self.stop.store(true, Ordering::Relaxed);
                self.status = "Stopping…".into()
            }
            return;
        }
        match a {
            Action::Refresh => {
                self.clear();
                self.input = None;
                self.spawn("Reading disk list…", |_, _| {
                    Ok(Event::Found(
                        super::hardware::recovery_drives()
                            .into_iter()
                            .map(|(n, s, ssd)| Input::Device(n, s, ssd))
                            .collect(),
                    ))
                })
            }
            Action::Image => {
                if let Some(p) = rfd::FileDialog::new()
                    .set_title("Select a raw disk image")
                    .pick_file()
                {
                    self.clear();
                    self.input = Some(Input::Image(p));
                }
            }
            Action::Choose(d) => {
                self.clear();
                self.input = Some(d)
            }
            Action::Mode(m) => {
                if self.mode != m {
                    self.clear();
                    self.mode = m
                }
            }
            Action::Scan => {
                let Some(input) = self.input.clone() else {
                    return;
                };
                self.clear();
                let mode = self.mode;
                let pattern = Criteria {
                    types: self.scan_types,
                    query: self.pattern.trim().to_lowercase(),
                };
                self.spawn("Opening source read-only…", move |tx, stop| {
                    let mut src = Source::open(&input)?;
                    let ssd = matches!(input, Input::Device(_, _, true));
                    let report = scan::run(&mut src, mode, ssd, pattern, &stop, |p, s| {
                        let _ = tx.send(Event::Progress(p, s));
                    });
                    Ok(Event::Done(src, Arc::new(report)))
                })
            }
            Action::Cancel => {}
            Action::Type(true, k) => self.scan_types.toggle(k),
            Action::Type(false, k) => {
                self.result_types.toggle(k);
                self.selected_only = false;
                self.filter();
                self.page = 0
            }
            Action::SelectedOnly(on) => {
                self.selected_only = on;
                self.page = 0;
                self.filter()
            }
            Action::Preview(i) => {
                let Some(src) = &self.source else { return };
                if i >= self.report.hits.len() {
                    return;
                }
                let Ok(file) = src.file.try_clone() else {
                    self.status = "Source unavailable".into();
                    return;
                };
                let mut reader = Source {
                    file,
                    len: src.len,
                    sector: src.sector,
                    disk: src.disk,
                };
                let r = self.report.clone();
                self.preview = None;
                self.spawn("Reading preview into memory…", move |_, stop| {
                    let v = preview::load(&mut reader, &r.hits[i], &stop)?;
                    if stop.load(Ordering::Relaxed) {
                        return Err(io::Error::other("Preview cancelled"));
                    }
                    Ok(Event::Preview(i, v))
                });
            }
            Action::ClosePreview => self.preview = None,
            Action::Listen => {
                if let Some(sound) = self.preview.as_ref().and_then(|(_, v)| v.audio.clone()) {
                    self.spawn("Playing audio sample…", move |_, stop| {
                        preview::play(sound, &stop)?;
                        Ok(Event::Played)
                    });
                }
            }
            Action::Pattern(s) => self.pattern = s,
            Action::All => {
                self.selected.extend(self.filtered.iter().copied());
                self.browser.recount(&self.report.tree, &self.selected)
            }
            Action::MarkFolder(id, on) => {
                self.browser
                    .mark(&self.report.tree, id, on, &mut self.selected)
            }
            Action::Search(s) => {
                self.selected_only = false;
                self.search = s;
                self.filter();
                self.page = 0
            }
            Action::Page(n) => self.page = n,
            Action::OpenFolder(id) => {
                if id >= self.report.tree.nodes.len() {
                    return;
                }
                self.browser.open(&self.report.tree, id);
                self.selected_only = false;
                self.filter();
                self.page = 0
            }
            Action::Expand(id) => self.browser.expand(id),
            Action::MoreFolders(id, start) => {
                self.browser.offsets.insert(id, start);
            }
            Action::Recursive(on) => {
                self.browser.direct_only = !on;
                self.filter();
                self.page = 0
            }
            Action::Details => self.details = !self.details,
            Action::TreeVisible(show) => self.browser.hidden = !show,
            Action::Volume(v) => {
                self.browser.current = 0;
                self.selected_only = false;
                self.volume = v;
                self.filter();
                self.page = 0
            }
            Action::Toggle(i) => {
                if i >= self.report.hits.len() {
                    return;
                }
                if !self.selected.remove(&i) {
                    self.selected.insert(i);
                }
                if self.selected_only {
                    self.filter();
                    self.page = self.page.min(self.filtered.len().saturating_sub(1) / PAGE)
                } else {
                    self.browser.recount(&self.report.tree, &self.selected)
                }
            }
            Action::Mark(true) => {
                let list: Vec<_> = self.matches().skip(self.page * PAGE).take(PAGE).collect();
                self.selected.extend(list);
                self.browser.recount(&self.report.tree, &self.selected)
            }
            Action::Mark(false) => {
                self.selected.clear();
                self.selected_only = false;
                self.filter();
                self.page = 0
            }
            Action::Clear => {
                self.clear();
                self.input = None
            }
            Action::Destinations => self.refresh_targets(),
            Action::Browse => {
                self.browse();
            }
            Action::Dismiss => self.outcome = None,
            Action::Reveal => {
                if let Some(dir) = &self.destination {
                    self.reveal_error.clear();
                    let result = (|| -> io::Result<()> {
                        let src = self
                            .source
                            .as_ref()
                            .ok_or_else(|| io::Error::other("Source unavailable"))?;
                        if source::destination(&dir.folder, &src.disks()?)? != *dir {
                            return Err(io::Error::other("Destination changed"));
                        }
                        let root = std::env::var_os("SystemRoot")
                            .ok_or_else(|| io::Error::other("Windows folder unavailable"))?;
                        std::process::Command::new(PathBuf::from(root).join("explorer.exe"))
                            .arg(&dir.folder)
                            .spawn()?;
                        Ok(())
                    })();
                    if let Err(e) = result {
                        self.reveal_error = format!("Could not open folder. {e}")
                    }
                }
            }
            Action::Export => {
                if self.source.is_none() || self.selected.is_empty() {
                    return;
                }
                let Some(src) = &self.source else { return };
                let Some(dir) = self.destination.clone() else {
                    return;
                };
                let mut src = match src.file.try_clone() {
                    Ok(file) => Source {
                        file,
                        len: src.len,
                        sector: src.sector,
                        disk: src.disk,
                    },
                    Err(e) => {
                        self.status = e.to_string();
                        return;
                    }
                };
                let chosen = self.selected.clone();
                let r = self.report.clone();
                self.spawn("Checking destination…", move |tx, stop| {
                    match src
                        .disks()
                        .and_then(|ids| source::destination(&dir.folder, &ids))
                    {
                        Ok(d) if d == dir => {}
                        _ => {
                            return Ok(Event::Finished(
                                Outcome::Incomplete,
                                "No copies made. Choose a verified destination again.".into(),
                            ))
                        }
                    }
                    let total = chosen
                        .iter()
                        .fold(0u64, |sum, &id| sum.saturating_add(r.hits[id].size));
                    let mut transfer = progress::Transfer::new(total, chosen.len());
                    let mut error = None;
                    for &id in &chosen {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let h = &r.hits[id];
                        let mut written = 0;
                        transfer.update(h, 0, &tx);
                        let result = source::save(&mut src, h, &dir, &stop, |n| {
                            written += n;
                            transfer.update(h, written, &tx);
                        });
                        if result.is_err() && stop.load(Ordering::Relaxed) {
                            break;
                        }
                        transfer.finish(h.size, result.is_ok());
                        if let Err(e) = result {
                            error = Some(e)
                        }
                    }
                    let summary = transfer.summary();
                    if transfer.complete() {
                        return Ok(Event::Finished(Outcome::Complete, summary));
                    }
                    if stop.load(Ordering::Relaxed) {
                        return Ok(Event::Finished(
                            Outcome::Stopped,
                            format!("{summary}. Selection retained."),
                        ));
                    }
                    Ok(Event::Finished(
                        Outcome::Incomplete,
                        format!(
                            "{summary}. Selection retained. {}",
                            error.map(|e| e.to_string()).unwrap_or_default()
                        ),
                    ))
                })
            }
        }
    }
}
fn btn<'a>(title: impl Into<String>, a: Action, active: bool) -> iced::widget::Button<'a, Action> {
    button(text(title.into()).size(14))
        .style(if active {
            theme::btn_primary
        } else {
            theme::btn_secondary
        })
        .padding([8, 12])
        .on_press(a)
}
impl State {
    pub fn view(&self, dark: bool, compact: bool) -> Element<'_, Action> {
        let p = theme::ThemePaint::get(dark);
        let note = |s: &'static str| text(s).size(14).color(p.text_muted);
        let mut body=column![
            text("Read-only source   ·   Saves new copies only on another disk").size(14).color(p.text_muted),
            text("Recover files from a disk or raw image").font(bold()).size(19),
            note("Stop using the affected disk. Work from a raw image if the drive is failing or contains your running OS. Overwritten or trimmed data may be gone permanently."),
        ].spacing(12);
        if self.rx.is_some() {
            let stopping = self.stop.load(Ordering::Relaxed);
            if let Some(info) = &self.saving {
                return column![
                    row![
                        text(if stopping {
                            "Stopping recovery…"
                        } else {
                            "Recovering files"
                        })
                        .size(21)
                        .font(bold())
                        .width(Length::Fill),
                        text(format!("{:.1}%", info.overall * 100.))
                            .size(21)
                            .font(bold())
                    ],
                    progress_bar(0.0..=1.0, info.overall).girth(16),
                    text(&info.totals).size(15),
                    text(&info.rate).size(14).color(p.text_muted),
                    rule::horizontal(1),
                    text(&info.file)
                        .size(15)
                        .wrapping(iced::widget::text::Wrapping::Glyph),
                    progress_bar(0.0..=1.0, info.current).girth(8),
                    text(&self.target_status).size(14).color(p.text_muted),
                    btn("Stop recovery", Action::Cancel, false)
                        .on_press_maybe((!stopping).then_some(Action::Cancel))
                ]
                .spacing(14)
                .into();
            }
            if self.progress > 0. {
                body = body.push(
                    text(format!("Scanning   ·   {:.1}%", self.progress * 100.)).font(bold()),
                );
            }
            return body
                .push(text(&self.status))
                .push(progress_bar(0.0..=1.0, self.progress))
                .push(btn("Stop", Action::Cancel, false))
                .into();
        }
        if let Some(outcome) = self.outcome {
            let ok = outcome == Outcome::Complete;
            let mut result = column![text(outcome.title()).size(27).font(bold()).color(if ok {
                theme::on_color(dark)
            } else {
                theme::status_err_color()
            })]
            .spacing(16);
            if ok {
                result = result.push(
                    row![
                        progress_bar(0.0..=1.0, 1.)
                            .style(iced::widget::progress_bar::success)
                            .girth(16),
                        text("100%").font(bold())
                    ]
                    .align_y(iced::Alignment::Center)
                    .spacing(12),
                )
            }
            result = result.push(
                text(
                    self.status
                        .strip_prefix(outcome.title())
                        .unwrap_or(&self.status)
                        .trim_start_matches([' ', '·']),
                )
                .size(17),
            );
            if let Some(dir) = &self.destination {
                result = result
                    .push(rule::horizontal(1))
                    .push(text("Recovery destination").font(bold()))
                    .push(
                        text(dir.folder.display().to_string())
                            .size(16)
                            .wrapping(iced::widget::text::Wrapping::Glyph),
                    )
            }
            return result.push(row![btn("Open folder",Action::Reveal,true),btn("Back to results",Action::Dismiss,false)].spacing(10).wrap())
                .push(text(&self.reveal_error).size(14))
                .push(note("Check the copies before opening them. Damaged source data may still produce incomplete files.")).into();
        }
        if let Some((i, v)) = &self.preview {
            let h = &self.report.hits[*i];
            return body
                .push(
                    row![
                        btn("Back to results", Action::ClosePreview, false),
                        btn(
                            if self.selected.contains(i) {
                                "Remove from selection"
                            } else {
                                "Select for recovery"
                            },
                            Action::Toggle(*i),
                            true
                        )
                    ]
                    .spacing(10)
                    .wrap(),
                )
                .push(text(h.name.clone()).font(bold()).size(18))
                .push(text(format!(
                    "{}   ·   {}   ·   byte {}",
                    bytes(h.size),
                    h.kind,
                    h.pos
                )))
                .push(
                    text(
                        self.report
                            .original_paths
                            .get(&h.pos)
                            .map(|p| format!("Recorded path   ·   {p}"))
                            .unwrap_or_default(),
                    )
                    .size(14),
                )
                .push(v.view())
                .into();
        }
        if self.source.is_none() {
            body = body.push(
                row![
                    btn("Find disks", Action::Refresh, false),
                    btn("Open raw image", Action::Image, false)
                ]
                .spacing(8)
                .wrap(),
            );
            if !self.devices.is_empty() {
                let selected = self
                    .input
                    .as_ref()
                    .filter(|i| matches!(i, Input::Device(..)));
                body = body.push(
                    pick_list(self.devices.as_slice(), selected, Action::Choose)
                        .placeholder("Select a physical disk")
                        .width(Length::Fill),
                );
            }
            if let Some(input) = &self.input {
                body=body.push(text(input.to_string()).font(bold()).size(15)).push(note(match input{
                    Input::Device(_,_,true)=>"SSD  ·  Sequential reads with zero-block skipping. TRIM can remove deleted content.",
                    Input::Device(..)=>"HDD / other  ·  Large sequential reads to reduce head movement.",
                    _=>"Raw image  ·  Flat sector copies such as IMG, DD or RAW. Compressed containers are unsupported."
                }));
            }
            body = body
                .push(rule::horizontal(1))
                .push(
                    row![
                        btn(
                            "Deep scan",
                            Action::Mode(Mode::Deep),
                            self.mode == Mode::Deep
                        ),
                        btn(
                            "Lost partitions",
                            Action::Mode(Mode::Lost),
                            self.mode == Mode::Lost
                        ),
                        btn(
                            "File signatures",
                            Action::Mode(Mode::Files),
                            self.mode == Mode::Files
                        )
                    ]
                    .spacing(8)
                    .wrap(),
                )
                .push(text("Special locations   ·   NTFS").font(bold()));
            let mut special = row![].spacing(6);
            for m in [
                Mode::BinDeleted,
                Mode::BinCurrent,
                Mode::Deleted,
                Mode::Desktop,
                Mode::Documents,
                Mode::Downloads,
            ] {
                special = special.push(btn(m.scope(), Action::Mode(m), self.mode == m))
            }
            body=body.push(special.wrap()).push(note(match self.mode{
                Mode::BinDeleted=>"Find deleted Recycle Bin files, including candidates left after emptying the bin. Original names require surviving metadata.",
                Mode::BinCurrent=>"Find files still marked in use in the Recycle Bin. Saving copies leaves the bin unchanged.",
                Mode::Deleted=>"Find deleted NTFS files across the source, including files that bypassed the Recycle Bin.",
                Mode::Desktop|Mode::Documents|Mode::Downloads=>"Find deleted files under folders with this name across user profiles, including matching original paths from the Recycle Bin.",
                Mode::Deep=>"Best after an OS reinstall. Search the entire source for NTFS records, backup boot sectors and file signatures, including unallocated space.",
                Mode::Lost=>"Search the whole disk for NTFS metadata, including old volumes. Recover named files without rebuilding the partition table.",
                Mode::Files=>"Look for contiguous files by signature, including PDF, SWF, MP4, MP3, JPG, PNG, BMP, WebP, ZIP, WAV and AVI. Select Text explicitly to include possible text fragments."
            }));
            body=body.push(text("File types to search for").font(bold())).push(self.scan_types.buttons(true)).push(text_input("Optional name or extension filter, e.g. .jpg", &self.pattern).on_input(Action::Pattern).padding(9))
                .push(note("Select multiple types or leave All types active. Some formats need filenames. Selecting Text adds possible text fragments to signature searches."));
            if self.input.is_some() {
                body = body.push(btn("Start read-only scan", Action::Scan, true))
            } else {
                body=body.push(note("Physical disks may require administrator access. Scans start only after you select a source and press Start."))
            }
            return body.push(text(&self.status).size(14)).into();
        }
        let r = &self.report;
        body = column![
            row![
                text(format!(
                    "{}   ·   {} files",
                    self.mode.scope(),
                    r.hits.len()
                ))
                .width(Length::Fill)
                .font(bold()),
                btn(
                    if self.details {
                        "Hide details"
                    } else {
                        "Scan details"
                    },
                    Action::Details,
                    self.details
                ),
                btn("New scan", Action::Clear, false)
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
            text(&self.status).size(13).color(p.text_muted)
        ]
        .spacing(8);
        if self.details {
            body=body.push(text(self.input.as_ref().unwrap().to_string()).size(14))
                .push(note("Candidates can include current files, duplicates and damaged data. Save copies to another disk and verify them before opening."));
        }
        if (self.details || self.volume.is_some()) && r.volumes.len() > 1 {
            let mut choices = row![btn(
                "All results",
                Action::Volume(None),
                self.volume.is_none()
            )]
            .spacing(6);
            for v in r.volumes.iter().take(24) {
                choices = choices.push(btn(
                    format!(
                        "{} at {}{}",
                        bytes(v.end - v.base),
                        v.base,
                        if v.backup { " · backup" } else { "" }
                    ),
                    Action::Volume(Some(v.base)),
                    self.volume == Some(v.base),
                ))
            }
            body=body.push(note("Filter by NTFS volume size and starting byte. Unmapped and signature results appear under All results.")).push(choices.wrap());
        }
        body = body.push(rule::horizontal(1)).push(
            row![
                btn(
                    if self.destination.is_some() {
                        "Change folder…"
                    } else {
                        "Choose recovery folder…"
                    },
                    Action::Browse,
                    true
                ),
                btn("Refresh disks", Action::Destinations, false),
                text(&self.target_status).size(13).width(Length::Fill)
            ]
            .spacing(8)
            .wrap(),
        );
        if self.mode.bin() || self.mode.folder().is_some() {
            body=body.push(note("Special locations rely on surviving records. Possible matches may be incomplete. Try Deep scan if files are missing."))
        }
        body = body
            .push(rule::horizontal(1))
            .push(self.result_types.buttons(false))
            .push(
                iced::widget::checkbox(self.selected_only)
                    .label("Selected only · review files across all folders")
                    .on_toggle(Action::SelectedOnly),
            );
        let count = self.matches().count();
        if !self.selected_only && !self.selected.is_empty() {
            let visible = self
                .filtered
                .iter()
                .filter(|id| self.selected.contains(*id))
                .count();
            if visible < self.selected.len() {
                body = body.push(
                    text(format!(
                        "{} checked files are hidden by filters and will also be saved.",
                        self.selected.len() - visible
                    ))
                    .size(14)
                    .font(bold()),
                );
            }
        }
        let size = self
            .selected
            .iter()
            .fold(0u64, |s, &i| s.saturating_add(r.hits[i].size));
        body = body
            .push(
                text_input(
                    "Search by filename, folder path, extension or recovery method",
                    &self.search,
                )
                .on_input(Action::Search)
                .padding(9),
            )
            .push(
                row![
                    btn("Select page", Action::Mark(true), false),
                    btn(
                        if self.browser.current != 0 && !self.selected_only {
                            "Select folder matches"
                        } else {
                            "Select matches"
                        },
                        Action::All,
                        false
                    ),
                    btn("Clear selection", Action::Mark(false), false),
                    btn(
                        format!("Save {} selected  ·  {}", self.selected.len(), bytes(size)),
                        Action::Export,
                        true
                    )
                    .on_press_maybe(
                        (!self.selected.is_empty() && self.destination.is_some())
                            .then_some(Action::Export)
                    )
                ]
                .spacing(8)
                .wrap(),
            )
            .push(self.browser.toolbar(&r.tree, self.selected_only));
        let mut files = column![].spacing(8).width(Length::Fill).push(
            row![
                btn("Previous", Action::Page(self.page.saturating_sub(1)), false),
                text(format!(
                    "{count} matches   ·   Page {} of {}",
                    self.page + 1,
                    count.div_ceil(PAGE).max(1)
                ))
                .size(14),
                btn("Next", Action::Page(self.page + 1), false).on_press_maybe(
                    ((self.page + 1) * PAGE < count).then_some(Action::Page(self.page + 1))
                )
            ]
            .spacing(10)
            .align_y(iced::Alignment::Center)
            .wrap(),
        );
        if count == 0 {
            files = files.push(note(if self.browser.direct_only && !self.selected_only {
                "No direct matches. Try Include subfolders or select another folder."
            } else {
                "No matching files. Check the selected folder and filters."
            }));
        }
        for i in self.matches().skip(self.page * PAGE).take(PAGE) {
            let h = &r.hits[i];
            let mut file = column![
                iced::widget::checkbox(self.selected.contains(&i))
                    .on_toggle(move |_| Action::Toggle(i))
                    .label(&h.name)
                    .width(Length::Fill),
                text(format!(
                    "{}   ·   {}   ·   byte {}",
                    h.kind,
                    bytes(h.size),
                    h.pos
                ))
                .size(12)
                .color(p.text_muted)
            ]
            .spacing(4)
            .width(Length::Fill);
            if let Some((folder, _)) = r
                .original_paths
                .get(&h.pos)
                .and_then(|s| s.rsplit_once('\\'))
            {
                if !folder.is_empty() && (self.selected_only || !self.browser.direct_only) {
                    file = file.push(
                        text(folder)
                            .size(12)
                            .color(p.text_muted)
                            .wrapping(iced::widget::text::Wrapping::Glyph),
                    )
                }
            }
            files = files.push(rule::horizontal(1)).push(
                row![file, btn("Preview", Action::Preview(i), false)]
                    .spacing(8)
                    .align_y(iced::Alignment::Center),
            );
        }
        if self.browser.hidden || self.selected_only || r.tree.nodes.is_empty() {
            body = body.push(files);
        } else {
            let folders = self.browser.panel(&r.tree, compact);
            if compact {
                body = body.push(folders).push(files)
            } else {
                body = body.push(row![folders, files].spacing(14))
            }
        }
        body.into()
    }
}
