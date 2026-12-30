use super::*;
use memchr::memmem;
use std::time::Instant;
const OVERLAP: usize = 4096;
const LIMIT: usize = 100000;
const FORMATS: [(&str, &[u8], &[u8]); 3] = [
    ("png", b"\x89PNG\r\n\x1a\n", b"\0\0\0\0IEND\xaeB\x60\x82"),
    ("pdf", b"%PDF-", b"%%EOF"),
    ("zip", b"PK\x03\x04", b"PK\x05\x06"),
];
#[derive(Default)]
struct Carver {
    pending: [Option<u64>; 3],
    extra: super::signatures::Extra,
    jpeg: Option<(u64, u64, bool)>,
}
impl Carver {
    // Skip length-prefixed APP segments, which can contain a complete thumbnail.
    fn jpeg_stream(&mut self, b: &[u8], count: usize, offset: u64, r: &mut Report) {
        let mut at = 0;
        while at < count {
            if let Some((start, next, entropy)) = self.jpeg {
                at = next.saturating_sub(offset) as usize;
                if at >= count {
                    break;
                }
                if entropy {
                    let Some(found) = memmem::find(&b[at..], b"\xff\xd9") else {
                        break;
                    };
                    at += found;
                    if at >= count {
                        break;
                    }
                    at += 2;
                    self.jpeg = None;
                    r.carve(start, offset + at as u64 - start, "jpg");
                } else {
                    let Some(header) = b.get(at..at + 4) else {
                        break;
                    };
                    let n = u16::from_be_bytes([header[2], header[3]]) as usize;
                    if header[0] != 255 || !matches!(header[1],0xc0..=0xcf|0xda..=0xfe) || n < 2 {
                        self.jpeg = None;
                        continue;
                    }
                    at += n + 2;
                    self.jpeg = Some((start, offset + at as u64, header[1] == 0xda));
                }
            } else {
                let Some(found) = memmem::find(&b[at..], b"\xff\xd8\xff") else {
                    break;
                };
                at += found;
                if at >= count {
                    break;
                }
                self.jpeg = Some((offset + at as u64, offset + at as u64 + 2, false));
                at += 2;
            }
        }
    }
    fn feed(&mut self, b: &[u8], count: usize, offset: u64, r: &mut Report) {
        if r.pattern.types.allows(types::Kind::Image) {
            self.jpeg_stream(b, count, offset, r);
        }
        self.extra.feed(b, count, offset, r);
        for (i, &(ext, header, footer)) in FORMATS.iter().enumerate() {
            if !r.pattern.types.allows(types::extension(ext)) {
                continue;
            }
            let mut at = 0;
            while at < count {
                let key = if self.pending[i].is_some() {
                    footer
                } else {
                    header
                };
                let Some(found) = memmem::find(&b[at..], key) else {
                    break;
                };
                let ix = at + found;
                if ix >= count {
                    break;
                }
                at = ix + key.len();
                let pos = offset + ix as u64;
                if let Some(begin) = self.pending[i].take() {
                    let extra = if ext == "zip" {
                        let Some(end) = b.get(ix..ix + 22) else {
                            continue;
                        };
                        let comment = u16::from_le_bytes([end[20], end[21]]) as u64;
                        let directory = u32::from_le_bytes(end[16..20].try_into().unwrap()) as u64;
                        let size = u32::from_le_bytes(end[12..16].try_into().unwrap()) as u64;
                        if directory + size != pos - begin {
                            continue;
                        }
                        18 + comment
                    } else {
                        0
                    };
                    let end = pos + key.len() as u64 + extra;
                    if end <= r.total && end - begin >= 16 && end - begin <= 4 * 1024 * 1024 * 1024
                    {
                        r.carve(begin, end - begin, ext);
                    }
                } else {
                    self.pending[i] = Some(pos);
                }
            }
        }
        for ix in memmem::find_iter(b, b"RIFF").take_while(|&v| v < count) {
            let Some(h) = b.get(ix..ix + 12) else {
                continue;
            };
            let ext = match &h[8..12] {
                b"WAVE" => "wav",
                b"WEBP" => "webp",
                b"AVI " => "avi",
                _ => continue,
            };
            let size = 8 + u32::from_le_bytes(h[4..8].try_into().unwrap()) as u64;
            let pos = offset + ix as u64;
            if size >= 20 && pos + size <= r.total {
                r.carve(pos, size, ext)
            }
        }
    }
}

impl Report {
    pub(super) fn carve(&mut self, pos: u64, size: u64, ext: &str) {
        if !self.pattern.accepts(&format!(".{ext}")) {
            return;
        }
        if self.hits.len() >= LIMIT {
            self.omitted += 1;
            return;
        }
        self.hits.push(Hit {
            name: format!("File_{pos:X}.{ext}"),
            kind: if ext == "txt" {
                "Text fragment"
            } else {
                "Signature"
            },
            size,
            pos,
            parts: vec![(pos, size)],
            inline: None,
            base: None,
        });
    }
}

pub fn run(
    src: &mut Source,
    mode: Mode,
    ssd: bool,
    pattern: Criteria,
    stop: &AtomicBool,
    mut notify: impl FnMut(f32, String),
) -> Report {
    let mut r = Report {
        pattern,
        total: src.len,
        ..Default::default()
    };
    let mut index = ntfs::Index::default();
    let mut carver = Carver::default();
    let block = if ssd {
        4 * 1024 * 1024
    } else {
        8 * 1024 * 1024
    };
    let mut buf = vec![0; block + OVERLAP];
    let mut pos = 0;
    let mut carried = 0;
    let start = Instant::now();
    let mut last = start;
    while pos < src.len && !stop.load(Ordering::Relaxed) {
        let left = (src.len - pos).min(buf.len() as u64) as usize;
        let mut n = left.min(buf.len());
        let mut count = left.min(block);
        // Keep overlap in memory so HDD reads remain sequential.
        if src
            .read(pos + carried as u64, &mut buf[carried..n])
            .is_err()
        {
            n = left.min(65536);
            count = n;
            if src.read(pos, &mut buf[..n]).is_err() {
                r.unread += n as u64;
                pos += n as u64;
                carried = 0;
                carver = Carver::default();
                if r.unread >= 64 * 1024 * 1024 {
                    r.aborted = true;
                    break;
                }
                continue;
            }
        }
        let b = &buf[..n];
        if !ssd || b.chunks(4096).any(|page| page != [0u8; 4096]) {
            if mode != Mode::Files {
                for i in (0..count).step_by(512) {
                    if b[i] == b'F' || b.get(i + 3) == Some(&b'N') {
                        index.feed(&b[i..], pos + i as u64, src.len, &r.pattern, mode)
                    }
                }
            }
            if matches!(mode, Mode::Deep | Mode::Files) {
                carver.feed(b, count, pos, &mut r)
            }
        }
        carried = n - count;
        buf.copy_within(count..n, 0);
        pos += count as u64;
        if last.elapsed().as_millis() >= 250 {
            notify(
                pos as f32 / src.len as f32,
                format!(
                    "{} of {}   ·   {:.1} MB/s   ·   {} NTFS candidates   ·   {} signatures",
                    bytes(pos),
                    bytes(src.len),
                    pos as f64 / start.elapsed().as_secs_f64() / 1e6,
                    index.volumes.len(),
                    r.hits.len()
                ),
            );
            last = Instant::now();
        }
    }
    r.scanned = pos;
    index.finish(&mut r, mode, src, stop);
    r.volumes = index.volumes;
    r.omitted += index.skipped;
    r.hits.sort_by_key(|h| {
        (
            match h.kind {
                "Deleted" => 0,
                "Signature" => 1,
                _ => 2,
            },
            h.pos,
        )
    });
    r.tree = tree::Tree::build(&r);
    r
}
