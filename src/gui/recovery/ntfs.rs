use super::*;
use std::collections::HashMap;

fn word(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(i..i + 2)?.try_into().ok()?))
}
fn int(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?))
}
fn long(d: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(d.get(i..i + 8)?.try_into().ok()?))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub base: u64,
    pub end: u64,
    pub cluster: u64,
    pub mft: u64,
    pub record: u64,
    pub backup: bool,
}
struct Entry {
    parent: u64,
    id: u64,
    directory: bool,
    name: String,
    deleted: bool,
    pos: u64,
    table: u64,
    record: u64,
    size: u64,
    content: Content,
}
enum Content {
    Inline(Vec<u8>),
    Runs(Vec<(u64, u64)>),
}
#[derive(Default)]
pub struct Index {
    directories: HashMap<(u64, u64), (String, u64)>,
    metadata: Vec<Entry>,
    recycled: Vec<Entry>,
    pub volumes: Vec<Volume>,
    entries: Vec<Entry>,
    live: usize,
    pub skipped: usize,
}

fn boot(d: &[u8], pos: u64, length: u64, backup: bool) -> Option<Volume> {
    if d.get(3..11)? != b"NTFS    " || d.get(510..512)? != [85, 170] {
        return None;
    }
    let sector = word(d, 11)? as u64;
    let cluster = sector * d[13] as u64;
    if !matches!(sector, 512 | 1024 | 2048 | 4096) || !cluster.is_power_of_two() || cluster > 65536
    {
        return None;
    }
    let span = long(d, 40)?.checked_mul(sector)?;
    let base = if backup { pos.checked_sub(span)? } else { pos };
    let end = base.checked_add(span)?.checked_add(sector)?;
    let mft = base.checked_add(long(d, 48)?.checked_mul(cluster)?)?;
    let n = d[64] as i8;
    let record = if n < 0 {
        1u64.checked_shl(n.unsigned_abs() as u32)?
    } else {
        cluster * n as u64
    };
    if end > length || mft <= base || mft >= end || !matches!(record, 1024 | 2048 | 4096) {
        return None;
    }
    Some(Volume {
        base,
        end,
        cluster,
        mft,
        record,
        backup,
    })
}

// Mapping pairs encode a cluster count followed by a signed relative LCN.
fn runs(mut bytes: &[u8]) -> Option<Vec<(u64, u64)>> {
    let mut result = Vec::new();
    let mut lcn = 0i64;
    loop {
        let header = *bytes.first()?;
        if header == 0 {
            return (!result.is_empty()).then_some(result);
        }
        let n = (header & 15) as usize;
        let m = (header >> 4) as usize;
        if !(1..=8).contains(&n) || !(1..=8).contains(&m) || result.len() >= 128 {
            return None;
        }
        let data = bytes.get(1..1 + n + m)?;
        let mut count = [0; 8];
        count[..n].copy_from_slice(&data[..n]);
        let mut delta = [if data[n + m - 1] & 128 != 0 { 255 } else { 0 }; 8];
        delta[..m].copy_from_slice(&data[n..]);
        lcn = lcn.checked_add(i64::from_le_bytes(delta))?;
        let count = u64::from_le_bytes(count);
        if lcn < 0 || count == 0 {
            return None;
        }
        result.push((lcn as u64, count));
        bytes = &bytes[1 + n + m..];
    }
}
fn resident(a: &[u8]) -> Option<&[u8]> {
    let off = word(a, 20)? as usize;
    if off < 24 {
        return None;
    }
    a.get(off..off + int(a, 16)? as usize)
}
fn parse(data: &[u8], pos: u64) -> Option<Entry> {
    let len = int(data, 28)? as usize;
    if !matches!(len, 1024 | 2048 | 4096) || long(data, 32)? != 0 {
        return None;
    }
    let mut buf = data.get(..len)?.to_vec();
    let usa = word(&buf, 4)? as usize;
    let count = word(&buf, 6)? as usize;
    let first = word(&buf, 20)? as usize;
    if usa < 42 || count != len / 512 + 1 || usa + 2 * count > first || first > len {
        return None;
    }
    let seq = word(&buf, usa)?;
    for n in 1..count {
        let end = n * 512;
        if word(&buf, end - 2)? != seq {
            return None;
        }
        let fix = word(&buf, usa + n * 2)?;
        buf[end - 2..end].copy_from_slice(&fix.to_le_bytes());
    }
    let deleted = word(&buf, 22)? & 1 == 0;
    let directory = word(&buf, 22)? & 2 != 0;
    let id = (word(&buf, 16)? as u64) << 48 | int(&buf, 44)? as u64;
    let mut parent = 0;
    let table = pos.saturating_sub(int(&buf, 44)? as u64 * len as u64);
    let mut attrs = buf.get(first..int(&buf, 24)? as usize)?;
    let mut name = None;
    let mut content = None;
    loop {
        let kind = int(attrs, 0)?;
        if kind == u32::MAX {
            break;
        }
        let size = int(attrs, 4)? as usize;
        if size < 24 || size % 8 != 0 {
            return None;
        }
        let a = attrs.get(..size)?;
        attrs = &attrs[size..];
        if kind == 0x30 && a[8] == 0 {
            let v = resident(a)?;
            if *v.get(65)? != 2 || name.is_none() {
                parent = long(v, 0)?;
                let s = v.get(66..66 + 2 * v[64] as usize)?;
                name = Some(String::from_utf16_lossy(
                    &s.chunks_exact(2)
                        .map(|x| u16::from_le_bytes([x[0], x[1]]))
                        .collect::<Vec<_>>(),
                ));
            }
        }
        if kind == 0x80 && a[9] == 0 {
            if word(a, 12)? != 0 || content.is_some() {
                return None;
            }
            content = Some(match a[8] {
                0 => {
                    let v = resident(a)?;
                    (v.len() as u64, Content::Inline(v.to_vec()))
                }
                1 => {
                    let size = long(a, 48)?;
                    let off = word(a, 32)? as usize;
                    if off < 64 || long(a, 16)? != 0 || long(a, 56)? != size {
                        return None;
                    }
                    (size, Content::Runs(runs(a.get(off..)?)?))
                }
                _ => return None,
            });
        }
    }
    let (size, content) = if directory {
        (0, Content::Inline(Vec::new()))
    } else {
        content?
    };
    let name = name?;
    if name.is_empty() || (!directory && size == 0) {
        return None;
    }
    Some(Entry {
        parent,
        id,
        directory,
        name,
        deleted,
        pos,
        table,
        record: len as u64,
        size,
        content,
    })
}
fn resolve(e: Entry, volumes: &HashMap<(u64, u64), Volume>) -> Option<Hit> {
    let mut parts = Vec::new();
    let mut inline = None;
    let mut base = volumes
        .get(&(e.table, e.record))
        .filter(|v| e.pos < v.end)
        .map(|v| v.base);
    match e.content {
        Content::Inline(data) => inline = Some(data),
        Content::Runs(runs) => {
            let v = volumes.get(&(e.table, e.record))?;
            if e.pos >= v.end {
                return None;
            }
            base = Some(v.base);
            let mut left = e.size;
            for (lcn, count) in runs {
                let start = v.base.checked_add(lcn.checked_mul(v.cluster)?)?;
                let n = count.checked_mul(v.cluster)?.min(left);
                if start.checked_add(n)? > v.end {
                    return None;
                }
                parts.push((start, n));
                left -= n;
                if left == 0 {
                    break;
                }
            }
            if left > 0 {
                return None;
            }
        }
    }
    Some(Hit {
        name: e.name,
        size: e.size,
        pos: e.pos,
        kind: if e.deleted { "Deleted" } else { "NTFS" },
        parts,
        inline,
        base,
    })
}
// Modern Recycle Bin pairs use the same six-character token and extension.
fn bin_name(name: &str) -> Option<(u8, String)> {
    let b = name.as_bytes();
    let kind = b.get(1)?.to_ascii_uppercase();
    if b[0] != b'$'
        || !matches!(kind, b'I' | b'R')
        || !b.get(2..8)?.iter().all(u8::is_ascii_alphanumeric)
        || (b.len() > 8 && b[8] != b'.')
    {
        return None;
    }
    Some((kind, name[2..].to_lowercase()))
}
fn original(data: &[u8]) -> Option<(u64, String)> {
    let size = long(data, 8)?;
    let raw = match long(data, 0)? {
        1 => data.get(24..544)?,
        2 => {
            let chars = int(data, 24)? as usize;
            if !(2..=32768).contains(&chars) {
                return None;
            }
            data.get(28..28 + chars * 2)?
        }
        _ => return None,
    };
    let utf16 = raw
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&x| x != 0)
        .collect::<Vec<_>>();
    let path = String::from_utf16(&utf16).ok()?;
    if path.chars().any(char::is_control)
        || !(path.starts_with(r"\\") || path.get(1..3) == Some(":\\"))
    {
        return None;
    }
    let leaf = path.rsplit('\\').next()?;
    if matches!(leaf, "" | ".." | ".") || leaf.contains(['/', ':']) {
        return None;
    }
    Some((size, path))
}

impl Index {
    fn match_bin(
        &mut self,
        r: &mut Report,
        mode: Mode,
        src: &mut Source,
        stop: &AtomicBool,
        volumes: &HashMap<(u64, u64), Volume>,
    ) {
        if self.recycled.is_empty() {
            return;
        }
        let mut originals = HashMap::new();
        let mut path_budget = 64usize << 20;
        for item in self.metadata.drain(..) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if !(28..=65564).contains(&item.size) {
                continue;
            }
            let key = (
                item.table,
                item.parent,
                item.deleted,
                bin_name(&item.name).unwrap().1,
            );
            let Some(hit) = resolve(item, volumes) else {
                continue;
            };
            let mut data = Vec::new();
            if src.copy_bytes(&hit, &mut data, hit.size, stop).is_err() {
                continue;
            }
            if let Some((size, path)) = original(&data) {
                if path.len() > path_budget {
                    self.skipped += 1;
                    continue;
                }
                path_budget -= path.len();
                // Require an unambiguous match on volume, user folder, state, token and size.
                originals
                    .entry((key, size))
                    .and_modify(|p| *p = None)
                    .or_insert(Some(path));
            }
        }
        for mut e in self.recycled.drain(..) {
            let key = (e.table, e.parent, e.deleted, bin_name(&e.name).unwrap().1);
            let path = originals.remove(&(key, e.size)).flatten();
            if let Some(folder) = mode.folder() {
                if !path.as_ref().is_some_and(|p| {
                    p.rsplit('\\')
                        .skip(1)
                        .any(|n| n.eq_ignore_ascii_case(folder))
                }) {
                    continue;
                }
            }
            let kind = match (e.deleted, path.is_some()) {
                (true, true) => "Bin deleted",
                (false, true) => "In bin",
                (true, false) => "Possible bin deletion",
                (false, false) => "Possible bin item",
            };
            if let Some(p) = &path {
                e.name = p.rsplit('\\').next().unwrap().to_owned()
            }
            if !r.pattern.accepts(&e.name) {
                continue;
            }
            if let Some(mut hit) = resolve(e, volumes) {
                hit.kind = kind;
                if let Some(p) = path {
                    r.original_paths.insert(hit.pos, p);
                }
                r.hits.push(hit)
            } else {
                self.skipped += 1
            }
        }
    }
    pub fn feed(&mut self, d: &[u8], pos: u64, length: u64, pattern: &Criteria, mode: Mode) {
        if d.get(3..11) == Some(b"NTFS    ") && self.volumes.len() < 1024 {
            for backup in [false, true] {
                if let Some(v) = boot(d, pos, length, backup) {
                    if !self.volumes.iter().any(|other| {
                        other.base == v.base && other.mft == v.mft && other.end == v.end
                    }) {
                        self.volumes.push(v)
                    }
                }
            }
        }
        if d.starts_with(b"FILE") {
            if let Some(e) = parse(d, pos) {
                if e.directory {
                    {
                        if self.directories.len() >= 500000 {
                            self.skipped += 1;
                            return;
                        }
                        self.directories.insert((e.table, e.id), (e.name, e.parent));
                    }
                    return;
                }
                if (mode == Mode::BinCurrent && e.deleted)
                    || (!e.deleted
                        && (mode == Mode::BinDeleted
                            || mode == Mode::Deleted
                            || mode.folder().is_some()))
                {
                    return;
                }
                if e.name.starts_with('$') {
                    if let Some((kind, _)) = bin_name(&e.name) {
                        let collection = if kind == b'I' {
                            &mut self.metadata
                        } else {
                            &mut self.recycled
                        };
                        if collection.len() < 50000 {
                            collection.push(e)
                        } else {
                            self.skipped += 1
                        }
                    }
                    return;
                }
                if !pattern.accepts(&e.name) {
                    return;
                }
                if self.entries.len() >= 150000 || (!e.deleted && self.live >= 75000) {
                    self.skipped += 1;
                    return;
                }
                if !e.deleted {
                    self.live += 1
                }
                self.entries.push(e);
            }
        }
    }
    pub fn finish(&mut self, report: &mut Report, mode: Mode, src: &mut Source, stop: &AtomicBool) {
        let map = self
            .volumes
            .iter()
            .map(|v| ((v.mft, v.record), *v))
            .collect();
        self.match_bin(report, mode, src, stop, &map);
        let mut path_budget = 64usize << 20;
        for e in self.entries.drain(..) {
            let mut location = None;
            {
                let mut parent = e.parent;
                let mut names = vec![];
                let mut matched = false;
                let mut recycled_folder = false;
                let mut rooted = false;
                let mut visited = Vec::new();
                for _ in 0..64 {
                    if parent & 0x0000_ffff_ffff_ffff == 5 {
                        rooted = true;
                        break;
                    }
                    if visited.contains(&parent) {
                        break;
                    }
                    visited.push(parent);
                    let Some((name, next)) = self.directories.get(&(e.table, parent)) else {
                        break;
                    };
                    if name == "."
                        || name == ".."
                        || name.is_empty()
                        || name.contains(['/', '\\'])
                        || parent == *next
                    {
                        break;
                    }
                    matched |= if let Some(wanted) = mode.folder() {
                        name.eq_ignore_ascii_case(wanted)
                    } else {
                        recycled_folder && name.eq_ignore_ascii_case("$Recycle.Bin")
                    };
                    recycled_folder |= matches!(bin_name(name), Some((b'R', _)));
                    names.push(name.as_str());
                    parent = *next;
                }
                if (mode.folder().is_some() || mode.bin()) && !matched {
                    continue;
                }
                names.reverse();
                let prefix = if rooted { "" } else { "[Partial path]\\" };
                let path = format!("{prefix}{}\\{}", names.join("\\"), e.name);
                if (rooted || !names.is_empty()) && path.len() <= path_budget {
                    path_budget -= path.len();
                    location = Some(path);
                }
            }
            if let Some(mut h) = resolve(e, &map) {
                if mode.bin() {
                    h.kind = if mode == Mode::BinDeleted {
                        "Bin deleted"
                    } else {
                        "In bin"
                    }
                }
                if let Some(path) = location {
                    report.original_paths.insert(h.pos, path);
                }
                report.hits.push(h)
            } else {
                self.skipped += 1
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_and_invalid_runs() {
        assert_eq!(
            runs(&[0x11, 2, 9, 0x11, 1, 0xfd, 0]),
            Some(vec![(9, 2), (6, 1)])
        );
        assert!(runs(&[1, 4, 0]).is_none());
        assert!(runs(&[0x11, 1, 255, 0]).is_none());
    }
}
