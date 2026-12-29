//! Structured error types and format/encryption pre-detection for `nimer-cad-codec`.
//!
//! All user-facing diagnostics carry Hebrew first (`message_he`) and English second (`message_en`).

use acadrust::{DxfError, DxfVersion};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Supported CAD container formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CadFormat {
    Dwg,
    Dxf,
}

impl CadFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            CadFormat::Dwg => "dwg",
            CadFormat::Dxf => "dxf",
        }
    }

    pub fn parse_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "dwg" | ".dwg" => Ok(CadFormat::Dwg),
            "dxf" | ".dxf" => Ok(CadFormat::Dxf),
            other => Err(CodecError::InvalidOperation {
                message: format!("Unsupported target format '{other}' (expected 'dwg' or 'dxf')"),
            }),
        }
    }
}

/// Structured codec errors with bilingual messages where applicable.
#[derive(Debug, Error)]
pub enum CodecError {
    /// Encrypted / password-protected `.dwg` drawing.
    #[error("{message_en}")]
    EncryptedDrawing {
        format_version: Option<String>,
        message_he: String,
        message_en: String,
    },

    /// Recognised external 3D/BIM format outside codec scope (e.g. RVT, SKP) or unknown binary.
    #[error("{message_en}")]
    UnsupportedFormat {
        detected: String,
        message_he: String,
        message_en: String,
    },

    /// Unsupported legacy DWG/DXF version (e.g. pre-R10).
    #[error("{message_en}")]
    UnsupportedVersion {
        version: String,
        message_he: String,
        message_en: String,
    },

    /// Handle requested in a patch operation does not exist.
    #[error("Entity handle {handle} not found in drawing")]
    EntityNotFound { handle: String },

    /// Attempted to modify an opaque/foreign proxy entity without explicit deletion.
    #[error("Entity {handle} ({entity_type}) is an opaque foreign record and cannot be modified in place")]
    EntityLockedOpaque { handle: String, entity_type: String },

    /// Post-patch differential verification caught an unintended change.
    #[error("Differential verification failed: {details}")]
    VerificationFailed { details: String },

    /// Invalid CLI/JSON patch parameter.
    #[error("{message}")]
    InvalidOperation { message: String },

    /// Underlying I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization/deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Core stream parser/writer error.
    #[error("{0}")]
    Core(DxfError),
}

impl CodecError {
    pub fn encrypted(version: Option<String>) -> Self {
        Self::EncryptedDrawing {
            format_version: version,
            message_he: "הקובץ מוגן בסיסמה. שמרו אותו ללא סיסמה והעלו שוב.".to_string(),
            message_en: "Drawing is password-protected; please save it without a password."
                .to_string(),
        }
    }

    /// Structured JSON representation of an error for CLI `--json` and WASM callers.
    pub fn to_json_value(&self) -> serde_json::Value {
        match self {
            CodecError::EncryptedDrawing {
                format_version,
                message_he,
                message_en,
            } => serde_json::json!({
                "error": "EncryptedDrawing",
                "format_version": format_version,
                "message_he": message_he,
                "message_en": message_en,
            }),
            CodecError::UnsupportedFormat {
                detected,
                message_he,
                message_en,
            } => serde_json::json!({
                "error": "UnsupportedFormat",
                "detected": detected,
                "message_he": message_he,
                "message_en": message_en,
            }),
            CodecError::UnsupportedVersion {
                version,
                message_he,
                message_en,
            } => serde_json::json!({
                "error": "UnsupportedVersion",
                "version": version,
                "message_he": message_he,
                "message_en": message_en,
            }),
            other => serde_json::json!({
                "error": self.error_code(),
                "message_en": other.to_string(),
            }),
        }
    }

    pub fn error_code(&self) -> &'static str {
        match self {
            CodecError::EncryptedDrawing { .. } => "EncryptedDrawing",
            CodecError::UnsupportedFormat { .. } => "UnsupportedFormat",
            CodecError::UnsupportedVersion { .. } => "UnsupportedVersion",
            CodecError::EntityNotFound { .. } => "EntityNotFound",
            CodecError::EntityLockedOpaque { .. } => "EntityLockedOpaque",
            CodecError::VerificationFailed { .. } => "VerificationFailed",
            CodecError::InvalidOperation { .. } => "InvalidOperation",
            CodecError::Io(_) => "IoError",
            CodecError::Json(_) => "JsonError",
            CodecError::Core(_) => "CoreCodecError",
        }
    }
}

impl From<DxfError> for CodecError {
    fn from(err: DxfError) -> Self {
        match err {
            DxfError::Decryption(_) => CodecError::encrypted(None),
            DxfError::UnsupportedVersion(v) => CodecError::UnsupportedVersion {
                message_he: format!("גרסת הקובץ ({v}) ישנה מדי ואינה נתמכת ישירות."),
                message_en: format!("CAD file version '{v}' is unsupported."),
                version: v,
            },
            other => CodecError::Core(other),
        }
    }
}

pub type Result<T> = std::result::Result<T, CodecError>;

/// Parse a target version string such as `"AC1015"` or `"2000"`.
pub fn parse_dxf_version(version_str: &str) -> Result<DxfVersion> {
    let normalized = match version_str.trim().to_ascii_uppercase().as_str() {
        "R12" | "AC1009" => DxfVersion::AC1009,
        "R13" | "AC1012" => DxfVersion::AC1012,
        "R14" | "AC1014" => DxfVersion::AC1014,
        "2000" | "R2000" | "AC1015" => DxfVersion::AC1015,
        "2004" | "R2004" | "AC1018" => DxfVersion::AC1018,
        "2007" | "R2007" | "AC1021" => DxfVersion::AC1021,
        "2010" | "R2010" | "AC1024" => DxfVersion::AC1024,
        "2013" | "R2013" | "AC1027" => DxfVersion::AC1027,
        "2018" | "R2018" | "AC1032" => DxfVersion::AC1032,
        other => {
            let parsed = DxfVersion::parse(other);
            match parsed {
                Some(v) if v != DxfVersion::Unknown => v,
                _ => {
                    return Err(CodecError::InvalidOperation {
                        message: format!(
                            "Unknown CAD version '{version_str}' (expected AC1014, AC1015, AC1018, AC1021, AC1024, AC1027, or AC1032)"
                        ),
                    })
                }
            }
        }
    };
    Ok(normalized)
}

/// Format `DxfVersion` as canonical `ACxxxx` code.
pub fn format_version_code(v: DxfVersion) -> String {
    v.as_str().to_string()
}

/// Inspect raw bytes to detect container format, reject unsupported external formats
/// with clear bilingual instructions, and catch encrypted DWG headers immediately.
pub fn detect_format_and_encryption(bytes: &[u8], path_hint: Option<&str>) -> Result<CadFormat> {
    if bytes.is_empty() {
        return Err(CodecError::UnsupportedFormat {
            detected: "empty".to_string(),
            message_he: "הקובץ ריק.".to_string(),
            message_en: "The input file is empty.".to_string(),
        });
    }

    let ext_lower = path_hint
        .and_then(|p| p.rsplit_once('.'))
        .map(|(_, ext)| ext.to_ascii_lowercase());

    // Check RVT / SKP hints or magic headers to provide clear IFC export instructions.
    if ext_lower.as_deref() == Some("rvt") {
        return Err(CodecError::UnsupportedFormat {
            detected: "rvt".to_string(),
            message_he:
                "בשלב זה הקודק אינו קורא קובצי RVT ישירות. ייצאו IFC מתוכנת המקור והעלו אותו."
                    .to_string(),
            message_en:
                "RVT files are not read directly at this stage; export IFC from your authoring tool and upload it."
                    .to_string(),
        });
    }
    if ext_lower.as_deref() == Some("skp")
        || (bytes.len() >= 20 && &bytes[0..4] == b"\xFF\xFE\xFF\x0E")
    {
        return Err(CodecError::UnsupportedFormat {
            detected: "skp".to_string(),
            message_he: "בשלב זה הקודק אינו קורא קובצי SKP ישירות. ייצאו IFC או DWG והעלו אותו."
                .to_string(),
            message_en:
                "SKP files are not read directly at this stage; export IFC or DWG and upload it."
                    .to_string(),
        });
    }

    // Binary DXF 22-byte header sentinel per specification (ends with "\r\n\x1a\0")
    const BINARY_DXF_PREFIX: [u8; 18] = [
        0x41, 0x75, 0x74, 0x6F, 0x43, 0x41, 0x44, 0x20, 0x42, 0x69, 0x6E, 0x61, 0x72, 0x79, 0x20,
        0x44, 0x58, 0x46,
    ];
    if bytes.len() >= 22 && bytes[0..18] == BINARY_DXF_PREFIX {
        return Ok(CadFormat::Dxf);
    }

    // DWG magic header: starts with "AC" followed by version characters (6 bytes)
    if bytes.len() >= 6 && &bytes[0..2] == b"AC" && bytes[2].is_ascii_digit() {
        let ver_str = String::from_utf8_lossy(&bytes[0..6])
            .trim_end_matches('\0')
            .to_string();
        match ver_str.as_str() {
            "AC1.2" | "AC1.40" | "AC1.50" | "AC2.10" | "AC1002" | "AC1003" | "AC1004" => {
                return Err(CodecError::UnsupportedVersion {
                    message_he: format!("גרסת DWG ישנה ({ver_str}) מלפני R10 אינה נתמכת."),
                    message_en: format!("Pre-R10 DWG version '{ver_str}' is unsupported."),
                    version: ver_str,
                });
            }
            "AC1006" | "AC1009" | "AC1012" | "AC1014" | "AC1015" => {
                return Ok(CadFormat::Dwg);
            }
            "AC1018" | "AC1021" | "AC1024" | "AC1027" | "AC1032" => {
                // R2004+ stores 32-bit SecurityType at byte offset 0x18..0x1C.
                // Bit 0x0001 indicates encrypted drawing data; bit 0x0002 encrypted properties.
                if bytes.len() >= 0x1C {
                    let security_type =
                        u32::from_le_bytes([bytes[0x18], bytes[0x19], bytes[0x1A], bytes[0x1B]]);
                    if (security_type & 0x0001) != 0 {
                        return Err(CodecError::encrypted(Some(ver_str)));
                    }
                }
                return Ok(CadFormat::Dwg);
            }
            _ => {}
        }
    }

    // Check ASCII DXF (starts with optional BOM / whitespace + group code 0 or 999)
    let prefix = &bytes[..bytes.len().min(256)];
    let stripped = prefix.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(prefix);
    if let Ok(text) = std::str::from_utf8(stripped) {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        if let Some(first) = lines.next() {
            if first == "0" || first == "999" {
                return Ok(CadFormat::Dxf);
            }
        }
    } else {
        // Legacy 8-bit code-page DXF (e.g. Windows-1255 Hebrew comments at top of file):
        // check first ASCII token before any non-ASCII bytes.
        let ascii_head: Vec<u8> = stripped
            .iter()
            .copied()
            .take_while(|b| b.is_ascii_whitespace() || b.is_ascii_digit())
            .collect();
        if let Ok(head_str) = std::str::from_utf8(&ascii_head) {
            let trimmed = head_str.trim();
            if trimmed == "0" || trimmed == "999" {
                return Ok(CadFormat::Dxf);
            }
        }
    }

    if ext_lower.as_deref() == Some("dxf") {
        return Ok(CadFormat::Dxf);
    }

    Err(CodecError::UnsupportedFormat {
        detected: ext_lower.unwrap_or_else(|| "unknown".to_string()),
        message_he: "תבנית הקובץ אינה מזוהה כקובץ DWG או DXF תקין.".to_string(),
        message_en: "Input bytes are not a valid DWG or DXF file.".to_string(),
    })
}
