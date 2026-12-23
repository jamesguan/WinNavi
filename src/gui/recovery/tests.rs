use super::*;
mod filters;
mod locations;
#[test]
#[ignore = "checks Windows mount metadata for the project folder"]
fn local_destination_metadata() {
    let folder = std::env::current_dir().unwrap();
    let dest = source::destination(&folder, &[u32::MAX]).unwrap();
    assert_eq!(dest.folder, folder);
    let file = Source::open(&Input::Image(folder.join("Cargo.toml"))).unwrap();
    assert!(source::destination(&folder, &file.disks().unwrap()).is_err());
}

#[test]
fn worker_and_result_selection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drive.img");
    std::fs::write(&path, damaged_volume()).unwrap();
    let mut s = State::default();
    s.update(Action::Choose(Input::Image(path)));
    s.update(Action::Scan);
    for _ in 0..200 {
        s.poll();
        if s.rx.is_none() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(s.filtered.len(), 1);
    s.update(Action::Search("deleted".into()));
    s.update(Action::All);
    assert_eq!(s.selected.len(), 1);
    assert!(s.destination.is_none());
    s.update(Action::Export);
    assert!(s.rx.is_none());
    let _ = s.view(true, false);
    let _ = s.view(false, true);
    s.update(Action::Search(".jpeg".into()));
    assert!(s.filtered.is_empty());
    s.update(Action::Clear);
    assert!(s.source.is_none());
}
#[test]
fn jpeg_thumbnail_does_not_end_outer_file() {
    let image = b"\xff\xd8\xff\xe1\x00\x08\xff\xd8ab\xff\xd9\xff\xda\x00\x04abimage\xff\xd9";
    with_image(image, Mode::Files, false, |src, r, _| {
        assert_eq!(r.hits.len(), 1);
        assert_eq!(r.hits[0].size, image.len() as u64);
        let filtered = scan::run(
            src,
            Mode::Deep,
            false,
            Criteria {
                query: ".pdf".into(),
                ..Default::default()
            },
            &AtomicBool::new(false),
            |_, _| {},
        );
        assert!(filtered.hits.is_empty());
    })
}

fn with_image(data: &[u8], mode: Mode, ssd: bool, check: impl FnOnce(&mut Source, Report, &Path)) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drive.img");
    std::fs::write(&path, data).unwrap();
    let mut src = Source::open(&Input::Image(path.clone())).unwrap();
    let r = scan::run(
        &mut src,
        mode,
        ssd,
        Criteria::default(),
        &AtomicBool::new(false),
        |_, _| {},
    );
    assert_eq!(r.scanned, data.len() as u64);
    check(&mut src, r, dir.path());
    assert_eq!(std::fs::read(path).unwrap(), data);
}
fn damaged_volume() -> Vec<u8> {
    let mut data = vec![0; 512 * 256];
    data[..512 * 24].fill(0x99);
    let base = 512 * 16;
    // Surviving backup boot sector. Primary and partition table are gone.
    let b = &mut data[base + 512 * 239..];
    b[3..11].copy_from_slice(b"NTFS    ");
    b[11..13].copy_from_slice(&512u16.to_le_bytes());
    b[13] = 1;
    b[40] = 239;
    b[48] = 10;
    b[64] = (-10i8) as u8;
    b[510..].copy_from_slice(&[85, 170]);
    let start = base + 512 * 10 + 1024 * 16;
    let f = &mut data[start..start + 1024];
    f[..4].copy_from_slice(b"FILE");
    f[4] = 48;
    f[6] = 3;
    f[20] = 56;
    f[24] = 240;
    f[29] = 4;
    f[44] = 16;
    f[48] = 7;
    f[510] = 7;
    f[1022] = 7;
    let name = &mut f[56..160];
    name[0] = 0x30;
    name[4] = 104;
    name[16] = 76;
    name[20] = 24;
    name[88] = 5;
    name[89] = 1;
    for (i, c) in b"x.txt".iter().enumerate() {
        name[90 + 2 * i] = *c
    }
    let a = &mut f[160..232];
    a[0] = 0x80;
    a[4] = 72;
    a[8] = 1;
    a[24] = 1;
    a[32] = 64;
    a[41] = 4;
    a[48..56].copy_from_slice(&515u64.to_le_bytes());
    a[56..64].copy_from_slice(&515u64.to_le_bytes());
    a[64..71].copy_from_slice(&[0x11, 1, 100, 0x11, 1, 5, 0]);
    f[232..236].fill(255);
    data[base + 512 * 100..base + 512 * 101].fill(1);
    data[base + 512 * 105..base + 512 * 105 + 3].copy_from_slice(b"end");
    data
}
#[test]
fn restores_fragmented_file_via_backup_after_repartition() {
    with_image(&damaged_volume(), Mode::Lost, false, |src, r, dir| {
        assert_eq!(r.volumes.len(), 1);
        assert!(r.volumes[0].backup);
        assert_eq!(r.hits.len(), 1);
        let h = &r.hits[0];
        assert_eq!(h.name, "x.txt");
        assert_eq!(h.kind, "Deleted");
        let stop = AtomicBool::new(false);
        src.sector = 4096;
        // Simulate a second disk number while keeping all test writes inside Temp.
        let dest = source::destination(dir, &[u32::MAX]).unwrap();
        assert!(source::save(src, h, &dest, &stop, |_| panic!("unexpected write")).is_err());
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
        src.disk = Some(u32::MAX);
        let mut chunks = vec![];
        source::save(src, h, &dest, &stop, |n| chunks.push(n)).unwrap();
        assert_eq!(chunks, [512, 3]);
        assert!(source::save(src, h, &dest, &stop, |_| panic!("unexpected overwrite")).is_err());
        let restored = std::fs::read(dir.join(format!("Deleted_{}_x.txt", h.pos))).unwrap();
        assert_eq!(restored, [&[1; 512][..], b"end"].concat());
    });
}
#[test]
fn bad_fixup_and_invalid_extent_are_rejected() {
    for at in [510, 226] {
        let mut d = damaged_volume();
        d[512 * 26 + 1024 * 16 + at] = 255;
        with_image(&d, Mode::Deep, true, |_, r, _| assert!(r.hits.is_empty()));
    }
}
#[test]
fn crosses_block_boundary_and_handles_4k_sector_copy() {
    let pdf = b"%PDF-1.7\nexample\n%%EOF";
    let mut data = vec![0; 4 * 1024 * 1024 + 8192];
    let at = 4 * 1024 * 1024 - 2;
    data[at..at + pdf.len()].copy_from_slice(pdf);
    with_image(&data, Mode::Deep, true, |src, r, dir| {
        assert_eq!(r.hits.len(), 1);
        let h = &r.hits[0];
        assert_eq!(h.pos, at as u64);
        src.sector = 4096;
        let path = dir.join("copy");
        src.copy_bytes(
            h,
            &mut File::create(&path).unwrap(),
            h.size,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(std::fs::read(path).unwrap(), pdf);
    });
}
#[test]
fn completion_stays_visible_and_duplicate_is_not_success() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("drive.img");
    std::fs::write(&path, damaged_volume()).unwrap();
    let mut s = State::default();
    let wait = |s: &mut State| {
        for _ in 0..300 {
            s.poll();
            if s.rx.is_none() {
                return;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("worker timeout")
    };
    s.update(Action::Choose(Input::Image(path)));
    s.update(Action::Scan);
    wait(&mut s);
    s.source.as_mut().unwrap().disk = Some(u32::MAX);
    assert!(s.select_folder(temp.path().to_owned()));
    for expected in [Outcome::Complete, Outcome::Incomplete] {
        s.update(Action::All);
        s.update(Action::Export);
        wait(&mut s);
        s.poll();
        assert_eq!(s.outcome, Some(expected));
        let _ = s.view(false, false);
        assert_eq!(s.selected.is_empty(), expected == Outcome::Complete);
        s.update(Action::Dismiss);
        assert!(s.outcome.is_none());
    }
}
#[test]
fn large_copy_reports_chunks_and_cancellation_removes_partial() {
    let data = vec![17; 2 * 1024 * 1024 + 9];
    let tmp = tempfile::tempdir().unwrap();
    let image = tmp.path().join("sample.img");
    std::fs::write(&image, &data).unwrap();
    let mut src = Source::open(&Input::Image(image.clone())).unwrap();
    src.disk = Some(u32::MAX);
    let dest = source::destination(tmp.path(), &src.disks().unwrap()).unwrap();
    let h = Hit {
        name: "sample.txt".into(),
        kind: "Deleted",
        size: src.len,
        pos: 0,
        parts: vec![(0, src.len)],
        base: None,
        inline: None,
    };
    let stop = AtomicBool::new(false);
    let mut partial = 0;
    assert!(source::save(&mut src, &h, &dest, &stop, |n| {
        partial += n;
        stop.store(true, Ordering::Relaxed)
    })
    .is_err());
    assert_eq!(partial, 1 << 20);
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
    stop.store(false, Ordering::Relaxed);
    let mut chunks = vec![];
    source::save(&mut src, &h, &dest, &stop, |n| chunks.push(n)).unwrap();
    assert_eq!(chunks, [1 << 20, 1 << 20, 9]);
    assert_eq!(std::fs::read(image).unwrap(), data);
}
#[test]
fn cancelled_scan_and_view() {
    with_image(&[0; 8192], Mode::Files, false, |src, _, _| {
        let r = scan::run(
            src,
            Mode::Deep,
            false,
            Criteria::default(),
            &AtomicBool::new(true),
            |_, _| {},
        );
        assert_eq!(r.scanned, 0);
    });
    let state = State::default();
    let _ = state.view(false, false);
}
