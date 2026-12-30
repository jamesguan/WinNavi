use age::{pq::Identity, secrecy::ExposeSecret};
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use zeroize::Zeroizing;

fn error(message: &str) -> io::Error {
    io::Error::other(message)
}
fn open(path: &Path) -> io::Result<File> {
    let file = File::options().read(true).share_mode(1).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(error("Choose a regular file."));
    }
    Ok(file)
}
fn output(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    if path.try_exists()? {
        return Err(error("That name is already in use. Choose a new filename."));
    }
    let dir = path
        .parent()
        .ok_or_else(|| error("Choose a destination folder."))?;
    let mut temp = tempfile::Builder::new().prefix(".winnavi-").tempfile_in(dir)?;
    write(temp.as_file_mut())?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}
fn read_key(file: &mut File) -> io::Result<Identity> {
    if file.metadata()?.len() > 16384 {
        return Err(error("Select the matching WinNavi .agekey file."));
    }
    let mut raw = Zeroizing::new(String::new());
    file.read_to_string(&mut raw)?;
    raw.trim()
        .parse()
        .map_err(|_| error("Invalid key. Choose the .agekey saved during encryption."))
}
pub fn save_key(path: &Path) -> io::Result<String> {
    let identity = Identity::generate();
    let public = identity.to_public().to_string();
    let secret = identity.to_string();
    output(path, |f| f.write_all(secret.expose_secret().as_bytes()))?;
    if read_key(&mut open(path)?)?.to_public().to_string() != public {
        return Err(error("Key verification failed. Encryption blocked."));
    }
    Ok(public)
}

pub type Progress<'a> = dyn FnMut(u64, u64) -> io::Result<()> + 'a;
fn stream(
    reader: &mut impl Read,
    out: &mut impl Write,
    total: u64,
    progress: &mut Progress,
) -> io::Result<u64> {
    let mut block = Zeroizing::new(vec![0u8; 256 * 1024]);
    let mut done = 0;
    loop {
        progress(done, total)?;
        let n = reader.read(&mut block)?;
        if n == 0 {
            return Ok(done);
        }
        out.write_all(&block[..n])?;
        done += n as u64;
    }
}
pub fn encrypt(
    input: &Path,
    key: &Path,
    expected: &str,
    target: &Path,
    progress: &mut Progress,
) -> io::Result<String> {
    let mut source = open(input)?;
    let mut saved = open(key)?;
    let recipient = read_key(&mut saved)?.to_public();
    if recipient.to_string() != expected {
        return Err(error(
            "The saved key changed. Save a new key before encrypting.",
        ));
    }
    let total = source.metadata()?.len();
    output(target, |f| {
        let enc =
            age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
                .map_err(|_| error("Could not initialize encryption."))?;
        let mut writer = enc.wrap_output(f)?;
        if stream(&mut source, &mut writer, total, progress)? != total {
            return Err(error("Source size changed."));
        }
        writer.finish()?;
        Ok(())
    })?;
    Ok(format!(
        "Encrypted copy saved to {}\nKeep the key separate. The original file remains unchanged.",
        target.display()
    ))
}

fn decrypt_reader<'a>(file: &'a mut File, identity: &Identity) -> io::Result<impl Read + 'a> {
    file.rewind()?;
    let decoder = age::Decryptor::new(file)
        .map_err(|_| error("Missing or damaged age header. Choose a binary .age file."))?;
    decoder.decrypt(std::iter::once(identity as &dyn age::Identity)).map_err(|_|error("The key does not match, the header is damaged, or this age recipient is unsupported."))
}
struct Compare {
    candidate: File,
    length: u64,
    matched: u64,
    different: bool,
}
impl Write for Compare {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !self.different {
            let len = (self.length - self.matched).min(buf.len() as u64) as usize;
            let mut data = Zeroizing::new(vec![0u8; len]);
            self.candidate.read_exact(&mut data)?;
            if let Some(first) = data.iter().zip(buf).position(|(a, b)| a != b) {
                self.matched += first as u64;
                self.different = true
            } else {
                self.matched += len as u64
            }
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn authenticated(
    reader: &mut impl Read,
    out: &mut impl Write,
    total: u64,
    progress: &mut Progress,
) -> io::Result<u64> {
    stream(reader, out, total, progress).map_err(|e| match e.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => {
            error("Authentication failed. The encrypted file may be incomplete or altered.")
        }
        _ => e,
    })
}
pub fn verify(
    input: &Path,
    key: &Path,
    copy: Option<&Path>,
    target: Option<&Path>,
    progress: &mut Progress,
) -> io::Result<String> {
    let mut source = open(input)?;
    let total = source.metadata()?.len();
    let identity = read_key(&mut open(key)?)?;
    let mut reader = decrypt_reader(&mut source, &identity)?;
    if let Some(path) = copy {
        let candidate = open(path)?;
        let length = candidate.metadata()?.len();
        let mut cmp = Compare {
            candidate,
            length,
            matched: 0,
            different: false,
        };
        let n = authenticated(&mut reader, &mut cmp, total, progress)?;
        let result = if cmp.different && cmp.matched > 0 {
            "Partial content match. The beginning matches but later bytes differ. Incomplete decryption, edits or damage are possible."
        } else if !cmp.different && length > n {
            "The decrypted file matches the beginning of this copy. The copy contains extra data."
        } else if cmp.different {
            "Different content. Partial decryption cannot be confirmed."
        } else if length == n {
            "Complete match. The copy contains the entire decrypted file."
        } else if length == 0 {
            "The copy is empty. No decrypted data to compare."
        } else {
            "Partial match. The entire copy matches the start of the decrypted file, but the rest is missing."
        };
        return Ok(format!(
            "{result}\nMatching prefix {} bytes   ·   Copy {length} bytes   ·   Verified original {n} bytes",cmp.matched
        ));
    }
    // Authenticate the complete stream before creating any plaintext output.
    let work = if target.is_some() {
        total.saturating_mul(2)
    } else {
        total
    };
    let size = authenticated(&mut reader, &mut io::sink(), work, progress)?;
    drop(reader);
    if let Some(path) = target {
        output(path, |file| {
            let mut reader = decrypt_reader(&mut source, &identity)?;
            let written = authenticated(&mut reader, file, work, &mut |done, _| {
                progress(total.saturating_add(done), work)
            })?;
            if written != size {
                return Err(error("Decrypted size changed during verification."));
            }
            Ok(())
        })?;
        Ok(format!(
            "Verified and decrypted {size} bytes to {}",
            path.display()
        ))
    } else {
        Ok(format!("Authentication passed. The encrypted file is complete and contains {size} bytes of plaintext."))
    }
}
pub fn inspect(path: &Path) -> io::Result<String> {
    let mut file = open(path)?;
    let meta = file.metadata()?;
    let mut header = [0u8; 512];
    let n = file.read(&mut header)?;
    let h = &header[..n];
    let kind = if h.starts_with(b"age-encryption.org/v1\n") {
        "Binary age header detected. Select its key to check the entire file."
    } else if h.starts_with(b"-----BEGIN AGE ENCRYPTED FILE-----") {
        "Armored age file. This tool accepts binary age files."
    } else if h.starts_with(b"-----BEGIN PGP MESSAGE-----") {
        "OpenPGP message header. Verify with your OpenPGP software."
    } else if h.starts_with(b"-----BEGIN ") {
        "PEM-style header. It may contain a certificate or key."
    } else if h.starts_with(b"Salted__") {
        "OpenSSL-style salted header. The cipher and completeness are unknown."
    } else if h.get(3..11) == Some(b"-FVE-FS-") {
        "Possible BitLocker volume image. Check live drive status in the BitLocker tab."
    } else if h.starts_with(b"PK\x03\x04") {
        "ZIP container. Individual entries may have different encryption settings."
    } else if h.starts_with(b"%PDF-") {
        "PDF document. Use a PDF reader to check its protection."
    } else {
        "No recognized encryption header. Encryption and completeness are unknown."
    };
    let efs = meta.file_attributes()
        & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_ENCRYPTED
        != 0;
    Ok(format!(
        "{kind}\n{} bytes   ·   Windows EFS flag {}. Header checks alone cannot verify decryption.",
        meta.len(),
        if efs { "set" } else { "not set" }
    ))
}
