use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    fs::{self, ReadDir},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

pub const LIMIT: usize = 100;
pub const PAGE: usize = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Children,
    Folders,
    Files,
}

#[derive(Clone, Debug)]
pub enum Action {
    Choose,
    Scan(PathBuf),
    Rescan,
    Back,
    Close,
    Mode(Mode),
    Page(usize),
}

#[derive(Default, Copy, Clone)]
pub struct Stats {
    pub bytes: u64,
    pub files: u64,
    pub folders: u64,
    pub skipped: u64,
    pub direct: u64,
}

#[derive(PartialEq, Eq, Ord, PartialOrd, Debug)]
pub struct Entry {
    pub bytes: u64,
    pub path: PathBuf,
    pub files: u64,
}

#[derive(Default)]
struct Ranking(BinaryHeap<Reverse<Entry>>);
impl Ranking {
    fn add(&mut self, bytes: u64, path: impl FnOnce() -> PathBuf, files: u64) {
        if bytes == 0 || (self.0.len() == LIMIT && self.0.peek().unwrap().0.bytes >= bytes) {
            return;
        }
        self.0.push(Reverse(Entry {
            bytes,
            path: path(),
            files,
        }));
        if self.0.len() > LIMIT {
            self.0.pop();
        }
    }
    fn finish(self) -> Vec<Entry> {
        self.0.into_sorted_vec().into_iter().map(|v| v.0).collect()
    }
}

#[derive(Default)]
pub struct Report {
    pub root: PathBuf,
    pub stats: Stats,
    children: Vec<Entry>,
    folders: Vec<Entry>,
    files: Vec<Entry>,
    pub mode: Mode,
    pub page: usize,
}
impl Report {
    pub fn rows(&self) -> &[Entry] {
        match self.mode {
            Mode::Children => &self.children,
            Mode::Folders => &self.folders,
            Mode::Files => &self.files,
        }
    }
}

struct Frame {
    path: PathBuf,
    entries: ReadDir,
    before: Stats,
}

// Avoid following junctions, symlinks and offline placeholders.
fn excluded(metadata: &fs::Metadata) -> bool {
    metadata.file_attributes() & (0x400 | 0x1000) != 0
}

fn scan(root: &Path, stop: &AtomicBool, mut progress: impl FnMut(Stats)) -> Result<Report, String> {
    let meta = fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if excluded(&meta) || !meta.is_dir() {
        return Err(
            "Select a local folder or volume. Links and offline folders are skipped.".into(),
        );
    }
    let mut stats = Stats::default();
    let mut stack = vec![Frame {
        path: root.to_owned(),
        entries: fs::read_dir(root).map_err(|e| e.to_string())?,
        before: stats,
    }];
    let mut files = Ranking::default();
    let mut folders = Ranking::default();
    let mut children = Ranking::default();
    let mut last = Instant::now();
    // Depth-first traversal keeps the active path and three bounded rankings.
    // Each folder's totals are the change in counters since entering it.
    while let Some(frame) = stack.last_mut() {
        if stop.load(Ordering::Relaxed) {
            return Err("Scan stopped.".into());
        }
        if last.elapsed() >= Duration::from_millis(150) {
            progress(stats);
            last = Instant::now();
        }
        let Some(next) = frame.entries.next() else {
            let done = stack.pop().unwrap();
            if !stack.is_empty() {
                let size = stats.bytes - done.before.bytes;
                let count = stats.files - done.before.files;
                if stack.len() == 1 {
                    children.add(size, || done.path.clone(), count);
                }
                folders.add(size, || done.path, count);
            }
            continue;
        };
        let Ok((entry, meta)) = next.and_then(|e| e.metadata().map(|m| (e, m))) else {
            stats.skipped += 1;
            continue;
        };
        if excluded(&meta) {
            stats.skipped += 1;
        } else if meta.is_dir() {
            let path = entry.path();
            match fs::read_dir(&path) {
                Ok(entries) => {
                    stats.folders += 1;
                    stack.push(Frame {
                        path,
                        entries,
                        before: stats,
                    });
                }
                Err(_) => stats.skipped += 1,
            }
        } else if meta.is_file() {
            stats.files += 1;
            stats.bytes = stats.bytes.saturating_add(meta.len());
            if stack.len() == 1 {
                stats.direct = stats.direct.saturating_add(meta.len());
            }
            files.add(meta.len(), || entry.path(), 1);
        }
    }
    Ok(Report {
        root: root.to_owned(),
        stats,
        children: children.finish(),
        folders: folders.finish(),
        files: files.finish(),
        ..Default::default()
    })
}

enum Event {
    Progress(Stats),
    Done(Result<Report, String>),
}
struct Job {
    stop: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Event>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct State {
    job: Option<Job>,
    pub pending: Option<PathBuf>,
    pub progress: Stats,
    pub error: Option<String>,
    history: Vec<Report>,
    replacing: bool,
}
impl State {
    pub fn current(&self) -> Option<&Report> {
        self.history.last()
    }
    pub fn can_back(&self) -> bool {
        self.pending.is_some() || self.history.len() > 1
    }
    fn start(&mut self, root: PathBuf, replacing: bool) {
        self.job = None;
        self.pending = Some(root.clone());
        self.replacing = replacing;
        self.error = None;
        self.progress = Stats::default();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, receiver) = mpsc::channel();
        match std::thread::Builder::new()
            .name("space-viewer".into())
            .spawn(move || {
                let result = scan(&root, &flag, |s| {
                    let _ = tx.send(Event::Progress(s));
                });
                let _ = tx.send(Event::Done(result));
            }) {
            Ok(_) => self.job = Some(Job { stop, receiver }),
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    pub fn poll(&mut self) {
        while let Some(job) = &self.job {
            match job.receiver.try_recv() {
                Ok(Event::Progress(s)) => self.progress = s,
                Err(mpsc::TryRecvError::Empty) => break,
                result => {
                    self.job = None;
                    match result {
                        Ok(Event::Done(Ok(mut report))) => {
                            self.pending = None;
                            if self.replacing {
                                if let Some(old) = self.history.pop() {
                                    report.mode = old.mode;
                                }
                            }
                            if report.rows().is_empty() && !report.files.is_empty() {
                                report.mode = Mode::Files;
                            }
                            self.history.push(report);
                        }
                        Ok(Event::Done(Err(e))) => self.error = Some(e),
                        _ => self.error = Some("Scan interrupted.".into()),
                    }
                }
            }
        }
    }
    pub fn update(&mut self, action: Action) {
        match action {
            Action::Choose => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Choose a folder to analyze")
                    .pick_folder()
                {
                    self.start(path, false);
                }
            }
            Action::Scan(path) => self.start(path, false),
            Action::Rescan => {
                if let Some(report) = self.current() {
                    self.start(report.root.clone(), true);
                }
            }
            Action::Close => *self = Self::default(),
            Action::Back => {
                self.job = None;
                self.error = None;
                if self.pending.take().is_none() {
                    self.history.pop();
                }
            }
            Action::Mode(mode) => {
                if let Some(r) = self.history.last_mut() {
                    r.mode = mode;
                    r.page = 0;
                }
            }
            Action::Page(page) => {
                if let Some(r) = self.history.last_mut() {
                    r.page = page.min(r.rows().len().saturating_sub(1) / PAGE);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregates_descendants_without_double_counting() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("a/nested")).unwrap();
        fs::create_dir(root.join("b")).unwrap();
        for (name, n) in [
            ("direct", 5),
            ("a/sample", 3),
            ("a/nested/sample", 10),
            ("b/sample", 7),
            ("empty", 0),
        ] {
            fs::write(root.join(name), vec![42; n]).unwrap();
        }
        let report = scan(root, &AtomicBool::new(false), |_| {}).unwrap();
        let sizes = |rows: &[Entry]| rows.iter().map(|r| r.bytes).collect::<Vec<_>>();
        assert_eq!(sizes(&report.children), [13, 7]);
        assert_eq!(sizes(&report.folders), [13, 10, 7]);
        assert_eq!(sizes(&report.files), [10, 7, 5, 3]);
        assert_eq!(report.children[0].files, 2);
        assert_eq!(
            (
                report.stats.bytes,
                report.stats.direct,
                report.stats.files,
                report.stats.folders
            ),
            (25, 5, 5, 3)
        );
        assert_eq!(fs::read(root.join("a/nested/sample")).unwrap(), [42; 10]);
        assert_eq!(fs::read_dir(root).unwrap().count(), 4);
    }

    #[test]
    fn rankings_keep_only_largest_nonempty_entries() {
        let mut rank = Ranking::default();
        for n in 0..=150 {
            rank.add(n, PathBuf::new, 1);
        }
        let items = rank.finish();
        assert_eq!(items.len(), LIMIT);
        assert_eq!(items.first().unwrap().bytes, 150);
        assert_eq!(items.last().unwrap().bytes, 51);
    }

    #[test]
    fn cancellation_and_invalid_paths_do_not_publish_results() {
        let dir = tempfile::tempdir().unwrap();
        assert!(scan(dir.path(), &AtomicBool::new(true), |_| {}).is_err());
        let missing = dir.path().join("missing");
        assert!(scan(&missing, &AtomicBool::new(false), |_| {}).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn drill_and_back_restore_previous_snapshot() {
        fn wait(state: &mut State) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while state.job.is_some() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
                state.poll();
            }
            assert!(state.error.is_none());
        }
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join("child");
        fs::create_dir(&child).unwrap();
        fs::write(child.join("sample"), b"test").unwrap();
        let mut state = State::default();
        state.update(Action::Scan(dir.path().to_owned()));
        wait(&mut state);
        state.update(Action::Mode(Mode::Folders));
        state.update(Action::Scan(child));
        wait(&mut state);
        assert_eq!(state.current().unwrap().mode, Mode::Files);
        state.update(Action::Back);
        assert_eq!(state.current().unwrap().mode, Mode::Folders);
        assert_eq!(state.current().unwrap().root, dir.path());
        state.update(Action::Close);
        assert!(state.current().is_none());
    }
}
