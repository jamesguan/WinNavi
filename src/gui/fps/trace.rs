// Real-time, in-memory ETW consumer. Only retain successful Present timestamps
// for the foreground process. The Windows consumer converts QPC to FILETIME.
use std::{
    collections::{HashMap, VecDeque},
    mem::size_of,
    ptr,
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::{core::GUID, Win32::System::Diagnostics::Etw::*};

const DXGI: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
const D3D9: GUID = GUID::from_u128(0x783aca0a_790e_4d7f_8451_aa850511c6b9);
const SECOND: i64 = 10_000_000;
#[derive(Default)]
struct Frames {
    pid: u32,
    // (graphics API, thread) -> (swap chain, start)
    pending: HashMap<(bool, u32), (u64, i64)>,
    samples: VecDeque<(u64, i64)>,
    last: Option<Instant>,
}
impl Frames {
    fn frame(&mut self, chain: u64, at: i64) {
        while self.samples.len() >= 4096
            || self
                .samples
                .front()
                .is_some_and(|&(_, t)| at.saturating_sub(t) > SECOND)
        {
            self.samples.pop_front();
        }
        self.samples.push_back((chain, at));
        self.last = Some(Instant::now());
    }
    fn fps(&self) -> Option<u32> {
        if self.last?.elapsed() > Duration::from_millis(1800) {
            return None;
        }
        // A game can present multiple UI surfaces. Count the busiest swap chain.
        let mut groups = HashMap::new();
        for &(chain, t) in &self.samples {
            let e = groups.entry(chain).or_insert((0u32, t, t));
            e.0 += 1;
            e.1 = e.1.min(t);
            e.2 = e.2.max(t);
        }
        let (n, first, last) = groups.into_values().max_by_key(|s| s.0)?;
        let span = last.saturating_sub(first);
        (n >= 2 && span >= SECOND / 5)
            .then(|| ((n - 1) as f64 * SECOND as f64 / span as f64).round() as u32)
    }
    fn event(&mut self, dxgi: bool, id: u16, tid: u32, at: i64, bytes: &[u8], ptr32: bool) {
        let key = (dxgi, tid);
        match (dxgi, id) {
            (true, 42 | 55) | (false, 1) => {
                self.pending.remove(&key);
                let width = if ptr32 { 4 } else { 8 };
                if bytes.len() < width + 4 {
                    return;
                }
                let mut ptr = [0; 8];
                ptr[..width].copy_from_slice(&bytes[..width]);
                // DXGI_PRESENT_TEST probes visibility without submitting a frame.
                if dxgi && bytes[width] & 1 != 0 {
                    return;
                }
                if self.pending.len() < 128 {
                    self.pending.insert(key, (u64::from_le_bytes(ptr), at));
                }
            }
            (true, 43 | 56) | (false, 2) => {
                if let Some((chain, start)) = self.pending.remove(&key) {
                    if bytes.starts_with(&[0, 0, 0, 0]) {
                        self.frame(chain, start)
                    }
                }
            }
            _ => {}
        }
    }
}
#[derive(Default)]
struct Reader {
    pid: AtomicU32,
    frames: Mutex<Frames>,
}
unsafe extern "system" fn receive(record: *mut EVENT_RECORD) {
    // ProcessTrace owns the event payload for this call. The worker keeps
    // the Reader allocation alive until ProcessTrace returns.
    let r = unsafe { &*record };
    let h = &r.EventHeader;
    if r.UserContext.is_null() || r.UserData.is_null() {
        return;
    }
    let reader = unsafe { &*r.UserContext.cast::<Reader>() };
    let pid = reader.pid.load(Ordering::Relaxed);
    if pid == 0 || pid != h.ProcessId {
        return;
    }
    let dxgi = h.ProviderId.data1 == DXGI.data1;
    if !dxgi && h.ProviderId.data1 != D3D9.data1 {
        return;
    }
    let data =
        unsafe { std::slice::from_raw_parts(r.UserData.cast::<u8>(), r.UserDataLength as usize) };
    if let Ok(mut frames) = reader.frames.lock() {
        if frames.pid == pid {
            frames.event(
                dxgi,
                h.EventDescriptor.Id,
                h.ThreadId,
                h.TimeStamp,
                data,
                h.Flags & EVENT_HEADER_FLAG_32_BIT_HEADER as u16 != 0,
            )
        }
    }
}
#[repr(C)]
struct Properties {
    props: EVENT_TRACE_PROPERTIES,
    names: [u16; 1024],
}
impl Properties {
    fn new() -> Self {
        let mut props = EVENT_TRACE_PROPERTIES::default();
        props.Wnode.BufferSize = size_of::<Self>() as u32;
        props.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        props.Wnode.ClientContext = 1;
        props.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING;
        props.FlushTimer = 1;
        props.BufferSize = 16;
        props.MinimumBuffers = 4;
        props.MaximumBuffers = 16;
        props.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        Self {
            props,
            names: [0; 1024],
        }
    }
}
#[repr(C)]
struct Filter {
    include: u8,
    reserved: u8,
    count: u16,
    ids: [u16; 4],
}
pub(super) struct Trace {
    session: CONTROLTRACE_HANDLE,
    consumer: Option<PROCESSTRACE_HANDLE>,
    reader: Arc<Reader>,
    thread: Option<thread::JoinHandle<()>>,
}
fn error(op: &str, code: u32) -> String {
    if code == 5 {
        return "Windows denied access to frame events. Restart WinNavi as administrator.".into();
    }
    format!(
        "{op} failed. {}",
        std::io::Error::from_raw_os_error(code as i32)
    )
}
impl Trace {
    pub fn start() -> Result<Self, String> {
        let mut name: Vec<u16> = "WinNavi-FPS\0".encode_utf16().collect();
        let mut props = Properties::new();
        let mut session = CONTROLTRACE_HANDLE::default();
        // Session, provider filters and consumer are owned solely by this overlay.
        let rc = unsafe { StartTraceW(&mut session, name.as_ptr(), &mut props.props) };
        if rc != 0 {
            return Err(error("Starting the FPS trace", rc));
        }
        let mut trace = Self {
            session,
            consumer: None,
            reader: Arc::default(),
            thread: None,
        };
        for (guid, count, ids) in [(DXGI, 4, [42, 43, 55, 56]), (D3D9, 2, [1, 2, 0, 0])] {
            let filter = Filter {
                include: 1,
                reserved: 0,
                count,
                ids,
            };
            let mut desc = EVENT_FILTER_DESCRIPTOR {
                Ptr: &filter as *const _ as u64,
                Size: 4 + count as u32 * 2,
                Type: EVENT_FILTER_TYPE_EVENT_ID,
            };
            let params = ENABLE_TRACE_PARAMETERS {
                Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
                EnableFilterDesc: &mut desc,
                FilterDescCount: 1,
                ..Default::default()
            };
            let rc = unsafe {
                EnableTraceEx2(
                    session,
                    &guid,
                    EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                    5,
                    0,
                    0,
                    1000,
                    &params,
                )
            };
            if rc != 0 {
                return Err(error("Enabling DirectX events", rc));
            }
        }
        let reader = trace.reader.clone();
        let mut log = EVENT_TRACE_LOGFILEW::default();
        log.LoggerName = name.as_mut_ptr();
        log.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(receive);
        log.Context = Arc::as_ptr(&reader).cast_mut().cast();
        let handle = unsafe { OpenTraceW(&mut log) };
        if handle.Value == u64::MAX || handle.Value == usize::MAX as u64 {
            return Err(format!(
                "Opening FPS events failed. {}",
                std::io::Error::last_os_error()
            ));
        }
        trace.consumer = Some(handle);
        trace.thread = Some(
            thread::Builder::new()
                .name("fps-events".into())
                .spawn(move || {
                    unsafe {
                        ProcessTrace(&handle, 1, ptr::null(), ptr::null());
                    }
                    drop(reader);
                    drop(name);
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(trace)
    }
    pub fn ended(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| t.is_finished())
    }
    pub fn sample(&self, pid: u32) -> Option<u32> {
        let mut frames = self.reader.frames.lock().ok()?;
        if frames.pid != pid {
            *frames = Frames {
                pid,
                ..Default::default()
            };
            self.reader.pid.store(pid, Ordering::Relaxed);
        }
        frames.fps()
    }
}
impl Drop for Trace {
    fn drop(&mut self) {
        let mut props = Properties::new();
        unsafe {
            ControlTraceW(
                self.session,
                ptr::null(),
                &mut props.props,
                EVENT_TRACE_CONTROL_STOP,
            );
            if let Some(handle) = self.consumer.take() {
                CloseTrace(handle);
            }
        }
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fastest_chain_not_sum() {
        let mut f = Frames::default();
        for i in 0..=240 {
            let t = i * SECOND / 120;
            f.frame(1, t);
            if i % 2 == 0 {
                f.frame(2, t);
            }
        }
        assert_eq!(f.fps(), Some(120));
        assert_eq!(f.samples.len(), 182);
        f.last = Some(Instant::now() - Duration::from_secs(2));
        assert_eq!(f.fps(), None);
    }
    #[test]
    fn foreground_callback_filters_other_processes() {
        let reader = Reader::default();
        reader.pid.store(45, Ordering::Relaxed);
        reader.frames.lock().unwrap().pid = 45;
        let mut event = EVENT_RECORD::default();
        event.UserContext = std::ptr::from_ref(&reader).cast_mut().cast();
        event.EventHeader.ProviderId = DXGI;
        let mut payload = [0u8; 12];
        event.UserData = payload.as_mut_ptr().cast();
        event.UserDataLength = 12;
        for i in 0..=60 {
            for pid in [45, 90] {
                event.EventHeader.ProcessId = pid;
                event.EventHeader.TimeStamp = i * SECOND / 60;
                for id in [42, 43] {
                    event.EventHeader.EventDescriptor.Id = id;
                    unsafe {
                        receive(&mut event);
                    }
                }
            }
        }
        let frames = reader.frames.lock().unwrap();
        assert_eq!(frames.samples.len(), 61);
        assert_eq!(frames.fps(), Some(60));
    }
    #[test]
    fn ignore_tests_errors_and_unpaired_events() {
        let mut f = Frames::default();
        let mut probe = [0; 12];
        probe[8] = 1;
        f.event(true, 42, 1, 1, &probe, false);
        f.event(true, 43, 1, 2, &[0; 4], false);
        f.event(true, 42, 1, 3, &[0; 12], false);
        f.event(true, 43, 1, 4, &[1; 4], false);
        f.event(true, 43, 2, 5, &[0; 4], false);
        f.event(true, 42, 2, 6, &[0; 3], false);
        assert!(f.samples.is_empty());
        f.event(false, 1, 9, 10, &[0; 8], true);
        f.event(false, 2, 9, 11, &[0; 4], true);
        f.event(true, 55, 1, 12, &[0; 12], false);
        f.event(true, 56, 1, 13, &[0; 4], false);
        assert_eq!(f.samples.len(), 2);
    }
    #[test]
    #[ignore = "requires Windows trace permissions"]
    fn fps_session_smoke() {
        for _ in 0..2 {
            let trace = Trace::start().unwrap();
            trace.sample(std::process::id());
            thread::sleep(Duration::from_millis(300));
            assert!(!trace.ended());
            drop(trace);
        }
    }
}
