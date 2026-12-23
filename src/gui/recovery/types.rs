use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Pdf,
    Flash,
    Video,
    Image,
    Music,
    Other,
}
use Kind::*;
pub const KINDS: [(Kind, &str); 7] = [
    (Text, "Text"),
    (Pdf, "PDF"),
    (Flash, "Adobe Flash"),
    (Video, "Videos"),
    (Image, "Images"),
    (Music, "Music & audio"),
    (Other, "Other"),
];

pub fn classify(name: &str) -> Kind {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return Other;
    };
    if ext.len() > 24 {
        return Other;
    }
    extension(&ext.to_ascii_lowercase())
}
pub fn extension(e: &str) -> Kind {
    match e {
        "pdf" | "pdfa" | "fdf" | "xfdf" => Pdf,
        "zip" | "rar" | "7z" | "exe" | "dll" | "sys" | "tmp" | "bin" => Other,
        "swf" | "fla" | "xfl" | "swc" | "flv" | "f4v" | "flp" | "as" | "asc" | "flm" | "spl" => {
            Flash
        }
        "txt" | "text" | "log" | "md" | "markdown" | "csv" | "tsv" | "rtf" | "nfo" | "ini"
        | "cfg" | "conf" | "json" | "jsonl" | "xml" | "html" | "htm" | "css" | "js" | "jsx"
        | "tsx" | "rs" | "py" | "c" | "cpp" | "h" | "cs" | "java" | "sql" | "ps1" | "bat"
        | "sh" | "yaml" | "yml" | "toml" | "srt" | "vtt" | "tex" | "rst" | "lua" | "php" | "s"
        | "go" | "rb" | "ass" | "sub" | "lrc" | "properties" => Text,
        "mp4" | "m4v" | "mkv" | "avi" | "mov" | "webm" | "mpg" | "mpeg" | "wmv" | "asf" | "3gp"
        | "3g2" | "3gpp" | "3gpp2" | "ts" | "mts" | "m2ts" | "m2t" | "m2v" | "m1v" | "mpv"
        | "mpe" | "vob" | "vro" | "ogv" | "ogm" | "divx" | "xvid" | "rm" | "rmvb" | "mxf"
        | "dv" | "dvr-ms" | "wtv" | "h264" | "264" | "h265" | "265" | "hevc" | "avc" | "av1"
        | "mjpg" | "mjpeg" | "yuv" | "qt" | "m4s" | "amv" | "modv" | "tod" | "bik" | "m2p"
        | "r3d" | "braw" | "ivf" | "hvc" | "m4u" | "vp8" | "vp9" | "mng" | "y4m" | "smk"
        | "vivo" => Video,
        "jpg" | "jpeg" | "jpe" | "jfif" | "jif" | "jfi" | "png" | "apng" | "gif" | "bmp"
        | "dib" | "webp" | "tif" | "tiff" | "avif" | "heic" | "heif" | "heics" | "hif" | "jxl"
        | "jp2" | "j2c" | "j2k" | "jpf" | "jpm" | "jpx" | "jxr" | "wdp" | "hdp" | "ico" | "cur"
        | "icns" | "ani" | "svg" | "svgz" | "eps" | "psd" | "psb" | "ai" | "xcf" | "kra"
        | "ora" | "tga" | "pcx" | "exr" | "hdr" | "dds" | "pnm" | "pbm" | "pgm" | "ppm" | "pam"
        | "pfm" | "qoi" | "raw" | "cr2" | "cr3" | "crw" | "arw" | "dng" | "nef" | "nrw" | "raf"
        | "rw2" | "orf" | "sr2" | "srf" | "pef" | "srw" | "x3f" | "3fr" | "iiq" | "erf" | "kdc"
        | "mos" | "mrw" | "rwl" | "mef" | "dcr" | "xpm" | "xbm" | "wmf" | "emf" | "avifs"
        | "jps" | "mpo" | "pict" | "sgi" | "icb" | "wbmp" | "ktx" | "ktx2" => Image,
        "mp3" | "mp2" | "mp1" | "mpa" | "m4a" | "m4b" | "aac" | "ac3" | "eac3" | "flac"
        | "alac" | "wav" | "wave" | "wma" | "ogg" | "oga" | "opus" | "aif" | "aiff" | "aifc"
        | "amr" | "awb" | "ape" | "au" | "snd" | "caf" | "mka" | "mid" | "midi" | "kar" | "dts"
        | "dsf" | "dff" | "wv" | "tta" | "mpc" | "ra" | "ram" | "weba" | "spx" | "voc" | "pcm"
        | "mod" | "xm" | "it" | "s3m" | "aax" | "aa" | "f4a" | "f4b" | "m4r" | "w64" | "bwf"
        | "alaw" | "ulaw" | "ofr" | "tak" | "at3" | "ac4" | "m4p" | "adts" | "mlp" | "vqf"
        | "mpga" => Music,
        _ => registered(e),
    }
}
// Include additional media extensions registered on this Windows installation.
fn registered(e: &str) -> Kind {
    use std::{collections::HashMap, sync::OnceLock};
    static TYPES: OnceLock<HashMap<String, Kind>> = OnceLock::new();
    *TYPES
        .get_or_init(|| {
            let root = winreg::RegKey::predef(winreg::enums::HKEY_CLASSES_ROOT);
            let mut map = HashMap::new();
            for name in root.enum_keys().flatten().filter(|n| n.starts_with('.')) {
                let Ok(key) = root.open_subkey(&name) else {
                    continue;
                };
                for prop in ["PerceivedType", "Content Type"] {
                    let Ok(value) = key.get_value::<String, _>(prop) else {
                        continue;
                    };
                    let kind = match value.split('/').next() {
                        Some("video") => Video,
                        Some("image") => Image,
                        Some("audio") => Music,
                        Some("text") => Text,
                        _ => continue,
                    };
                    map.insert(name[1..].to_ascii_lowercase(), kind);
                    break;
                }
            }
            map
        })
        .get(e)
        .unwrap_or(&Other)
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Types(u8);
impl Types {
    pub fn all(self) -> bool {
        self.0 == 0
    }
    pub fn active(self, k: Kind) -> bool {
        self.0 & (1 << k as u8) != 0
    }
    pub fn toggle(&mut self, k: Option<Kind>) {
        if let Some(k) = k {
            self.0 ^= 1 << k as u8
        } else {
            self.0 = 0
        }
    }
    pub fn allows(self, k: Kind) -> bool {
        self.all() || self.active(k)
    }
    pub fn accepts(self, name: &str) -> bool {
        self.all()
            || self.allows(classify(name))
            || (self.active(Video)
                && name.rsplit_once('.').is_some_and(|(_, e)| {
                    e.eq_ignore_ascii_case("flv") || e.eq_ignore_ascii_case("f4v")
                }))
    }
    pub fn buttons<'a>(self, scan: bool) -> Element<'a, Action> {
        let mut list = row![btn("All types", Action::Type(scan, None), self.all())].spacing(5);
        for (k, title) in KINDS {
            list = list.push(btn(title, Action::Type(scan, Some(k)), self.active(k)));
        }
        list.wrap().into()
    }
}
#[derive(Default, Clone)]
pub struct Criteria {
    pub types: Types,
    pub query: String,
}
impl Criteria {
    pub fn accepts(&self, name: &str) -> bool {
        self.types.accepts(name)
            && (self.query.is_empty() || name.to_lowercase().contains(&self.query))
    }
}
