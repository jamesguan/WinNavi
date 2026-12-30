use super::*;
const TABLE: usize = 512 * 26;
fn record(data: &mut [u8], id: usize, parent: u64, name: &str, flags: u8, payload: &[u8]) {
    let f = &mut data[TABLE + id * 1024..][..1024];
    f.fill(0);
    f[..4].copy_from_slice(b"FILE");
    f[4] = 48;
    f[6] = 3;
    f[20] = 56;
    f[22] = flags;
    f[29] = 4;
    f[44] = id as u8;
    f[48] = 7;
    f[510] = 7;
    f[1022] = 7;
    let attr = &mut f[56..216];
    attr[0] = 0x30;
    attr[4] = 160;
    attr[16] = (66 + name.len() * 2) as u8;
    attr[20] = 24;
    attr[24..32].copy_from_slice(&parent.to_le_bytes());
    attr[88] = name.len() as u8;
    attr[89] = 1;
    for (i, b) in name.bytes().enumerate() {
        attr[90 + i * 2] = b;
    }
    let mut end = 216;
    if flags & 2 == 0 {
        let len = (24 + payload.len()).next_multiple_of(8);
        let attr = &mut f[end..end + len];
        attr[0] = 0x80;
        attr[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        attr[16..20].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        attr[20] = 24;
        attr[24..24 + payload.len()].copy_from_slice(payload);
        end += len;
    }
    f[end..end + 4].fill(255);
    // Store the original sector tail in the fixup array, then stamp it.
    if end > 510 {
        f.copy_within(510..512, 50);
        f[510..512].copy_from_slice(&7u16.to_le_bytes());
    }
    f[24..28].copy_from_slice(&((end + 4) as u32).to_le_bytes());
}
fn pair(flags: u8, legacy: bool) -> Vec<u8> {
    let mut data = damaged_volume();
    let path = r"C:\Users\Test\Documents\Budget.txt";
    let mut info = vec![0; 24];
    info[0] = if legacy { 1 } else { 2 };
    info[8] = 5;
    if !legacy {
        info.extend((path.len() as u32 + 1).to_le_bytes())
    }
    for unit in path.encode_utf16().chain([0]) {
        info.extend(unit.to_le_bytes());
    }
    if legacy {
        info.resize(544, 0)
    }
    record(&mut data, 17, 42, "$R123ABC.txt", flags, b"hello");
    record(&mut data, 18, 42, "$I123ABC.txt", flags, &info);
    data
}
#[test]
fn distinguishes_emptied_and_current_and_restores_original_name() {
    for (flags, legacy, mode, other) in [
        (0, false, Mode::BinDeleted, Mode::BinCurrent),
        (1, true, Mode::BinCurrent, Mode::BinDeleted),
    ] {
        with_image(&pair(flags, legacy), mode, false, |src, r, _| {
            assert_eq!(r.hits.len(), 1);
            let h = &r.hits[0];
            assert_eq!(h.name, "Budget.txt");
            assert_eq!(h.inline.as_deref(), Some(&b"hello"[..]));
            assert_eq!(
                r.original_paths[&h.pos],
                r"C:\Users\Test\Documents\Budget.txt"
            );
            let stop = AtomicBool::new(false);
            assert!(
                scan::run(src, other, false, Criteria::default(), &stop, |_, _| {})
                    .hits
                    .is_empty()
            );
            let c = Criteria {
                query: "budget".into(),
                ..Default::default()
            };
            assert_eq!(
                scan::run(src, mode, false, c, &stop, |_, _| {}).hits.len(),
                1
            );
        });
    }
}
#[test]
fn cross_user_metadata_cannot_rename_a_file() {
    let mut data = pair(0, false);
    data[TABLE + 18 * 1024 + 56 + 24] = 43;
    with_image(&data, Mode::BinDeleted, true, |_, r, _| {
        assert_eq!(r.hits.len(), 1);
        assert!(r.original_paths.is_empty());
        assert_eq!(r.hits[0].name, "$R123ABC.txt");
        assert!(r.hits[0].kind.starts_with("Possible"));
    });
}
#[test]
fn named_location_includes_deleted_children_and_original_paths() {
    let mut data = pair(0, false);
    record(&mut data, 19, 5, "Documents", 3, b"");
    record(&mut data, 20, 19, "sub", 3, b"");
    record(&mut data, 21, 20, "old.txt", 0, b"123");
    record(&mut data, 22, 20, "live.txt", 1, b"abc");
    with_image(&data, Mode::Deep, false, |_, r, _| {
        for name in ["old.txt", "live.txt"] {
            let hit = r.hits.iter().find(|h| h.name == name).unwrap();
            assert!(r.original_paths[&hit.pos].ends_with(&format!("Documents\\sub\\{name}")));
            assert_eq!(hit.base, Some(512 * 16));
        }
    });
    with_image(&data, Mode::Documents, false, |src, r, _| {
        assert_eq!(r.hits.len(), 2);
        assert!(r.hits.iter().any(|h| h.name == "Budget.txt"));
        assert!(r.hits.iter().any(|h| h.name == "old.txt"));
        assert!(scan::run(
            src,
            Mode::Desktop,
            false,
            Criteria::default(),
            &AtomicBool::new(false),
            |_, _| {}
        )
        .hits
        .is_empty());
    });
}
#[test]
fn bin_folders_exclude_system_housekeeping_files() {
    let mut data = damaged_volume();
    record(&mut data, 19, 5, "$Recycle.Bin", 3, b"");
    record(&mut data, 20, 19, "S-1-5-21", 3, b"");
    record(&mut data, 21, 20, "$R123ABC", 2, b"");
    record(&mut data, 22, 21, "photo.jpg", 0, b"photo");
    record(&mut data, 23, 20, "desktop.ini", 0, b"config");
    with_image(&data, Mode::BinDeleted, true, |_, r, _| {
        assert_eq!(r.hits.len(), 1);
        assert_eq!(r.hits[0].name, "photo.jpg");
    });
}
#[test]
fn picker_rejects_source_and_clears_destination() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.img");
    std::fs::write(&path, b"sample").unwrap();
    let mut state = State::default();
    state.source = Some(Source::open(&Input::Image(path)).unwrap());
    state.destination = Some(source::destination(dir.path(), &[u32::MAX]).unwrap());
    assert!(!state.select_folder(dir.path().to_path_buf()));
    assert!(state.destination.is_none());
    assert!(state.target_status.contains("Saving blocked"));
}
