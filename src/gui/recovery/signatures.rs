use super::*;
use flate2::{Decompress, FlushDecompress, Status};
use memchr::memmem;
use types::Kind::*;

#[derive(Default)]
pub struct Extra {
    swf: Option<(u64, u64, Decompress)>,
    mp4: Option<Movie>,
    mp3: Option<(u64, u64, u32)>,
}
struct Movie {
    start: u64,
    next: u64,
    ext: &'static str,
    media: bool,
    metadata: bool,
}

impl Extra {
    pub fn feed(&mut self, b: &[u8], count: usize, offset: u64, r: &mut Report) {
        let t = r.pattern.types;
        // Plain text has no reliable magic bytes. Only collect heuristic fragments
        // on explicit request, so logs cannot crowd out stronger signature hits.
        if t.active(Text) {
            for i in (0..count).step_by(512) {
                if i != 0 && b[i - 1] != 0 {
                    continue;
                }
                let part = &b[i..b.len().min(i + 65536)];
                if !part[0].is_ascii_graphic() || part.starts_with(b"%PDF-") {
                    continue;
                }
                let Some(end) = memchr::memchr(0, part) else {
                    continue;
                };
                let text = &part[..end];
                if end >= 80
                    && text.contains(&b'\n')
                    && text.contains(&b' ')
                    && text
                        .iter()
                        .all(|&c| c >= 32 || matches!(c, b'\r' | b'\t' | b'\n'))
                    && std::str::from_utf8(text).is_ok()
                {
                    r.carve(offset + i as u64, end as u64, "txt");
                }
            }
        }
        if t.allows(Flash) {
            self.flash(b, count, offset, r)
        }
        if t.allows(Video) || t.allows(Music) || t.allows(Image) {
            self.movies(b, count, offset, r)
        }
        if t.allows(Music) {
            self.songs(b, count, offset, r)
        }
        if t.allows(Image) {
            for i in memmem::find_iter(b, b"BM").take_while(|i| *i < count) {
                let Some(h) = b.get(i..i + 30) else { continue };
                let len = u32::from_le_bytes(h[2..6].try_into().unwrap()) as u64;
                let data = u32::from_le_bytes(h[10..14].try_into().unwrap()) as u64;
                if h[6..10] == [0; 4]
                    && h[26..28] == [1, 0]
                    && matches!(h[28], 1 | 4 | 8 | 16 | 24 | 32)
                    && data >= 54
                    && data < len
                    && len <= r.total - offset - i as u64
                {
                    r.carve(offset + i as u64, len, "bmp")
                }
            }
        }
    }
    fn flash(&mut self, b: &[u8], count: usize, offset: u64, r: &mut Report) {
        let mut at = 0;
        while at < count {
            if let Some((start, expected, mut stream)) = self.swf.take() {
                at = (start + 8 + stream.total_in()).saturating_sub(offset) as usize;
                if at >= count {
                    self.swf = Some((start, expected, stream));
                    break;
                }
                let old = stream.total_in();
                let prev = stream.total_out();
                let result =
                    stream.decompress(&b[at..count], &mut [0u8; 32768], FlushDecompress::None);
                at += (stream.total_in() - old) as usize;
                if stream.total_out() > expected {
                    continue;
                }
                match result {
                    Ok(Status::StreamEnd) if stream.total_out() == expected => {
                        r.carve(start, 8 + stream.total_in(), "swf")
                    }
                    Ok(Status::Ok) if old != stream.total_in() || prev != stream.total_out() => {
                        self.swf = Some((start, expected, stream))
                    }
                    _ => {}
                }
                continue;
            }
            let Some(ix) = memmem::find(&b[at..], b"WS") else {
                break;
            };
            let i = at + ix;
            at = i + 2;
            if i == 0 || i > count {
                continue;
            }
            let Some(h) = b.get(i - 1..i + 7) else { break };
            let start = offset + i as u64 - 1;
            let len = u32::from_le_bytes(h[4..8].try_into().unwrap()) as u64;
            if !(1..=50).contains(&h[3]) || !(14..=134217728).contains(&len) {
                continue;
            }
            match h[0] {
                b'F' if start + len <= r.total => r.carve(start, len, "swf"),
                b'C' if b.get(i + 7) == Some(&0x78) => {
                    self.swf = Some((start, len - 8, Decompress::new(true)))
                }
                b'Z' => {
                    if let Some(s) = b.get(i + 7..i + 11) {
                        let n = u32::from_le_bytes(s.try_into().unwrap()) as u64 + 17;
                        if n > 17 && start + n <= r.total {
                            r.carve(start, n, "swf")
                        }
                    }
                }
                _ => {}
            }
        }
    }
    fn movies(&mut self, b: &[u8], count: usize, offset: u64, r: &mut Report) {
        let mut at = 0;
        while at < count {
            if let Some(mut m) = self.mp4.take() {
                at = m.next.saturating_sub(offset) as usize;
                if at >= count && m.next < r.total {
                    self.mp4 = Some(m);
                    break;
                }
                if let Some(h) = b.get(at..at + 16).or_else(|| b.get(at..at + 8)) {
                    let kind = &h[4..8];
                    let mut n = u32::from_be_bytes(h[..4].try_into().unwrap()) as u64;
                    if n == 1 && h.len() == 16 {
                        n = u64::from_be_bytes(h[8..16].try_into().unwrap())
                    }
                    if n >= 8
                        && n <= r.total - m.next
                        && matches!(
                            kind,
                            b"moov"
                                | b"mdat"
                                | b"moof"
                                | b"free"
                                | b"skip"
                                | b"wide"
                                | b"meta"
                                | b"sidx"
                                | b"uuid"
                                | b"mfra"
                                | b"pnot"
                                | b"pdin"
                                | b"styp"
                                | b"emsg"
                        )
                    {
                        m.media |= kind == b"mdat";
                        m.metadata |= matches!(kind, b"moov" | b"meta");
                        m.next += n;
                        self.mp4 = Some(m);
                        continue;
                    }
                }
                if m.metadata && m.media {
                    r.carve(m.start, m.next - m.start, m.ext)
                }
                continue;
            }
            let Some(ix) = memmem::find(&b[at..], b"ftyp") else {
                break;
            };
            let i = at + ix;
            at = i + 4;
            if i < 4 || i >= count + 4 {
                continue;
            }
            let Some(brand) = b.get(i + 4..i + 8) else {
                break;
            };
            let start = offset + i as u64 - 4;
            let n = u32::from_be_bytes(b[i - 4..i].try_into().unwrap()) as u64;
            if !(12..=4096).contains(&n) || start + n > r.total {
                continue;
            }
            let ext = match brand {
                b"M4A " | b"M4B " => "m4a",
                b"qt  " => "mov",
                b"avif" | b"avis" => "avif",
                b"heic" | b"heix" | b"mif1" => "heic",
                b"3gp4" | b"3gp5" => "3gp",
                _ => "mp4",
            };
            self.mp4 = Some(Movie {
                start,
                next: start + n,
                ext,
                media: false,
                metadata: false,
            })
        }
    }
    fn songs(&mut self, b: &[u8], count: usize, offset: u64, r: &mut Report) {
        let mut at = 0;
        while at < count {
            if let Some((start, next, frames)) = self.mp3.take() {
                at = next.saturating_sub(offset) as usize;
                if at >= count && next < r.total {
                    self.mp3 = Some((start, next, frames));
                    break;
                }
                if let Some(h) = b.get(at..at + 4) {
                    let bitrate = [
                        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
                    ][(h[2] >> 4) as usize];
                    let rate = [44100, 48000, 32000, 0][((h[2] >> 2) & 3) as usize];
                    if h[0] == 255 && h[1] & 254 == 250 && bitrate > 0 && rate > 0 {
                        let len = 144000u64 * bitrate / rate + ((h[2] >> 1) & 1) as u64;
                        if next + len <= r.total {
                            self.mp3 = Some((start, next + len, frames + 1));
                            continue;
                        }
                    }
                }
                if frames >= 3 {
                    r.carve(start, next - start, "mp3")
                }
                continue;
            }
            let Some(ix) = memmem::find(&b[at..], b"ID3") else {
                break;
            };
            let i = at + ix;
            at = i + 3;
            if i >= count {
                break;
            }
            let Some(h) = b.get(i..i + 10) else { break };
            if !(2..=4).contains(&h[3]) || h[6..].iter().any(|&v| v >= 128) {
                continue;
            }
            let size = h[6..].iter().fold(0u64, |v, &n| v * 128 + n as u64);
            let start = offset + i as u64;
            if size < 16 << 20 && start + 10 + size < r.total {
                self.mp3 = Some((start, start + 10 + size, 0))
            }
        }
    }
}
