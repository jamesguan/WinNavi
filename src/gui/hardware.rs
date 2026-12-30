mod cpu;
mod disk;
mod gpu;
mod space;
mod view;
pub(super) fn recovery_drives() -> Vec<(u32,String,bool)> {
    disk::inventory().iter().map(|d| d.recovery_info()).collect()
}

use disk::Drive;
use gpu::Gpu;
use std::{
    collections::VecDeque,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
#[derive(Clone, Debug, Default)]
struct Snapshot {
    ram: Option<(u64, u64)>,
    cpu_name: String,
    cpu_load: Option<f64>,
    clocks: Option<(u32, u32)>,
    cpu_temp: Option<f64>,
    gpus: Vec<Gpu>,
    drives: Vec<Drive>,
    stamp: String,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Tab {
    #[default]
    Summary,
    Ai,
    Cpu,
    Gpu,
    Drives,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Metric {
    #[default]
    Usage,
    Temperature,
    Space,
}
#[derive(Debug, Clone)]
pub enum Action {
    Tab(Tab),
    Metric(Metric),
    Refresh,
    Pause,
    Drive(usize),
    Space(space::Action),
}
#[derive(Default)]
pub struct State {
    tab: Tab,
    selected_drive: usize,
    space: space::State,
    metric: Metric,
    paused: bool,
    history: VecDeque<Snapshot>,
    receiver: Option<mpsc::Receiver<Snapshot>>,
    stopped: bool,
}

fn physical_memory() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut info = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // Windows fills the caller-owned structure synchronously.
    if unsafe { GlobalMemoryStatusEx(&mut info) } == 0 || info.ullTotalPhys == 0 {
        return None;
    }
    Some((
        info.ullTotalPhys.checked_sub(info.ullAvailPhys)?,
        info.ullTotalPhys,
    ))
}

fn monitor(tx: mpsc::SyncSender<Snapshot>) {
    let temps = cpu::temperatures();
    let mut latest = None;
    let cpu_name = cpu::name();
    let mut old = cpu::times();
    let gpu = gpu::Nvidia::new();
    let mut disks = disk::inventory();
    for tick in 0.. {
        let start = Instant::now();
        let current = cpu::times();
        let cpu_load = old.zip(current).and_then(|(a, b)| cpu::usage(a, b));
        old = current;
        while let Ok(pair) = temps.try_recv() {
            latest = Some(pair)
        }
        let cpu_temp = latest
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(6))
            .map(|(_, t)| t);
        let sample = Snapshot {
            ram: physical_memory(),
            cpu_name: cpu_name.clone(),
            cpu_load,
            clocks: cpu::clocks(),
            cpu_temp,
            gpus: gpu.as_ref().map(|g| g.sample()).unwrap_or_default(),
            drives: disks.iter_mut().map(|d| d.sample(tick)).collect(),
            stamp: crate::win_cmd::local_stamp(),
        };
        if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(sample) {
            break;
        }
        thread::sleep(Duration::from_secs(1).saturating_sub(start.elapsed()));
    }
}
impl State {
    pub fn activate(&mut self, active: bool) {
        if !active {
            self.space = space::State::default();
        }
        self.receiver = None;
        self.stopped = false;
        if active && !self.paused {
            self.history.clear();
            let (tx, rx) = mpsc::sync_channel(2);
            self.receiver = Some(rx);
            thread::spawn(move || monitor(tx));
        }
    }
    pub fn update(&mut self, a: Action) {
        match a {
            Action::Space(action) => self.space.update(action),
            Action::Tab(t) => {
                self.space = space::State::default();
                self.tab = t;
            }
            Action::Drive(index) => self.selected_drive = index,
            Action::Metric(m) => self.metric = m,
            Action::Pause => {
                self.paused = !self.paused;
                self.activate(true)
            }
            Action::Refresh => {
                self.paused = false;
                self.activate(true)
            }
        }
    }
    pub fn poll(&mut self) {
        self.space.poll();
        if let Some(rx) = &self.receiver {
            loop {
                match rx.try_recv() {
                    Ok(data) => {
                        if self.history.len() == 60 {
                            self.history.pop_front();
                        }
                        self.history.push_back(data);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(_) => {
                        self.stopped = true;
                        self.receiver = None;
                        break;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ai_dashboard_handles_missing_and_full_history() {
        let mut state = State::default();
        state.update(Action::Tab(Tab::Ai));
        state.history.push_back(Snapshot::default());
        let _ = state.view(false, true);
        let sample = Snapshot {
            ram: Some((3, 8)),
            gpus: vec![Gpu {
                memory: Some((2, 4)),
                ..Default::default()
            }],
            drives: vec![Drive {
                rates: Some(disk::Rates {
                    read: 1500.,
                    write: 12.,
                    transferred: [1500000000, 12000000],
                    active: 50.,
                    queue: 0,
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        state.history = std::iter::repeat_n(sample, 60).collect();
        for compact in [false, true] {
            let _ = state.view(true, compact);
        }
    }
    #[test]
    fn cpu_intervals() {
        assert_eq!(cpu::usage((100, 1000), (125, 1100)), Some(75.));
        assert_eq!(cpu::usage((0, 0), (0, 0)), None);
        assert_eq!(cpu::usage((10, 100), (0, 10)), None);
    }
    #[test]
    #[ignore = "reads local hardware"]
    fn live_hardware() {
        let (tx, rx) = mpsc::sync_channel(2);
        thread::spawn(move || monitor(tx));
        let _ = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        let s = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        println!("{s:#?}");
        assert!(s.cpu_load.is_some());
        assert!(matches!(s.ram, Some((used, total)) if used <= total && total > 0));
    }
}
