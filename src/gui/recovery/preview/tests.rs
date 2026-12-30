use super::*;
fn sample(name: &str, bytes: &[u8]) -> Preview {
    let mut src = Source {
        file: tempfile::tempfile().unwrap(),
        len: bytes.len() as u64,
        sector: 1,
        disk: None,
    };
    let hit = Hit {
        name: name.into(),
        kind: "Deleted",
        pos: 0,
        size: src.len,
        parts: vec![],
        inline: Some(bytes.to_vec()),
        base: None,
    };
    load(&mut src, &hit, &AtomicBool::new(false)).unwrap()
}
#[test]
fn text_picture_flash() {
    assert!(sample("a.txt", b"\xff\xfeA\0B\0").caption.contains("AB"));
    assert!(sample("a.swf", b"FWS\x08\x0e\0\0\0abcdef")
        .caption
        .contains("version 8"));
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(30, 20)
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    assert!(sample("photo.png", buf.get_ref()).picture.is_some());
}
#[test]
fn first_page() {
    let mut s = String::from("%PDF-1.4\n");
    let mut offsets = vec![];
    for (i, obj) in [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << >> >>",
    ]
    .iter()
    .enumerate()
    {
        offsets.push(s.len());
        s += &format!("{} 0 obj\n{obj}\nendobj\n", i + 1);
    }
    let start = s.len();
    s += "xref\n0 4\n0000000000 65535 f \n";
    for pos in offsets {
        s += &format!("{pos:010} 00000 n \n")
    }
    s += &format!("trailer\n<< /Root 1 0 R /Size 4 >>\nstartxref\n{start}\n%%EOF");
    assert!(sample("document.pdf", s.as_bytes()).picture.is_some());
}
#[test]
fn wav_without_playback() {
    let mut sound=b"RIFF\x24\x40\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\x40\0\0".to_vec();
    sound.resize(16428, 0);
    assert!(sample("sound.wav", &sound).audio.is_some());
}
#[test]
#[ignore = "requires an H.264 sample at target/recovery-test.mp4"]
fn video_from_memory() {
    let video = std::fs::read("target/recovery-test.mp4").unwrap();
    let mut r = Report {
        total: video.len() as u64,
        ..Default::default()
    };
    super::super::signatures::Extra::default().feed(&video, video.len(), 0, &mut r);
    assert_eq!(r.hits[0].size, video.len() as u64);
    assert!(sample("test.mp4", &video).picture.is_some());
}
