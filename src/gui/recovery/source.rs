use super::*;
use std::os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle};
use windows_sys::Win32::{
    Storage::FileSystem::{
        GetDriveTypeW, GetFinalPathNameByHandleW, GetLogicalDrives, FILE_FLAG_BACKUP_SEMANTICS,
        VOLUME_NAME_GUID,
    },
    System::{Ioctl::IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IO::DeviceIoControl},
};

pub struct Source {
    pub file: File,
    pub len: u64,
    pub sector: u64,
    pub disk: Option<u32>,
}
fn query(file: &File, code: u32) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; 4096];
    let mut got = 0;
    // Both queries return variable length data. Only use the returned bytes.
    if unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            code,
            std::ptr::null(),
            0,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    buf.truncate(got as usize);
    Ok(buf)
}
impl Source {
    pub fn open(input: &Input) -> io::Result<Self> {
        match input {
            Input::Image(path) => {
                let file = File::options().read(true).share_mode(1).open(path)?;
                let md = file.metadata()?;
                if !md.is_file() || md.len() == 0 {
                    return Err(io::Error::other("Choose a nonempty raw image."));
                }
                Ok(Self {
                    file,
                    len: md.len(),
                    sector: 1,
                    disk: None,
                })
            }
            Input::Device(n, _, _) => {
                let file = File::options()
                    .read(true)
                    .share_mode(3)
                    .open(format!(r"\\.\PhysicalDrive{n}"))?;
                let b = query(&file, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX)?;
                if b.len() < 32 {
                    return Err(io::Error::other("Missing drive geometry"));
                }
                let sector = u32::from_le_bytes(b[20..24].try_into().unwrap()) as u64;
                let len = u64::from_le_bytes(b[24..32].try_into().unwrap());
                if !matches!(sector, 512 | 1024 | 2048 | 4096)
                    || len == 0
                    || len > i64::MAX as u64
                    || len % sector != 0
                {
                    return Err(io::Error::other("Unexpected disk size or sector size"));
                }
                Ok(Self {
                    file,
                    len,
                    sector,
                    disk: Some(*n),
                })
            }
        }
    }
    pub fn read(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(buf)
    }
    pub fn copy_bytes(
        &mut self,
        h: &Hit,
        out: &mut impl Write,
        remaining: u64,
        stop: &AtomicBool,
    ) -> io::Result<()> {
        self.copy_with_progress(h, out, remaining, stop, |_| {})
    }
    fn copy_with_progress(
        &mut self,
        h: &Hit,
        out: &mut impl Write,
        mut remaining: u64,
        stop: &AtomicBool,
        mut progress: impl FnMut(u64),
    ) -> io::Result<()> {
        if stop.load(Ordering::Relaxed) {
            return Err(io::Error::other("Cancelled"));
        }
        if let Some(bytes) = &h.inline {
            let data = bytes
                .get(..remaining as usize)
                .ok_or_else(|| io::Error::other("Truncated inline file"))?;
            out.write_all(data)?;
            progress(remaining);
            return Ok(());
        }
        let mut buf = vec![0; 1024 * 1024];
        for &(mut offset, mut left) in &h.parts {
            if offset.checked_add(left).is_none_or(|x| x > self.len) {
                return Err(io::Error::other("Invalid file extent"));
            }
            left = left.min(remaining);
            remaining -= left;
            while left > 0 {
                if stop.load(Ordering::Relaxed) {
                    return Err(io::Error::other("Cancelled"));
                }
                let skip = offset % self.sector;
                let n = left.min(buf.len() as u64 - skip);
                let read = (n + skip).div_ceil(self.sector) * self.sector;
                self.read(offset - skip, &mut buf[..read as usize])?;
                out.write_all(&buf[skip as usize..(skip + n) as usize])?;
                progress(n);
                offset += n;
                left -= n;
            }
            if remaining == 0 {
                break;
            }
        }
        if remaining != 0 {
            return Err(io::Error::other("Incomplete file extents"));
        }
        Ok(())
    }
}
fn extent_numbers(b: &[u8]) -> io::Result<Vec<u32>> {
    // VOLUME_DISK_EXTENTS has eight bytes before the array of DISK_EXTENTs.
    if b.len() < 32 {
        return Err(io::Error::other("Cannot identify the backing disk"));
    }
    let count = u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
    if count == 0 || count > (b.len() - 8) / 24 {
        return Err(io::Error::other("Incomplete volume information"));
    }
    let mut ids: Vec<_> = b[8..]
        .chunks_exact(24)
        .take(count)
        .map(|e| u32::from_le_bytes(e[..4].try_into().unwrap()))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

fn volume(file: &File) -> io::Result<(PathBuf, Vec<u32>)> {
    let mut buf = vec![0u16; 32768];
    // Use the opened handle, so junctions, mount points and drive aliases resolve first.
    let n = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            VOLUME_NAME_GUID,
        )
    } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::other(
            "Cannot verify this volume. Use a local disk.",
        ));
    }
    let path = PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]));
    let end = buf[..n]
        .iter()
        .position(|&u| u == b'}' as u16)
        .ok_or_else(|| io::Error::other("Missing volume identifier"))?;
    let id = std::ffi::OsString::from_wide(&buf[..=end]);
    let f = File::options().access_mode(0).share_mode(3).open(id)?;
    const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x560000;
    Ok((
        path,
        extent_numbers(&query(&f, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS)?)?,
    ))
}
fn separate(source: &[u32], target: &[u32]) -> io::Result<()> {
    if source.is_empty() || target.is_empty() {
        return Err(io::Error::other("Disk identity unknown. Saving blocked."));
    }
    if source.iter().any(|n| target.contains(n)) {
        return Err(io::Error::other(
            "Choose another physical disk. A different partition on the source disk is unsafe.",
        ));
    }
    Ok(())
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub folder: PathBuf,
    resolved: PathBuf,
    disks: Vec<u32>,
}
impl std::fmt::Display for Destination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}   ·   Disk {}",
            self.folder.display(),
            self.disks
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}
impl Source {
    pub fn disks(&self) -> io::Result<Vec<u32>> {
        match self.disk {
            Some(n) => Ok(vec![n]),
            None => Ok(volume(&self.file)?.1),
        }
    }
}
pub fn destination(folder: &Path, source: &[u32]) -> io::Result<Destination> {
    let handle = File::options()
        .access_mode(0)
        .share_mode(3)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(folder)?;
    if !handle.metadata()?.is_dir() {
        return Err(io::Error::other("Choose an existing folder"));
    }
    let (resolved, disks) = volume(&handle)?;
    separate(source, &disks)?;
    Ok(Destination {
        folder: folder.to_owned(),
        resolved,
        disks,
    })
}
pub fn available(source: &[u32]) -> Vec<Destination> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26)
        .filter_map(|i| {
            if mask & (1 << i) == 0 {
                return None;
            }
            let c = b'A' + i;
            let root = [c as u16, 58, 92, 0];
            if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3) {
                return None;
            }
            destination(Path::new(&format!("{}:\\", c as char)), source).ok()
        })
        .collect()
}
pub fn save(
    src: &mut Source,
    h: &Hit,
    dir: &Destination,
    stop: &AtomicBool,
    progress: impl FnMut(u64),
) -> io::Result<()> {
    let verified = destination(&dir.folder, &src.disks()?)?;
    if verified != *dir {
        return Err(io::Error::other("Destination changed. Select it again."));
    }
    // Use the verified volume GUID path, independent of drive-letter reassignment.
    write_copy(src, h, &verified.resolved, stop, progress)
}
fn write_copy(
    src: &mut Source,
    h: &Hit,
    dir: &Path,
    stop: &AtomicBool,
    progress: impl FnMut(u64),
) -> io::Result<()> {
    let safe: String = h
        .name
        .chars()
        .take(90)
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._- ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ext = safe
        .rsplit_once('.')
        .map(|x| x.1.to_ascii_lowercase())
        .unwrap_or_default();
    let suffix = if matches!(
        ext.as_str(),
        "jpg"
            | "jpeg"
            | "png"
            | "pdf"
            | "zip"
            | "txt"
            | "docx"
            | "xlsx"
            | "mp4"
            | "wav"
            | "gif"
            | "bmp"
            | "webp"
            | "avi"
            | "mp3"
            | "flac"
            | "aac"
            | "opus"
            | "ogg"
            | "aiff"
            | "m4a"
            | "wma"
            | "webm"
            | "mkv"
            | "m4v"
            | "mov"
            | "mpg"
            | "mpeg"
            | "3gp"
            | "wmv"
            | "heic"
            | "heif"
            | "avif"
            | "tif"
            | "tiff"
            | "dng"
            | "cr2"
            | "nef"
            | "md"
            | "log"
            | "csv"
    ) {
        ""
    } else {
        ".recovered"
    };
    let path = dir.join(format!("{}_{}_{safe}{suffix}", h.kind, h.pos));
    let mut f = File::options()
        .write(true)
        .share_mode(0)
        .create_new(true)
        .open(&path)?;
    let result = src
        .copy_with_progress(h, &mut f, h.size, stop, progress)
        .and_then(|_| f.sync_all());
    drop(f);
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}
#[test]
fn rejects_any_shared_disk() {
    let mut b = [0; 56];
    b[0] = 2;
    b[8] = 4;
    b[32] = 9;
    let disks = extent_numbers(&b).unwrap();
    assert!(separate(&[9], &disks).is_err());
    assert!(separate(&[1, 4], &disks).is_err());
    assert!(separate(&[], &disks).is_err());
    assert!(separate(&[2], &[]).is_err());
    assert!(separate(&[2], &disks).is_ok());
    assert!(extent_numbers(&b[..32]).is_err());
}
