//! What a notebook can show besides text, tables, and charts: pictures,
//! sound, video, 3D models, documents, and pages, each named by its MIME type.
//!
//! The type is the program's to say and this module's to check: bytes that
//! are not what they are called are refused here, where the cell can say so,
//! rather than shown as an empty frame. Drawing them is one viewer's work,
//! `renderer.js` in the editor extension, which a rendered page carries too.

use crate::section::encode_base64;

/// The MIME type of a media display: `{"title", "mime", "bytes", "base64"}`.
pub const MEDIA_MIME: &str = "application/vnd.forgentex.media+json";

/// The most bytes one display may hold. Outputs travel as JSON text.
pub const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Every type that can be shown.
pub const TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/bmp",
    "image/svg+xml",
    "audio/wav",
    "audio/mpeg",
    "audio/ogg",
    "video/mp4",
    "video/webm",
    "model/stl",
    "model/obj",
    "model/gltf-binary",
    "text/html",
    "application/pdf",
    "text/csv",
    "text/tab-separated-values",
    "application/json",
    "text/plain",
    "text/x-latex",
    DOCX,
    XLSX,
    PPTX,
    GRAPH,
    CHART,
];

/// `{"nodes": [{"id", "label", "group", "detail"}], "edges": [{"from", "to",
/// "label"}]}`, to explore as a picture.
const GRAPH: &str = "application/vnd.forgentex.graph+json";
/// What `bar_chart` and `line_chart` display, written out by hand or by an
/// agent.
const CHART: &str = "application/vnd.forgentex.chart+json";

const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const PPTX: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Media {
    pub title: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl Media {
    /// Media whose bytes look like its type, or a trap's code and message.
    pub fn new(title: &str, mime: &str, bytes: Vec<u8>) -> Result<Self, (&'static str, String)> {
        if !TYPES.contains(&mime) {
            return Err((
                "media_type",
                format!("'{mime}' cannot be shown; use one of {}", TYPES.join(", ")),
            ));
        }
        if bytes.len() > MAX_BYTES {
            return Err((
                "media_size",
                format!(
                    "'{title}' is {}, and a display holds at most {}",
                    size_text(bytes.len()),
                    size_text(MAX_BYTES)
                ),
            ));
        }
        if !looks_like(mime, &bytes) {
            return Err((
                "media_format",
                format!("the bytes of '{title}' are not {mime}"),
            ));
        }
        Ok(Self {
            title: title.to_string(),
            mime: mime.to_string(),
            bytes,
        })
    }

    pub fn to_json(&self) -> String {
        format!(
            "{{\"title\": {}, \"mime\": {}, \"bytes\": {}, \"base64\": \"{}\"}}",
            crate::json::string(&self.title),
            crate::json::string(&self.mime),
            self.bytes.len(),
            encode_base64(&self.bytes)
        )
    }

    /// What a terminal, which cannot show it, says instead.
    pub fn to_text(&self) -> String {
        format!(
            "[{}: {}, {}]",
            self.title,
            self.mime,
            size_text(self.bytes.len())
        )
    }
}

fn size_text(bytes: usize) -> String {
    match bytes {
        0..=1023 => format!("{bytes} bytes"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

fn holds(bytes: &[u8], name: &[u8]) -> bool {
    bytes.windows(name.len()).any(|window| window == name)
}

/// Whether `bytes` start as a file of type `mime` does.
fn looks_like(mime: &str, bytes: &[u8]) -> bool {
    let at = |offset: usize, magic: &[u8]| bytes.get(offset..offset + magic.len()) == Some(magic);
    let text = || std::str::from_utf8(bytes).ok();
    match mime {
        "image/png" => at(0, b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => at(0, b"\xff\xd8\xff"),
        "image/gif" => at(0, b"GIF87a") || at(0, b"GIF89a"),
        "image/webp" => at(0, b"RIFF") && at(8, b"WEBP"),
        "image/bmp" => at(0, b"BM"),
        "image/svg+xml" => text().is_some_and(|text| text.contains("<svg")),
        "audio/wav" => at(0, b"RIFF") && at(8, b"WAVE"),
        // An MP3 starts with an ID3 tag or with a frame's sync bits.
        "audio/mpeg" => {
            at(0, b"ID3") || matches!(bytes, [0xff, second, ..] if second & 0xe0 == 0xe0)
        }
        "audio/ogg" => at(0, b"OggS"),
        "video/mp4" => at(4, b"ftyp"),
        "video/webm" => at(0, b"\x1a\x45\xdf\xa3"),
        // Binary STL is a header, a count, and 50 bytes per triangle; an
        // ASCII one starts with its keyword.
        "model/stl" => {
            let binary = bytes.get(80..84).is_some_and(|count| {
                let count = u32::from_le_bytes([count[0], count[1], count[2], count[3]]);
                bytes.len() as u64 == 84 + 50 * u64::from(count)
            });
            binary || text().is_some_and(|text| text.trim_start().starts_with("solid"))
        }
        "model/obj" => text().is_some_and(|text| {
            let has = |key: &str| text.lines().any(|line| line.trim_start().starts_with(key));
            has("v ") && has("f ")
        }),
        "model/gltf-binary" => at(0, b"glTF"),
        "text/html" | "text/csv" | "text/tab-separated-values" | "text/plain" | "text/x-latex" => {
            text().is_some_and(|text| !text.trim().is_empty())
        }
        "application/json" => text().is_some_and(crate::interp::is_json),
        GRAPH => {
            text().is_some_and(|text| crate::interp::is_json(text) && text.contains("\"edges\""))
        }
        CHART => {
            text().is_some_and(|text| crate::interp::is_json(text) && text.contains("\"series\""))
        }
        "application/pdf" => at(0, b"%PDF-"),
        // Office files are zips; which one shows in the part it must hold.
        _ if mime == DOCX => at(0, b"PK") && holds(bytes, b"word/document.xml"),
        _ if mime == XLSX => at(0, b"PK") && holds(bytes, b"xl/workbook.xml"),
        _ if mime == PPTX => at(0, b"PK") && holds(bytes, b"ppt/presentation.xml"),
        _ => false,
    }
}
