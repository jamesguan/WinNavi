use super::*;
use std::fs;
#[test]
fn verified_roundtrip_and_partial_comparison() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: &str| dir.path().join(n);
    let (input, key, encrypted, out) = (
        path("source"),
        path("key.agekey"),
        path("source.age"),
        path("copy"),
    );
    let data = vec![42u8; 1024 * 1024 + 123];
    fs::write(&input, &data).unwrap();
    let public = files::save_key(&key).unwrap();
    let mut p = |_, _| Ok(());
    files::encrypt(&input, &key, &public, &encrypted, &mut p).unwrap();
    assert!(files::inspect(&encrypted).unwrap().contains("Binary age"));
    files::verify(&encrypted, &key, None, Some(&out), &mut p).unwrap();
    assert_eq!(fs::read(&out).unwrap(), data);
    assert_eq!(fs::read(&input).unwrap(), data);
    for (slice, want) in [
        (&data[..], "Complete match"),
        (&data[..100], "Partial match"),
        (&b"abc"[..], "Different content"),
    ] {
        fs::write(&out, slice).unwrap();
        let s = files::verify(&encrypted, &key, Some(&out), None, &mut p).unwrap();
        assert!(s.contains(want), "{s}");
    }
    assert!(files::verify(&encrypted, &key, None, Some(&out), &mut p).is_err());
    assert_eq!(fs::read(&out).unwrap(), b"abc");
    let mut mixed = data.clone();
    mixed[777777] = 0;
    fs::write(&out, mixed).unwrap();
    let info = files::verify(&encrypted, &key, Some(&out), None, &mut p).unwrap();
    assert!(info.contains("Matching prefix 777777 bytes"));
}
#[test]
fn no_output_on_missing_changed_or_wrong_key_or_bad_ciphertext() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: &str| dir.path().join(n);
    let (input, key, encrypted, out, other) = (
        path("source"),
        path("key"),
        path("encrypted"),
        path("out"),
        path("other"),
    );
    fs::write(&input, b"test").unwrap();
    let mut p = |_, _| Ok(());
    assert!(files::encrypt(&input, &key, "", &encrypted, &mut p).is_err());
    let public = files::save_key(&key).unwrap();
    assert!(files::save_key(&key).is_err());
    files::save_key(&other).unwrap();
    assert!(files::encrypt(&input, &other, &public, &encrypted, &mut p).is_err());
    assert!(!encrypted.exists());
    files::encrypt(&input, &key, &public, &encrypted, &mut p).unwrap();
    assert!(files::verify(&encrypted, &other, None, Some(&out), &mut p).is_err());
    assert!(!out.exists());
    let mut b = fs::read(&encrypted).unwrap();
    *b.last_mut().unwrap() ^= 1;
    fs::write(&encrypted, &b).unwrap();
    assert!(files::verify(&encrypted, &key, None, Some(&out), &mut p).is_err());
    fs::write(&encrypted, &b[..b.len() - 1]).unwrap();
    assert!(files::verify(&encrypted, &key, None, Some(&out), &mut p).is_err());
    assert!(!out.exists());
}
#[test]
fn cancellation_and_empty_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: &str| dir.path().join(n);
    let (input, key, encrypted, out) =
        (path("source"), path("key"), path("encrypted"), path("out"));
    fs::write(&input, []).unwrap();
    let public = files::save_key(&key).unwrap();
    assert!(
        files::encrypt(&input, &key, &public, &encrypted, &mut |_, _| Err(
            io::Error::other("cancel")
        ))
        .is_err()
    );
    assert!(!encrypted.exists());
    let mut p = |_, _| Ok(());
    files::encrypt(&input, &key, &public, &encrypted, &mut p).unwrap();
    files::verify(&encrypted, &key, None, Some(&out), &mut p).unwrap();
    assert_eq!(fs::metadata(out).unwrap().len(), 0);
}
#[test]
fn backup_results_have_no_contents() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("Backup.PEM"), "DO NOT PRINT").unwrap();
    fs::write(
        dir.path().join("BitLocker Recovery Key.txt"),
        "DO NOT PRINT",
    )
    .unwrap();
    fs::write(dir.path().join("notes.txt"), "").unwrap();
    let list = backups(dir.path(), &AtomicBool::new(false)).unwrap();
    assert!(
        list.contains("Backup.PEM")
            && list.contains("BitLocker Recovery Key")
            && !list.contains("notes")
            && !list.contains("DO NOT PRINT")
    );
}
#[test]
fn views() {
    let mut s = State::default();
    for t in [
        Tab::Encrypt,
        Tab::Decrypt,
        Tab::Inspect,
        Tab::Backups,
        Tab::BitLocker,
    ] {
        s.update(Action::Tab(t));
        let _ = s.view(false);
    }
}
