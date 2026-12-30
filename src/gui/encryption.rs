mod files;
#[cfg(test)]
mod tests;
use super::{navigation::bold, theme};
use iced::{
    widget::{button, column, progress_bar, row, rule, text},
    Element, Length,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Encrypt,
    Decrypt,
    Inspect,
    BitLocker,
    Backups,
}
#[derive(Clone, Debug)]
pub enum Action {
    Tab(Tab),
    Input,
    SaveKey,
    Key,
    Copy,
    RemoveCopy,
    Run,
    Verify,
    Status,
    Backups,
    Cancel,
    Account,
    Clear,
}
enum Event {
    Progress(f32),
    Done(io::Result<String>),
}
#[derive(Default)]
pub struct State {
    tab: Tab,
    input: Option<PathBuf>,
    key: Option<PathBuf>,
    public: Option<String>,
    copy: Option<PathBuf>,
    message: String,
    failed: bool,
    progress: f32,
    stop: Arc<AtomicBool>,
    rx: Option<mpsc::Receiver<Event>>,
}
impl Drop for State {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed)
    }
}
fn status() -> io::Result<String> {
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| io::Error::other("Windows directory unavailable"))?;
    let exe = PathBuf::from(root).join("System32").join("manage-bde.exe");
    let result = crate::win_cmd::command(
        exe.to_str()
            .ok_or_else(|| io::Error::other("Invalid Windows path"))?,
    )
    .arg("-status")
    .output()?;
    if !result.status.success() {
        return Err(io::Error::other("Windows could not read BitLocker status. Check BitLocker availability and administrator access."));
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}
fn backup_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".pem")
        || n.ends_with(".agekey")
        || n.ends_with(".bek")
        || (n.ends_with(".txt") && (n.contains("bitlocker") || n.contains("recovery key")))
}
// Only filenames in the explicitly chosen backup folder. No key material is read.
fn backups(path: &Path, stop: &AtomicBool) -> io::Result<String> {
    use std::os::windows::fs::MetadataExt;
    let mut dirs = vec![path.to_path_buf()];
    let mut matches = Vec::new();
    let mut skipped = 0;
    let mut visited = 0;
    while let Some(dir) = dirs.pop() {
        if stop.load(Ordering::Relaxed) {
            return Err(io::Error::other("Search stopped."));
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        for item in entries {
            if stop.load(Ordering::Relaxed) {
                return Err(io::Error::other("Search stopped."));
            }
            visited += 1;
            if visited > 200000 || matches.len() >= 250 {
                break;
            }
            let Ok(item) = item else {
                skipped += 1;
                continue;
            };
            let Ok(md) = item.metadata() else {
                skipped += 1;
                continue;
            };
            if md.file_attributes() & 0x400 != 0 {
                skipped += 1;
                continue;
            }
            if md.is_dir() {
                dirs.push(item.path())
            } else if md.is_file() && backup_name(&item.file_name().to_string_lossy()) {
                matches.push(item.path().display().to_string())
            }
        }
        if visited > 200000 || matches.len() >= 250 {
            break;
        }
    }
    matches.sort();
    let limit = if visited > 200000 || matches.len() >= 250 {
        "   ·   Limit reached. Choose a narrower folder."
    } else {
        ""
    };
    Ok(format!(
        "{} possible backups   ·   {skipped} skipped{limit}\n{}\n\n{}",
        matches.len(),
        path.display(),
        matches.join("\n")
    ))
}
fn pick(label: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(label).pick_file()
}
fn save(label: &str, name: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(label)
        .set_file_name(name)
        .save_file()
}
fn name(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}
impl State {
    fn reset(&mut self) {
        self.input = None;
        self.key = None;
        self.public = None;
        self.copy = None;
        self.message.clear();
        self.failed = false;
    }
    fn finish(&mut self, result: io::Result<String>) {
        self.failed = result.is_err();
        self.message = result.unwrap_or_else(|e| e.to_string());
    }
    fn launch(
        &mut self,
        label: &str,
        job: impl FnOnce(&mut files::Progress, &AtomicBool) -> io::Result<String> + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        self.stop = Arc::new(AtomicBool::new(false));
        let stop = self.stop.clone();
        self.rx = Some(rx);
        self.failed = false;
        self.progress = 0.;
        self.message = label.into();
        thread::spawn(move || {
            let mut last = Instant::now();
            let result = job(
                &mut |n, total| {
                    if stop.load(Ordering::Relaxed) {
                        return Err(io::Error::other("Stopped. No output published."));
                    }
                    if last.elapsed() >= Duration::from_millis(150) {
                        let _ =
                            tx.send(Event::Progress((n as f32 / total.max(1) as f32).min(0.999)));
                        last = Instant::now()
                    }
                    Ok(())
                },
                &stop,
            );
            let _ = tx.send(Event::Done(result));
        });
    }
    pub fn poll(&mut self) {
        while let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(Event::Progress(p)) => {
                    self.progress = p;
                    continue;
                }
                Ok(Event::Done(result)) => self.finish(result),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => self.finish(Err(io::Error::other("Operation stopped unexpectedly."))),
            }
            self.rx = None;
        }
    }
    pub fn update(&mut self, a: Action) {
        if self.rx.is_some() {
            if matches!(a, Action::Cancel) {
                self.stop.store(true, Ordering::Relaxed);
                self.message = "Stopping…".into()
            }
            return;
        }
        match a {
            Action::Tab(t) => {
                if self.tab != t {
                    self.reset();
                    self.tab = t
                }
            }
            Action::Clear => self.reset(),
            Action::Cancel => {}
            Action::Input => {
                if let Some(path) = pick("Choose a file") {
                    self.reset();
                    if self.tab == Tab::Inspect {
                        self.finish(files::inspect(&path))
                    }
                    self.input = Some(path)
                }
            }
            Action::SaveKey => {
                let Some(input) = &self.input else { return };
                let Some(path) = save(
                    "Save a new private key in a secure location",
                    &format!("{}.agekey", name(input)),
                ) else {
                    return;
                };
                self.key = None;
                self.public = None;
                match files::save_key(&path) {
                    Ok(public) => {
                        self.key = Some(path);
                        self.public = Some(public);
                        self.finish(Ok("Key saved and verified. Choose Encrypt copy to select a new output file.".into()))
                    }
                    Err(e) => self.finish(Err(e)),
                }
            }
            Action::Key => {
                if let Some(path) = pick("Select the matching .agekey") {
                    self.key = Some(path);
                    self.message.clear();
                    self.public = None;
                }
            }
            Action::Copy => {
                if let Some(path) = pick("Choose a possibly incomplete decrypted copy") {
                    self.copy = Some(path);
                    self.message.clear();
                }
            }
            Action::RemoveCopy => {
                self.copy = None;
                self.message.clear()
            }
            Action::Verify | Action::Run => {
                let (Some(input), Some(key)) = (self.input.clone(), self.key.clone()) else {
                    return;
                };
                if matches!(a, Action::Verify) {
                    let copy = self.copy.clone();
                    self.launch("Verifying the complete file…", move |progress, _| {
                        files::verify(&input, &key, copy.as_deref(), None, progress)
                    });
                } else if self.tab == Tab::Encrypt {
                    let Some(public) = self.public.take() else {
                        return;
                    };
                    let Some(path) = save("Save encrypted copy", &format!("{}.age", name(&input)))
                    else {
                        self.public = Some(public);
                        return;
                    };
                    self.launch("Encrypting a copy…", move |progress, _| {
                        files::encrypt(&input, &key, &public, &path, progress)
                    })
                } else if self.tab == Tab::Decrypt {
                    let file = name(&input);
                    let stem = file.strip_suffix(".age").unwrap_or(&file);
                    let Some(target) = save("Save decrypted copy", &format!("Decrypted-{stem}"))
                    else {
                        return;
                    };
                    self.launch("Verifying, then decrypting…", move |progress, _| {
                        files::verify(&input, &key, None, Some(&target), progress)
                    })
                }
            }
            Action::Status => self.launch("Reading Windows volume status…", |_, _| status()),
            Action::Backups => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Choose your backup folder")
                    .pick_folder()
                {
                    self.launch("Checking backup filenames…", move |_, stop| {
                        backups(&path, stop)
                    })
                }
            }
            Action::Account => {
                let result = std::env::var_os("SystemRoot")
                    .ok_or_else(|| io::Error::other("Windows folder unavailable"))
                    .and_then(|root| {
                        std::process::Command::new(PathBuf::from(root).join("explorer.exe"))
                            .arg("https://aka.ms/myrecoverykey")
                            .spawn()
                    });
                if let Err(e) = result {
                    self.finish(Err(e))
                }
            }
        }
    }
}
fn btn<'a>(label: &'static str, a: Action, primary: bool, enabled: bool) -> Element<'a, Action> {
    button(text(label).size(14))
        .padding([9, 13])
        .style(if primary {
            theme::btn_primary
        } else {
            theme::btn_secondary
        })
        .on_press_maybe(enabled.then_some(a))
        .into()
}
fn field<'a>(
    label: &'static str,
    action: Action,
    path: Option<&Path>,
    enabled: bool,
) -> Element<'a, Action> {
    row![
        btn(label, action, false, enabled),
        text(
            path.map(|p| p.display().to_string())
                .unwrap_or_else(|| "No file selected".into())
        )
        .size(14)
        .wrapping(iced::widget::text::Wrapping::Glyph)
        .width(Length::Fill)
    ]
    .spacing(12)
    .align_y(iced::Alignment::Center)
    .into()
}
impl State {
    pub fn view(&self, dark: bool) -> Element<'_, Action> {
        let p = theme::ThemePaint::get(dark);
        let mut tabs = row![].spacing(7);
        for (t, name) in [
            (Tab::Encrypt, "Encrypt"),
            (Tab::Decrypt, "Decrypt"),
            (Tab::Inspect, "Check file"),
            (Tab::BitLocker, "BitLocker"),
            (Tab::Backups, "Find backups"),
        ] {
            tabs = tabs.push(btn(name, Action::Tab(t), self.tab == t, self.rx.is_none()))
        }
        let mut body = column![tabs.wrap(), rule::horizontal(1)].spacing(14);
        if self.rx.is_some() {
            body = body.push(text(&self.message).font(bold()));
            if matches!(self.tab, Tab::Encrypt | Tab::Decrypt | Tab::Inspect) {
                body = body.push(progress_bar(0.0..=1.0, self.progress))
            }
            if self.tab != Tab::BitLocker {
                body = body.push(btn("Stop", Action::Cancel, false, true))
            }
            return body.into();
        }
        let title = |s: &'static str| text(s).font(bold()).size(19);
        let note = |s: &'static str| text(s).color(p.text_muted).size(14);
        let ready = self.input.is_some();
        let keyed = ready && self.key.is_some();
        let input = field("Choose file…", Action::Input, self.input.as_deref(), true);
        match self.tab {
            Tab::Encrypt => {
                body=body.push(title("Encrypt a copy")).push(note("Creates a binary age file with a new key. Your original stays readable and unchanged."))
                    .push(input).push(field("Save new key…",Action::SaveKey,self.key.as_deref(),ready))
                    .push(note("The .agekey is an unprotected private key. Keep it in a secure location separate from the encrypted file. Anyone with it can decrypt your copy. WinNavi keeps no backup."))
                    .push(btn("Encrypt copy…",Action::Run,true,keyed&&self.public.is_some()));
            }
            Tab::Decrypt | Tab::Inspect => {
                let check = self.tab == Tab::Inspect;
                body=body.push(title(if check{"Check encryption and completeness"}else{"Decrypt a verified copy"}))
                    .push(note(if check{"Choose a file for a header and Windows EFS check. For WinNavi age files, select the key to authenticate all data. Optionally compare a suspected partial copy."}else{"Choose the binary .age file and its matching WinNavi .agekey. Verification runs before the decrypted copy is saved."}))
                    .push(input).push(field("Choose key…",Action::Key,self.key.as_deref(),ready));
                if check {
                    body = body.push(field(
                        "Compare copy…",
                        Action::Copy,
                        self.copy.as_deref(),
                        keyed,
                    ));
                    if self.copy.is_some() {
                        body = body.push(btn("Remove comparison", Action::RemoveCopy, false, true))
                    }
                }
                body = body.push(btn(
                    if check {
                        "Verify with key"
                    } else {
                        "Decrypt copy…"
                    },
                    if check { Action::Verify } else { Action::Run },
                    true,
                    keyed,
                ));
            }
            Tab::BitLocker => {
                body=body.push(title("BitLocker drive status")).push(note("Shows drive conversion status and percentage encrypted. Look for decryption in progress or paused. This read-only check may require administrator rights."))
                    .push(btn("Check drives",Action::Status,true,true))
                    .push(title("Locate a saved recovery key")).push(note("Match the first eight characters of the recovery key ID on the locked device with your backup. For a work or school device, contact your IT administrator. Also check USB drives and printed copies."))
                    .push(btn("Open Microsoft recovery keys",Action::Account,false,true));
            }
            Tab::Backups => {
                body=body.push(title("Find existing key backups")).push(note("Choose your backup folder to list possible .pem, .agekey, .bek and BitLocker recovery text files by name. Includes subfolders and skips links. No key contents are read."))
                    .push(note("A PEM may contain only a public certificate. Filenames cannot confirm a match. If a backup was deleted, use Data recovery with a filename filter."))
                    .push(btn("Choose backup folder…",Action::Backups,true,true));
            }
        }
        if !self.message.is_empty() {
            body = body.push(rule::horizontal(1)).push(
                text(&self.message)
                    .size(15)
                    .color(if self.failed {
                        theme::status_err_color()
                    } else {
                        p.text_strong
                    })
                    .wrapping(iced::widget::text::Wrapping::Glyph),
            )
        }
        if ready || !self.message.is_empty() {
            body = body.push(btn("Clear", Action::Clear, false, true))
        }
        body.into()
    }
}
