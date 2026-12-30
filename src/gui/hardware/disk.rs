use std::{
    fs::File,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    ptr,
};
use windows_sys::Win32::{
    Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
    System::{Ioctl::*, IO::DeviceIoControl},
};

#[derive(Clone, Default, Debug)]
pub(super) struct Health {
    pub temp: Option<i32>,
    pub written_tb: Option<f64>,
    pub wear: Option<u8>,
    pub warning: Option<u32>,
    pub hours: Option<u64>,
}
#[derive(Clone, Debug, Default)]
pub(super) struct Drive {
    pub number: u32,
    pub model: String,
    pub kind: String,
    pub letters: String,
    pub capacity: Option<u64>,
    pub space: Option<(u64, u64)>,
    pub health: Health,
    pub rating: Option<f64>,
    pub rates: Option<Rates>,
}
#[derive(Clone, Debug)]
pub(super) struct Rates {
    pub transferred: [u64; 2],
    pub read: f64,
    pub write: f64,
    pub active: f64,
    pub queue: u32,
}
pub(super) struct Disk {
    file: File,
    info: Drive,
    previous: Option<[u64; 4]>,
    baseline: Option<[u64; 2]>,
    nvme: bool,
}

// Only fixed-size, read-only storage queries. No raw sector reads or writes.
fn query<const N: usize>(file: &File, code: u32, params: &[u32]) -> Option<([u8; N], usize)> {
    let mut data = [0; N];
    let mut got = 0;
    // The file stays open and both buffers are alive through this synchronous call.
    let success = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            code,
            if params.is_empty() {
                ptr::null()
            } else {
                params.as_ptr().cast()
            },
            std::mem::size_of_val(params) as u32,
            data.as_mut_ptr().cast(),
            N as u32,
            &mut got,
            ptr::null_mut(),
        )
    };
    (success != 0 && got as usize <= N).then_some((data, got as usize))
}
fn word(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}
fn long(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}

// Samsung's published warranty ratings use decimal terabytes. Only match
// known model/capacity pairs; SATA SMART attribute meanings are vendor-specific.
fn rating(model: &str) -> Option<f64> {
    match model.trim().to_ascii_uppercase().as_str() {
        "SAMSUNG SSD 870 EVO 250GB" => Some(150.),
        "SAMSUNG SSD 870 EVO 500GB" => Some(300.),
        "SAMSUNG SSD 870 EVO 1TB" | "SAMSUNG SSD 9100 PRO 1TB" => Some(600.),
        "SAMSUNG SSD 870 EVO 2TB" | "SAMSUNG SSD 9100 PRO 2TB" => Some(1200.),
        "SAMSUNG SSD 870 EVO 4TB" | "SAMSUNG SSD 9100 PRO 4TB" => Some(2400.),
        "SAMSUNG SSD 9100 PRO 8TB" => Some(4800.),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manufacturer_endurance_requires_exact_model() {
        assert_eq!(rating("Samsung SSD 870 EVO 4TB"), Some(2400.));
        assert_eq!(rating("Samsung SSD 9100 PRO 2TB"), Some(1200.));
        assert_eq!(rating("Samsung SSD 9100 PRO 8TB"), Some(4800.));
        assert_eq!(rating("Other SSD 8TB"), None);
    }
    #[test]
    fn nvme_health_and_host_writes_are_independent() {
        let mut log = [0; 512];
        assert!(nvme_log(&log).is_none());
        log[0] = 2;
        log[1..3].copy_from_slice(&310u16.to_le_bytes());
        log[5] = 12;
        log[48..64].copy_from_slice(&1_953_125u128.to_le_bytes());
        let h = nvme_log(&log).unwrap();
        assert_eq!(h.temp, Some(37));
        assert_eq!(h.warning, Some(2));
        assert_eq!(h.wear, Some(12));
        assert_eq!(h.written_tb, Some(1.));
        assert!(nvme_log(&log[..128]).is_none());
    }
    #[test]
    fn sata_raw_sector_count_is_vendor_specific() {
        let mut page = [0; 516];
        page[6] = 241;
        page[11..17].copy_from_slice(&19_531_250_000u64.to_le_bytes()[..6]);
        page[18] = 190;
        page[23] = 34;
        let info = ata_health(&page, true).unwrap();
        assert_eq!(info.written_tb, Some(10.));
        assert_eq!(info.temp, Some(34));
        assert_eq!(ata_health(&page, false).unwrap().written_tb, None);
        assert!(ata_health(&page[..256], true).is_none());
    }
}
fn nvme_log(page: &[u8]) -> Option<Health> {
    if page.len() < 512 || page.iter().all(|b| *b == 0) || page.iter().all(|b| *b == 255) {
        return None;
    }
    let kelvin = u16::from_le_bytes([page[1], page[2]]) as i32;
    let written = u128::from_le_bytes(page[48..64].try_into().ok()?);
    Some(Health {
        temp: (kelvin > 0 && kelvin < 500).then_some(kelvin - 273),
        written_tb: (written > 0).then_some(written as f64 * 512_000. / 1e12),
        wear: Some(page[5]),
        warning: Some(page[0] as u32),
        hours: Some(long(page, 128)),
    })
}
fn nvme_health(file: &File) -> Option<Health> {
    for property in [
        StorageDeviceProtocolSpecificProperty,
        StorageAdapterProtocolSpecificProperty,
    ] {
        let mut req = [0u32; 140];
        req[..8].copy_from_slice(&[
            property as u32,
            0,
            ProtocolTypeNvme as u32,
            NVMeDataTypeLogPage as u32,
            2,
            0,
            40,
            512,
        ]);
        if let Some((buf, n)) = query::<560>(file, IOCTL_STORAGE_QUERY_PROPERTY, &req) {
            let offset = word(&buf, 24) as usize;
            if n >= 560 && offset == 40 && word(&buf, 28) >= 512 {
                if let Some(info) = nvme_log(&buf[8 + offset..n]) {
                    return Some(info);
                }
            }
        }
    }
    None
}

fn ata_health(data: &[u8], samsung: bool) -> Option<Health> {
    if data.len() < 516 {
        return None;
    }
    let mut h = Health {
        warning: Some(word(data, 0)),
        ..Default::default()
    };
    if samsung {
        for record in data[6..366].chunks_exact(12) {
            let raw = long(record, 4) >> 8 & 0xffff_ffff_ffff;
            match record[0] {
                241 => h.written_tb = Some(raw as f64 * 512. / 1e12),
                190 | 194 if (1..=125).contains(&record[5]) => h.temp = Some(record[5] as i32),
                9 => h.hours = Some(raw),
                _ => {}
            }
        }
    }
    Some(h)
}
fn health(file: &File, nvme: bool, model: &str) -> Health {
    let mut info = if nvme {
        nvme_health(file)
    } else {
        query::<516>(file, IOCTL_STORAGE_PREDICT_FAILURE, &[]).and_then(|(buf, n)| {
            ata_health(
                &buf[..n],
                model
                    .to_ascii_uppercase()
                    .starts_with("SAMSUNG SSD 870 EVO "),
            )
        })
    }
    .unwrap_or_default();
    if info.temp.is_none() {
        if let Some((buf, n)) = query::<512>(
            file,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &[StorageDeviceTemperatureProperty as u32, 0, 0],
        ) {
            if n >= 28 && u16::from_le_bytes([buf[12], buf[13]]) > 0 {
                let temp = i16::from_le_bytes([buf[26], buf[27]]);
                if (-50..=150).contains(&temp) {
                    info.temp = Some(temp as i32)
                }
            }
        }
    }
    info
}

fn open(name: &str) -> Option<File> {
    [0x80000000, 0].into_iter().find_map(|access| {
        File::options()
            .access_mode(access)
            .share_mode(3)
            .open(name)
            .ok()
    })
}
fn volumes() -> Vec<(u32, char)> {
    let mask = unsafe { GetLogicalDrives() };
    let mut list = vec![];
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let c = (b'A' + i) as char;
        let path = [c as u16, 58, 92, 0];
        if unsafe { GetDriveTypeW(path.as_ptr()) } != 3 {
            continue;
        }
        if let Some(f) = open(&format!(r"\\.\{c}:")) {
            if let Some((buf, 12)) = query::<12>(&f, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[]) {
                list.push((word(&buf, 4), c))
            }
        }
    }
    list
}
fn space(letters: &str) -> Option<(u64, u64)> {
    let (mut total, mut free) = (0, 0);
    for letter in letters.split_whitespace() {
        let path: Vec<u16> = format!("{letter}\\\0").encode_utf16().collect();
        let (mut size, mut avail) = (0, 0);
        if unsafe { GetDiskFreeSpaceExW(path.as_ptr(), ptr::null_mut(), &mut size, &mut avail) }
            != 0
        {
            total += size;
            free += avail;
        }
    }
    (total > 0).then_some((total - free, total))
}
pub(super) fn inventory() -> Vec<Disk> {
    let letters = volumes();
    (0..64)
        .filter_map(|number| {
            let file = open(&format!(r"\\.\PhysicalDrive{number}"))?;
            let (desc, n) = query::<4096>(&file, IOCTL_STORAGE_QUERY_PROPERTY, &[0, 0, 0])?;
            if n < 36 {
                return None;
            }
            let offset = word(&desc, 16) as usize;
            let model = if offset > 0 && offset < n {
                String::from_utf8_lossy(desc[offset..n].split(|b| *b == 0).next()?)
                    .trim()
                    .to_string()
            } else {
                format!("Disk {number}")
            };
            let nvme = word(&desc, 28) == 17;
            let capacity = query::<256>(&file, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[])
                .filter(|(_, n)| *n >= 32)
                .map(|(d, _)| long(&d, 24))
                .or_else(|| {
                    query::<8>(&file, IOCTL_DISK_GET_LENGTH_INFO, &[])
                        .filter(|(_, n)| *n == 8)
                        .map(|(d, _)| long(&d, 0))
                })
                .filter(|v| *v > 0);
            let letters = letters
                .iter()
                .filter(|(id, _)| *id == number)
                .map(|(_, c)| format!("{c}:"))
                .collect::<Vec<_>>()
                .join(" ");
            if capacity.is_none() && letters.is_empty() {
                return None;
            }
            let kind = if nvme {
                "NVMe SSD"
            } else {
                match query::<12>(
                    &file,
                    IOCTL_STORAGE_QUERY_PROPERTY,
                    &[StorageDeviceSeekPenaltyProperty as u32, 0, 0],
                ) {
                    Some((d, n)) if n >= 9 => {
                        if d[8] == 0 {
                            "SSD"
                        } else {
                            "HDD"
                        }
                    }
                    _ => "Disk",
                }
            };
            let info = Drive {
                number,
                rating: rating(&model),
                model,
                kind: kind.into(),
                capacity,
                letters,
                ..Default::default()
            };
            Some(Disk {
                file,
                info,
                previous: None,
                baseline: None,
                nvme,
            })
        })
        .collect()
}
fn transferred(base: &mut Option<[u64; 2]>, now: [u64; 2]) -> [u64; 2] {
    let start = base.get_or_insert(now);
    if now[0] < start[0] || now[1] < start[1] {
        *start = now;
    }
    [now[0] - start[0], now[1] - start[1]]
}

#[test]
fn session_bytes_exclude_earlier_io() {
    let mut base = None;
    assert_eq!(transferred(&mut base, [100, 50]), [0, 0]);
    assert_eq!(transferred(&mut base, [180, 60]), [80, 10]);
    assert_eq!(transferred(&mut base, [200, 90]), [100, 40]);
    assert_eq!(transferred(&mut base, [0, 0]), [0, 0]);
}

impl Disk {
    pub(super) fn recovery_info(&self) -> (u32,String,bool) {
        let d=&self.info;
        (d.number,format!("Disk {}   {}   {}   {}   {:.1} GB",d.number,d.letters,d.model,d.kind,d.capacity.unwrap_or_default() as f64/1e9),d.kind.contains("SSD"))
    }
    pub fn sample(&mut self, tick: u64) -> Drive {
        if tick % 5 == 0 {
            self.info.space = space(&self.info.letters)
        }
        if tick % 10 == 0 {
            self.info.health = health(&self.file, self.nvme, &self.info.model)
        }
        // DISK_PERFORMANCE cumulative byte counts and 100 ns timestamps.
        self.info.rates =
            query::<128>(&self.file, IOCTL_DISK_PERFORMANCE, &[]).and_then(|(d, n)| {
                if n < 64 {
                    return None;
                }
                let now = [long(&d, 0), long(&d, 8), long(&d, 32), long(&d, 56)];
                if self
                    .previous
                    .is_some_and(|old| now[0] < old[0] || now[1] < old[1])
                {
                    self.baseline = None;
                }
                let transferred = transferred(&mut self.baseline, [now[0], now[1]]);
                let old = self.previous.replace(now)?;
                let elapsed = now[3].checked_sub(old[3])?;
                if elapsed == 0 {
                    return None;
                }
                let rate = 1e7 / elapsed as f64 / 1e6;
                Some(Rates {
                    transferred,
                    read: now[0].checked_sub(old[0])? as f64 * rate,
                    write: now[1].checked_sub(old[1])? as f64 * rate,
                    active: (100. * (1. - now[2].checked_sub(old[2])? as f64 / elapsed as f64))
                        .clamp(0., 100.),
                    queue: word(&d, 48),
                })
            });
        self.info.clone()
    }
}
