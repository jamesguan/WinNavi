use super::*;
use std::time::{Duration, Instant};

pub struct Transfer {
    total: u64,
    done: u64,
    files: usize,
    saved: usize,
    failed: usize,
    start: Instant,
    last: Option<Instant>,
}
pub struct Update {
    pub overall: f32,
    pub current: f32,
    pub totals: String,
    pub file: String,
    pub rate: String,
}
fn ratio(done: u64, total: u64) -> f32 {
    if total == 0 {
        0.
    } else {
        (done as f64 / total as f64).min(1.) as f32
    }
}
fn duration(seconds: f64) -> String {
    let secs = seconds.ceil() as u64;
    if secs < 60 {
        format!("{secs} s")
    } else if secs < 3600 {
        format!("{} min {} s", secs / 60, secs % 60)
    } else {
        format!("{} h {} min", secs / 3600, secs % 3600 / 60)
    }
}
impl Transfer {
    pub fn complete(&self) -> bool {
        self.saved == self.files && self.failed == 0 && self.done == self.total
    }
    pub fn new(total: u64, files: usize) -> Self {
        Self {
            total,
            files,
            done: 0,
            saved: 0,
            failed: 0,
            start: Instant::now(),
            last: None,
        }
    }
    pub fn finish(&mut self, size: u64, success: bool) {
        if success {
            self.done = self.done.saturating_add(size);
            self.saved += 1
        } else {
            self.failed += 1
        }
    }
    pub fn summary(&self) -> String {
        format!(
            "{} of {} files saved   ·   {} of {}   ·   {} failed",
            self.saved,
            self.files,
            bytes(self.done),
            bytes(self.total),
            self.failed
        )
    }
    pub fn update(&mut self, h: &Hit, written: u64, tx: &mpsc::Sender<Event>) {
        // Do not queue thousands of UI messages for small files or fast drives.
        if written != h.size || self.done.saturating_add(written) != self.total {
            if self
                .last
                .is_some_and(|at| at.elapsed() < Duration::from_millis(150))
            {
                return;
            }
        }
        self.last = Some(Instant::now());
        let copied = self.done.saturating_add(written);
        let elapsed = self.start.elapsed().as_secs_f64();
        let mut rate = String::from("Measuring transfer speed…");
        if elapsed >= 0.5 && copied > 0 {
            let speed = copied as f64 / elapsed;
            rate = format!("{}/s", bytes(speed as u64));
            if self.failed == 0 && copied < self.total {
                rate.push_str(&format!(
                    "   ·   About {} remaining",
                    duration((self.total - copied) as f64 / speed)
                ));
            }
        }
        if written == h.size {
            rate.push_str("   ·   Finishing file…")
        }
        let _ = tx.send(Event::Saving(Update {
            overall: ratio(copied, self.total).min(0.999),
            current: ratio(written, h.size),
            totals: format!(
                "{} of {}   ·   {} of {} files saved   ·   {} failed",
                bytes(copied),
                bytes(self.total),
                self.saved,
                self.files,
                self.failed
            ),
            file: format!(
                "File {} of {}   ·   {}   ·   {} of {}",
                self.saved + self.failed + 1,
                self.files,
                h.name,
                bytes(written),
                bytes(h.size)
            ),
            rate,
        }));
    }
}
#[test]
fn byte_weighted_and_failed_files() {
    let mut t = Transfer::new(1000, 3);
    t.finish(100, true);
    t.finish(200, false);
    let h = Hit {
        name: "large.bin".into(),
        size: 700,
        pos: 0,
        kind: "NTFS",
        parts: vec![],
        inline: None,
        base: None,
    };
    let (tx, rx) = mpsc::channel();
    t.update(&h, 350, &tx);
    let Event::Saving(u) = rx.recv().unwrap() else {
        panic!()
    };
    assert_eq!(u.overall, 0.45);
    assert_eq!(u.current, 0.5);
    assert!(u.totals.contains("1 failed"));
    assert_eq!(duration(65.), "1 min 5 s");
}
