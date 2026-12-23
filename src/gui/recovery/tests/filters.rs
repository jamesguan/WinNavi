use super::*;
use types::Kind::*;

#[test]
fn formats_and_review() {
    let mut s = State::default();
    let mut report = Report::default();
    for (name, k) in [
        ("Notes.TXT", Text),
        ("Report.PDF", Pdf),
        ("movie.SWF", Flash),
        ("source.fla", Flash),
        ("film.MKV", Video),
        ("photo.HEIC", Image),
        ("photo.NEF", Image),
        ("song.FLAC", Music),
        ("song.mp3", Music),
    ] {
        assert_eq!(types::classify(name), k);
        report.hits.push(Hit {
            name: name.into(),
            kind: "NTFS",
            pos: 0,
            size: 10,
            base: None,
            inline: None,
            parts: vec![],
        });
    }
    s.report = Arc::new(report);
    s.update(Action::Type(false, Some(Image)));
    s.update(Action::Type(false, Some(Music)));
    assert_eq!(s.filtered, [5, 6, 7, 8]);
    s.update(Action::Search("song".into()));
    s.update(Action::All);
    s.update(Action::Search("photo".into()));
    s.update(Action::Toggle(5));
    s.update(Action::SelectedOnly(true));
    assert_eq!(s.filtered, [5, 7, 8]);
    s.update(Action::Toggle(7));
    assert_eq!(s.filtered, [5, 8]);
    s.update(Action::SelectedOnly(false));
    assert_eq!(s.filtered, [5, 6]);
    assert_eq!(s.selected, BTreeSet::from([5, 8]));
}
#[test]
fn mixed_scan_excludes_nonmatching_files() {
    let mut data = damaged_volume();
    let pdf = b"%PDF-1.4\nabcdef\n%%EOF";
    data[600..600 + pdf.len()].copy_from_slice(pdf);
    data[800..814].copy_from_slice(b"FWS\x07\x0e\0\0\0abcdef");
    with_image(&data, Mode::Deep, true, |src, all, _| {
        assert_eq!(all.hits.len(), 3);
        let mut c = Criteria::default();
        c.types.toggle(Some(Flash));
        c.types.toggle(Some(Pdf));
        let r = scan::run(src, Mode::Deep, true, c, &AtomicBool::new(false), |_, _| {});
        assert_eq!(r.hits.len(), 2);
        assert!(r.hits[0].name.ends_with(".pdf"));
        assert!(r.hits[1].name.ends_with(".swf"));
    });
}
#[test]
fn compressed_swf_and_mp3_frames() {
    use flate2::{write::ZlibEncoder, Compression};
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&[55; 256]).unwrap();
    let mut data = b"CWS\x08\x08\x01\0\0".to_vec();
    data.extend(enc.finish().unwrap());
    let len = data.len();
    data.extend(b"ID3\x03\0\0\0\0\0\0");
    for _ in 0..4 {
        data.extend(b"\xff\xfb\x90\0");
        data.extend([0; 413]);
    }
    with_image(&data, Mode::Files, false, |_, r, _| {
        assert_eq!(r.hits.len(), 2);
        assert_eq!(r.hits[0].size, len as u64);
        assert_eq!(r.hits[1].size, 10 + 4 * 417);
    });
}
#[test]
fn opt_in_text_fragments() {
    let mut data=b"This sample has a line of plain text and another line.\nTesting natural text with enough characters.".to_vec();
    data.push(0);
    with_image(&data, Mode::Files, false, |src, all, _| {
        assert!(all.hits.is_empty());
        let mut c = Criteria::default();
        c.types.toggle(Some(Text));
        let r = scan::run(
            src,
            Mode::Files,
            false,
            c,
            &AtomicBool::new(false),
            |_, _| {},
        );
        assert_eq!(r.hits[0].kind, "Text fragment");
    });
}
