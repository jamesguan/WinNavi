use super::*;
#[cfg(test)]
mod tests;
use iced::widget::column;
use iced::widget::image::Handle;
use image::{ImageReader, RgbaImage};
use types::Kind;
use windows::{
    core::Interface,
    Data::Pdf::*,
    Storage::Streams::*,
    Win32::{Media::MediaFoundation::*, System::WinRT::*, UI::Shell::SHCreateMemStream},
};
use windows_future::IAsyncOperation;

pub struct Preview {
    caption: String,
    picture: Option<Handle>,
    pub audio: Option<Arc<Vec<u8>>>,
}
impl Preview {
    fn description(caption: String) -> Self {
        Self {
            caption,
            picture: None,
            audio: None,
        }
    }
    fn picture(caption: String, pixels: RgbaImage) -> Self {
        Self {
            caption,
            picture: Some(Handle::from_rgba(
                pixels.width(),
                pixels.height(),
                pixels.into_raw(),
            )),
            audio: None,
        }
    }
    pub fn view(&self) -> Element<'_, Action> {
        let mut content = column![text(&self.caption).size(15)].spacing(12);
        if let Some(pic) = &self.picture {
            content = content.push(
                iced::widget::image(pic.clone())
                    .width(Length::Fill)
                    .height(440)
                    .content_fit(iced::ContentFit::Contain),
            )
        }
        if self.audio.is_some() {
            content = content.push(btn("Play short sample", Action::Listen, true))
        }
        content.into()
    }
}
fn image(data: &[u8], label: &str) -> Option<Preview> {
    let mut reader = ImageReader::new(io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12000);
    limits.max_image_height = Some(12000);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let caption = format!("{label}   ·   {} × {}", decoded.width(), decoded.height());
    Some(Preview::picture(
        caption,
        decoded.thumbnail(900, 540).to_rgba8(),
    ))
}
fn plain(data: &[u8]) -> String {
    let s = if data.starts_with(&[255, 254]) || data.starts_with(&[254, 255]) {
        let words = data[2..]
            .chunks_exact(2)
            .map(|p| {
                if data[0] == 255 {
                    u16::from_le_bytes([p[0], p[1]])
                } else {
                    u16::from_be_bytes([p[0], p[1]])
                }
            })
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&words)
    } else {
        String::from_utf8_lossy(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data)).into_owned()
    };
    s.chars()
        .take(5000)
        .map(|c| {
            if c.is_control() && !matches!(c, '\r' | '\n' | '\t') {
                '·'
            } else {
                c
            }
        })
        .collect()
}
fn header(data: &[u8]) -> String {
    data.chunks(16)
        .take(8)
        .map(|line| {
            format!(
                "{}    {}",
                line.iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(" "),
                line.iter()
                    .map(|&b| if b.is_ascii_graphic() { b as char } else { '.' })
                    .collect::<String>()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
pub fn load(src: &mut Source, h: &Hit, stop: &AtomicBool) -> io::Result<Preview> {
    let kind = types::classify(&h.name);
    let limit = match kind {
        Kind::Text => 16384,
        Kind::Other | Kind::Flash => 1024,
        _ => 32 << 20,
    };
    let mut data = Vec::new();
    src.copy_bytes(h, &mut data, h.size.min(limit), stop)?;
    if kind == Kind::Text {
        return Ok(Preview::description(format!(
            "Text excerpt\n\n{}",
            plain(&data)
        )));
    }
    if kind == Kind::Flash && data.len() >= 8 && matches!(&data[..3], b"FWS" | b"CWS" | b"ZWS") {
        let compression = match data[0] {
            b'C' => "zlib",
            b'Z' => "LZMA",
            _ => "Uncompressed",
        };
        return Ok(Preview::description(format!("Adobe Flash   ·   SWF version {}   ·   {compression}\nDeclared size {}   ·   Flash code is never executed.\n\n{}",data[3],bytes(u32::from_le_bytes(data[4..8].try_into().unwrap()) as u64),header(&data))));
    }
    if kind == Kind::Image {
        if let Some(pic) = image(&data, "Image") {
            return Ok(pic);
        }
    }
    if matches!(kind, Kind::Video | Kind::Music | Kind::Pdf)
        && unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok()
    {
        let result = if kind == Kind::Pdf {
            pdf(&data).ok().flatten()
        } else {
            media(&data, kind == Kind::Video, stop)
        };
        unsafe { RoUninitialize() };
        if let Some(v) = result {
            return Ok(v);
        }
    }
    let reason = if h.size > limit && limit == (32 << 20) {
        "Only the first 32 MiB were read."
    } else {
        "The format may be unsupported, incomplete or damaged."
    };
    Ok(Preview::description(format!(
        "File header   ·   {reason}\n\n{}",
        header(&data)
    )))
}
fn pdf(data: &[u8]) -> windows::core::Result<Option<Preview>> {
    if !data.starts_with(b"%PDF-") {
        return Ok(None);
    }
    let input = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&input.GetOutputStreamAt(0)?)?;
    writer.WriteBytes(data)?;
    writer
        .StoreAsync()?
        .cast::<IAsyncOperation<u32>>()?
        .join()?;
    input.Seek(0)?;
    let doc = PdfDocument::LoadFromStreamAsync(&input)?.join()?;
    let page = doc.GetPage(0)?;
    let out = InMemoryRandomAccessStream::new()?;
    let options = PdfPageRenderOptions::new()?;
    let size = page.Size()?;
    let scale = 900. / size.Width.max(size.Height).max(1.);
    options.SetDestinationWidth((size.Width * scale).clamp(1., 900.) as u32)?;
    options.SetDestinationHeight((size.Height * scale).clamp(1., 900.) as u32)?;
    page.RenderWithOptionsToStreamAsync(&out, &options)?
        .join()?;
    if out.Size()? > 8 << 20 {
        return Ok(None);
    }
    let mut bytes = vec![0; out.Size()? as usize];
    let reader = DataReader::CreateDataReader(&out.GetInputStreamAt(0)?)?;
    reader
        .LoadAsync(bytes.len() as u32)?
        .cast::<IAsyncOperation<u32>>()?
        .join()?;
    reader.ReadBytes(&mut bytes)?;
    Ok(image(
        &bytes,
        &format!("PDF   ·   Page 1 of {}", doc.PageCount()?),
    ))
}

fn media(data: &[u8], video: bool, stop: &AtomicBool) -> Option<Preview> {
    // Decode only the in-memory stream. No file association or user-controlled URL.
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).ok()?;
        let preview = decode(data, video, stop).ok().flatten();
        let _ = MFShutdown();
        preview
    }
}
unsafe fn decode(
    data: &[u8],
    video: bool,
    stop: &AtomicBool,
) -> windows::core::Result<Option<Preview>> {
    let Some(stream) = SHCreateMemStream(Some(data)) else {
        return Ok(None);
    };
    let input = MFCreateMFByteStreamOnStream(&stream)?;
    let mut attrs = None;
    MFCreateAttributes(&mut attrs, 1)?;
    let Some(attrs) = attrs else { return Ok(None) };
    if video {
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?
    }
    let reader = MFCreateSourceReaderFromByteStream(&input, &attrs)?;
    let (id, major, sub) = if video {
        (
            MF_SOURCE_READER_FIRST_VIDEO_STREAM,
            MFMediaType_Video,
            MFVideoFormat_RGB32,
        )
    } else {
        (
            MF_SOURCE_READER_FIRST_AUDIO_STREAM,
            MFMediaType_Audio,
            MFAudioFormat_PCM,
        )
    };
    let id = id.0 as u32;
    let format = MFCreateMediaType()?;
    format.SetGUID(&MF_MT_MAJOR_TYPE, &major)?;
    format.SetGUID(&MF_MT_SUBTYPE, &sub)?;
    reader.SetCurrentMediaType(id, None, &format)?;
    let current = reader.GetCurrentMediaType(id)?;
    let mut pcm = Vec::new();
    let mut hz = 0;
    let mut channels = 0;
    if !video {
        hz = current.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
        channels = current.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
        if !(1..=2).contains(&channels)
            || !(8000..=192000).contains(&hz)
            || current.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE)? != 16
        {
            return Ok(None);
        }
    }
    let wanted = (hz * channels * 2 * 5) as usize;
    for _ in 0..300 {
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let mut sample = None;
        let mut flags = 0;
        reader.ReadSample(id, 0, None, Some(&mut flags), None, Some(&mut sample))?;
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            break;
        }
        let Some(s) = sample else { continue };
        let buffer = s.ConvertToContiguousBuffer()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0;
        buffer.Lock(&mut ptr, None, Some(&mut len))?;
        // Copy only the reported valid bytes before releasing the MF lock.
        let block = if !ptr.is_null() && len <= 64 << 20 {
            std::slice::from_raw_parts(ptr, len as usize).to_vec()
        } else {
            Vec::new()
        };
        buffer.Unlock()?;
        if video {
            let size = current.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let w = (size >> 32) as u32;
            let h = size as u32;
            if w == 0 || h == 0 || w > 8192 || h > 8192 {
                return Ok(None);
            }
            let stride = current.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(w * 4) as i32;
            let pitch = stride.unsigned_abs() as usize;
            if pitch < (w * 4) as usize || pitch * h as usize > block.len() {
                return Ok(None);
            }
            let pic = RgbaImage::from_fn(w, h, |x, y| {
                let line = if stride < 0 { h - 1 - y } else { y };
                let i = line as usize * pitch + 4 * x as usize;
                image::Rgba([block[i + 2], block[i + 1], block[i], 255])
            });
            return Ok(Some(Preview::picture(
                format!("Video frame   ·   {w} × {h}"),
                image::DynamicImage::ImageRgba8(pic)
                    .thumbnail(900, 540)
                    .to_rgba8(),
            )));
        }
        pcm.extend_from_slice(&block[..block.len().min(wanted - pcm.len())]);
        if pcm.len() >= wanted {
            break;
        }
    }
    if pcm.is_empty() {
        return Ok(None);
    }
    let mut wave = b"RIFF".to_vec();
    wave.extend((pcm.len() as u32 + 36).to_le_bytes());
    wave.extend(b"WAVEfmt \x10\0\0\0\x01\0");
    wave.extend((channels as u16).to_le_bytes());
    wave.extend(hz.to_le_bytes());
    wave.extend((hz * channels * 2).to_le_bytes());
    wave.extend((channels as u16 * 2).to_le_bytes());
    wave.extend(16u16.to_le_bytes());
    wave.extend(b"data");
    wave.extend((pcm.len() as u32).to_le_bytes());
    wave.extend(pcm);
    let mut result = Preview::description(format!(
        "Audio sample   ·   {hz} Hz   ·   {channels} channel(s)   ·   up to 5 seconds"
    ));
    result.audio = Some(Arc::new(wave));
    Ok(Some(result))
}

#[link(name = "winmm")]
extern "system" {
    fn PlaySoundW(sound: *const u8, module: *mut std::ffi::c_void, flags: u32) -> i32;
}
pub fn play(bytes: Arc<Vec<u8>>, stop: &AtomicBool) -> io::Result<()> {
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    // SND_ASYNC | SND_MEMORY | SND_NODEFAULT. Hold the buffer until playback stops.
    let rate = u32::from_le_bytes(bytes[28..32].try_into().unwrap()).max(1);
    let duration =
        std::time::Duration::from_millis(100 + (bytes.len() - 44) as u64 * 1000 / rate as u64);
    if unsafe { PlaySoundW(bytes.as_ptr(), std::ptr::null_mut(), 7) } == 0 {
        return Err(io::Error::other("Audio unavailable"));
    }
    let start = std::time::Instant::now();
    while start.elapsed() < duration && !stop.load(Ordering::Relaxed) {
        thread::sleep(std::time::Duration::from_millis(25))
    }
    unsafe {
        PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
    }
    Ok(())
}
