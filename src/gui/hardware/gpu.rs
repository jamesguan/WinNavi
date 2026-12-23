// NVML ships with the NVIDIA display driver. Load only the system copy.
use libloading::Library;
use std::{
    ffi::{c_void, CStr},
    ptr,
};
type Device = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}
#[derive(Default, Debug, Clone)]
pub(super) struct Gpu {
    pub name: String,
    pub usage: Option<f64>,
    pub temp: Option<i32>,
    pub memory: Option<(u64, u64)>,
    pub watts: Option<f64>,
    pub clock: Option<u32>,
    pub fan: Option<u32>,
}
pub(super) struct Nvidia(Library);
impl Nvidia {
    pub fn new() -> Option<Self> {
        // The function signatures below follow nvml.h. No pointers escape
        // the worker thread or outlive the library and its NVML session.
        unsafe {
            let lib = Library::new(r"C:\Windows\System32\nvml.dll").ok()?;
            let init = lib
                .get::<unsafe extern "C" fn() -> i32>(b"nvmlInit_v2\0")
                .ok()?;
            (init() == 0).then_some(Self(lib))
        }
    }
    pub fn sample(&self) -> Vec<Gpu> {
        type Count = unsafe extern "C" fn(*mut u32) -> i32;
        type Handle = unsafe extern "C" fn(u32, *mut Device) -> i32;
        type Name = unsafe extern "C" fn(Device, *mut i8, u32) -> i32;
        type Sensor = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
        type Value = unsafe extern "C" fn(Device, *mut u32) -> i32;
        type Util = unsafe extern "C" fn(Device, *mut [u32; 2]) -> i32;
        type Mem = unsafe extern "C" fn(Device, *mut Memory) -> i32;
        let lib = &self.0;
        unsafe {
            let mut count = 0;
            let Ok(get_count) = lib.get::<Count>(b"nvmlDeviceGetCount_v2\0") else {
                return vec![];
            };
            if get_count(&mut count) != 0 {
                return vec![];
            }
            (0..count)
                .filter_map(|index| {
                    let mut device = ptr::null_mut();
                    let get = lib.get::<Handle>(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?;
                    if get(index, &mut device) != 0 {
                        return None;
                    }
                    let mut name = [0u8; 128];
                    let get_name = lib.get::<Name>(b"nvmlDeviceGetName\0").ok()?;
                    if get_name(device, name.as_mut_ptr().cast(), 128) != 0 {
                        return None;
                    }
                    let sensor = |key: &[u8]| {
                        let mut out = 0;
                        let f = lib.get::<Sensor>(key).ok()?;
                        (f(device, 0, &mut out) == 0).then_some(out)
                    };
                    let value = |key: &[u8]| {
                        let mut out = 0;
                        let f = lib.get::<Value>(key).ok()?;
                        (f(device, &mut out) == 0).then_some(out)
                    };
                    let mut util = [0; 2];
                    let usage = lib
                        .get::<Util>(b"nvmlDeviceGetUtilizationRates\0")
                        .ok()
                        .and_then(|f| (f(device, &mut util) == 0).then_some(util[0] as f64));
                    let mut m = Memory::default();
                    let memory = lib
                        .get::<Mem>(b"nvmlDeviceGetMemoryInfo\0")
                        .ok()
                        .and_then(|f| {
                            (f(device, &mut m) == 0 && m.total > 0).then_some((m.used, m.total))
                        });
                    Some(Gpu {
                        name: CStr::from_bytes_until_nul(&name)
                            .ok()?
                            .to_string_lossy()
                            .into_owned(),
                        usage,
                        memory,
                        temp: sensor(b"nvmlDeviceGetTemperature\0").map(|t| t as i32),
                        watts: value(b"nvmlDeviceGetPowerUsage\0").map(|v| v as f64 / 1000.),
                        clock: sensor(b"nvmlDeviceGetClockInfo\0"),
                        fan: value(b"nvmlDeviceGetFanSpeed\0"),
                    })
                })
                .collect()
        }
    }
}
impl Drop for Nvidia {
    fn drop(&mut self) {
        unsafe {
            if let Ok(end) = self
                .0
                .get::<unsafe extern "C" fn() -> i32>(b"nvmlShutdown\0")
            {
                end();
            }
        }
    }
}
