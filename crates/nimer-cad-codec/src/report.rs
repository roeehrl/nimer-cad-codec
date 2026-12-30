//! `FileReport` and pre-save version conversion analysis.
//!
//! Every read, write, patch, and conversion operation produces a structured `FileReport`
//! classifying what was `understood`, `kept_opaque`, `approximated`, or `lost`, with
//! Hebrew-first bilingual messages (`message_he`, `message_en`).

use std::collections::BTreeMap;

use acadrust::entities::EntityType;
use acadrust::objects::ObjectType;
use acadrust::{CadDocument, DxfVersion};
use serde::{Deserialize, Serialize};

use crate::compact_index::is_entity_opaque;
use crate::error::{format_version_code, CadFormat};

/// Status of an individual entity or object in a `FileReport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreservationStatus {
    Understood,
    KeptOpaque,
    Approximated,
    Lost,
}

/// Summary counts of a read or write operation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportCounts {
    pub understood: usize,
    pub kept_opaque: usize,
    pub approximated: usize,
    pub lost: usize,
}

/// Detailed report item for an opaque, approximated, or lost record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportItem {
    pub status: PreservationStatus,
    pub handle: String,
    pub entity_type: String,
    pub sheet: String,
    pub message_he: String,
    pub message_en: String,
}

/// Recorded font reference / substitution notice for SHX or missing fonts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontSubstitution {
    pub style_name: String,
    pub original_font: String,
    pub big_font: Option<String>,
    pub kind: String,
    pub message_he: String,
    pub message_en: String,
}

/// Bilingual warning emitted during read/write/convert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportWarning {
    pub code: String,
    pub message_he: String,
    pub message_en: String,
}

/// Complete `FileReport` returned by every codec operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReport {
    pub codec: String,
    pub codec_version: String,
    pub format: String,
    pub format_version: String,
    pub operation: String,
    pub counts: ReportCounts,
    pub items: Vec<ReportItem>,
    pub font_substitutions: Vec<FontSubstitution>,
    pub warnings: Vec<ReportWarning>,
}

/// Map owning block handle to human-readable sheet/block name (`"Model"`, layout name, or `"Block:<name>"`).
pub fn build_owner_sheet_map(doc: &CadDocument) -> BTreeMap<u64, String> {
    let mut layout_by_block: BTreeMap<u64, String> = BTreeMap::new();
    for obj in doc.objects.values() {
        if let ObjectType::Layout(layout) = obj {
            if !layout.block_record.is_null() && !layout.name.is_empty() {
                layout_by_block.insert(layout.block_record.value(), layout.name.clone());
            }
        }
    }

    let mut map = BTreeMap::new();
    for br in doc.block_records.iter() {
        let h = br.handle.value();
        let label = if br.is_model_space() {
            "Model".to_string()
        } else if let Some(layout_name) = layout_by_block.get(&h) {
            layout_name.clone()
        } else if br.is_paper_space() {
            br.name.clone()
        } else {
            format!("Block:{}", br.name)
        };
        map.insert(h, label);
    }
    map
}

/// Format handle as uppercase hexadecimal (`"3F2A"`).
pub fn format_handle(h: u64) -> String {
    format!("{h:X}")
}

/// Build a `FileReport` for reading or writing a `CadDocument`.
pub fn build_document_report(
    doc: &CadDocument,
    format: CadFormat,
    version: DxfVersion,
    operation: &str,
) -> FileReport {
    let owner_sheets = build_owner_sheet_map(doc);
    let mut counts = ReportCounts::default();
    let mut items = Vec::new();

    for entity in doc.entities() {
        let common = entity.common();
        let handle_str = format_handle(common.handle.value());
        let sheet = owner_sheets
            .get(&common.owner_handle.value())
            .cloned()
            .unwrap_or_else(|| "Orphan".to_string());

        if is_entity_opaque(entity) {
            counts.kept_opaque += 1;
            let entity_type = match entity {
                EntityType::Unknown(u) => {
                    if u.dxf_name.is_empty() {
                        "ACAD_PROXY_ENTITY".to_string()
                    } else {
                        u.dxf_name.clone()
                    }
                }
                EntityType::Extended(ext) => {
                    let name = ext.class_name();
                    if name.is_empty() {
                        "ACAD_PROXY_ENTITY".to_string()
                    } else {
                        name.to_string()
                    }
                }
                _ => "ACAD_PROXY_ENTITY".to_string(),
            };
            if items.len() < 500 {
                items.push(ReportItem {
                    status: PreservationStatus::KeptOpaque,
                    handle: handle_str,
                    entity_type,
                    sheet,
                    message_he: "עצם חיצוני נשמר כפי שהוא ללא שינוי".to_string(),
                    message_en: "Foreign proxy entity preserved bit-for-bit".to_string(),
                });
            }
        } else {
            counts.understood += 1;
        }
    }

    // Also account for opaque non-graphical objects in `doc.objects`.
    for (handle, obj) in &doc.objects {
        if let ObjectType::Unknown { type_name, .. } = obj {
            counts.kept_opaque += 1;
            if items.len() < 500 {
                let obj_name = if type_name.is_empty() {
                    "ACAD_PROXY_OBJECT".to_string()
                } else {
                    type_name.clone()
                };
                items.push(ReportItem {
                    status: PreservationStatus::KeptOpaque,
                    handle: format_handle(handle.value()),
                    entity_type: obj_name,
                    sheet: "Objects".to_string(),
                    message_he: "אובייקט נתונים חיצוני נשמר כפי שהוא ללא שינוי".to_string(),
                    message_en: "Foreign non-graphical object preserved bit-for-bit".to_string(),
                });
            }
        }
    }

    // Collect SHX / BigFont style notices so the text engine & UI report font usage transparently.
    let mut font_substitutions = Vec::new();
    for style in doc.text_styles.iter() {
        let font = style.font_file.trim();
        let big = style.big_font_file.trim();
        if font.is_empty() && big.is_empty() {
            continue;
        }
        let lower = font.to_ascii_lowercase();
        let is_shx =
            lower.ends_with(".shx") || (!lower.ends_with(".ttf") && !lower.ends_with(".otf"));
        if is_shx || !big.is_empty() {
            font_substitutions.push(FontSubstitution {
                style_name: style.name.clone(),
                original_font: font.to_string(),
                big_font: (!big.is_empty()).then(|| big.to_string()),
                kind: if !big.is_empty() {
                    "shx_bigfont".to_string()
                } else {
                    "shx".to_string()
                },
                message_he: format!(
                    "סגנון הטקסט '{}' משתמש בגופן SHX '{}' ויוצג באמצעות מנוע הגופנים החליפי",
                    style.name, font
                ),
                message_en: format!(
                    "Text style '{}' references SHX font '{}' and requires width-matched SHX rendering",
                    style.name, font
                ),
            });
        }
    }

    let mut warnings = Vec::new();
    if operation == "write" && format == CadFormat::Dwg {
        for diag in acadrust::DwgWriter::write_diagnostics(doc) {
            if diag.code == "dropped-entity" {
                counts.lost += 1;
                if items.len() < 500 {
                    items.push(ReportItem {
                        status: PreservationStatus::Lost,
                        handle: format_handle(diag.handle.value()),
                        entity_type: diag.table.clone(),
                        sheet: "Model".to_string(),
                        message_he: format!(
                            "העצם '{}' הושמט בכתיבת DWG ({})",
                            diag.table,
                            diag.handle.value()
                        ),
                        message_en: diag.message.clone(),
                    });
                }
                if warnings.len() < 100 {
                    warnings.push(ReportWarning {
                        code: "dropped_entity".to_string(),
                        message_he: format!(
                            "עצם '{}' ({:X}) הושמט בכתיבת קובץ DWG",
                            diag.table,
                            diag.handle.value()
                        ),
                        message_en: diag.message,
                    });
                }
            }
        }
    }
    for notif in doc.notifications.iter() {
        let msg = notif.message.trim();
        if msg.starts_with("Reading DWG file")
            || msg.starts_with("AC15 file header:")
            || msg.starts_with("AC18 inner header:")
            || msg.starts_with("AC18: Read ")
            || msg.starts_with("AcDs: attached ")
            || msg.starts_with("AC1021")
        {
            continue;
        }
        if warnings.len() < 100 {
            if msg.starts_with("bit desync:") {
                warnings.push(ReportWarning {
                    code: "bit_desync".to_string(),
                    message_he: format!("אי־סנכרון ביטים בקריאת קובץ DWG: {msg}"),
                    message_en: msg.to_string(),
                });
            } else {
                warnings.push(ReportWarning {
                    code: "reader_diagnostic".to_string(),
                    message_he: format!("אבחון קריאה: {msg}"),
                    message_en: msg.to_string(),
                });
            }
        }
    }

    FileReport {
        codec: "nimer-cad-codec".to_string(),
        codec_version: env!("CARGO_PKG_VERSION").to_string(),
        format: format.as_str().to_string(),
        format_version: format_version_code(version),
        operation: operation.to_string(),
        counts,
        items,
        font_substitutions,
        warnings,
    }
}

/// Build a `"save_as"` / `convert` report detailing what is preserved, kept opaque,
/// approximated, or lost when converting to `(target_format, target_version)`.
pub fn build_conversion_report(
    doc: &CadDocument,
    source_format: CadFormat,
    source_version: DxfVersion,
    target_format: CadFormat,
    target_version: DxfVersion,
) -> FileReport {
    let owner_sheets = build_owner_sheet_map(doc);
    let mut counts = ReportCounts::default();
    let mut items = Vec::new();
    let mut warnings = Vec::new();

    if source_version != target_version || source_format != target_format {
        warnings.push(ReportWarning {
            code: "save_as_version_change".to_string(),
            message_he: format!(
                "שמירה בשם מ־{} ({}) אל {} ({})",
                source_format.as_str().to_uppercase(),
                format_version_code(source_version),
                target_format.as_str().to_uppercase(),
                format_version_code(target_version),
            ),
            message_en: format!(
                "Save-as conversion from {} ({}) to {} ({})",
                source_format.as_str().to_uppercase(),
                format_version_code(source_version),
                target_format.as_str().to_uppercase(),
                format_version_code(target_version),
            ),
        });
    }

    for entity in doc.entities() {
        let common = entity.common();
        let handle_str = format_handle(common.handle.value());
        let sheet_opt = owner_sheets.get(&common.owner_handle.value());

        // Retained DWG orphan records (erased anonymous blocks) are not part of DXF's live sections.
        if sheet_opt.is_none() && target_format == CadFormat::Dxf {
            counts.lost += 1;
            if items.len() < 500 {
                items.push(ReportItem {
                    status: PreservationStatus::Lost,
                    handle: handle_str,
                    entity_type: entity_type_label(entity),
                    sheet: "Orphan".to_string(),
                    message_he: "רשומת שארית מבלוק שנמחק אינה נשמרת בייצוא ל־DXF".to_string(),
                    message_en: "Unreferenced erased-block orphan record is omitted in DXF export"
                        .to_string(),
                });
            }
            continue;
        }

        let sheet = sheet_opt.cloned().unwrap_or_else(|| "Orphan".to_string());

        if is_entity_opaque(entity) {
            match (source_format, target_format) {
                (CadFormat::Dwg, CadFormat::Dxf) => {
                    // Raw DWG-only unknown class without DXF groups cannot be emitted verbatim to DXF
                    let has_dxf_groups = match entity {
                        EntityType::Unknown(u) => {
                            u.raw_dxf_codes.as_ref().is_some_and(|c| !c.is_empty())
                        }
                        _ => false,
                    };
                    if has_dxf_groups {
                        counts.kept_opaque += 1;
                    } else if entity.proxy_graphics_bytes().is_some() {
                        counts.approximated += 1;
                        if items.len() < 500 {
                            items.push(ReportItem {
                                status: PreservationStatus::Approximated,
                                handle: handle_str,
                                entity_type: entity_type_label(entity),
                                sheet,
                                message_he: "גרפיקת התצוגה של העצם החיצוני מ־DWG נשמרה, אך הנתונים הבינאריים הגולמיים אינם נכתבים ל־DXF"
                                    .to_string(),
                                message_en:
                                    "DWG foreign proxy entity graphics were preserved, while raw DWG binary class data is omitted in DXF"
                                        .to_string(),
                            });
                        }
                    } else {
                        counts.lost += 1;
                        if items.len() < 500 {
                            items.push(ReportItem {
                                status: PreservationStatus::Lost,
                                handle: handle_str,
                                entity_type: entity_type_label(entity),
                                sheet,
                                message_he: "עצם בינארי חיצוני מ־DWG ללא ייצוג DXF יושמט בהמרה ל־DXF"
                                    .to_string(),
                                message_en:
                                    "DWG-only binary proxy entity without DXF group records will be omitted in DXF"
                                        .to_string(),
                            });
                        }
                    }
                }
                _ if source_version != target_version => {
                    counts.approximated += 1;
                    if items.len() < 500 {
                        items.push(ReportItem {
                            status: PreservationStatus::Approximated,
                            handle: handle_str,
                            entity_type: entity_type_label(entity),
                            sheet,
                            message_he:
                                "עצם חיצוני הועבר לגרסת קובץ אחרת ועלול לאבד שדות תלויי גרסה"
                                    .to_string(),
                            message_en: "Foreign proxy entity transcoded across format versions"
                                .to_string(),
                        });
                    }
                }
                _ => {
                    counts.kept_opaque += 1;
                }
            }
            continue;
        }

        // Check version-downgrade losses/approximations on understood entities.
        if target_version < DxfVersion::AC1021
            && matches!(
                entity,
                EntityType::Surface(_) | EntityType::Light(_) | EntityType::Mesh(_)
            )
        {
            counts.approximated += 1;
            if items.len() < 500 {
                items.push(ReportItem {
                    status: PreservationStatus::Approximated,
                    handle: handle_str,
                    entity_type: entity_type_label(entity),
                    sheet,
                    message_he: "עצם מגרסה חדשה מומר או מופשט בשמירה לגרסה ישנה מלפני 2007"
                        .to_string(),
                    message_en:
                        "R2007+ entity is downgraded or simplified when saving to pre-2007 format"
                            .to_string(),
                });
            }
        } else if target_version < DxfVersion::AC1018
            && source_version >= DxfVersion::AC1018
            && matches!(
                entity,
                EntityType::Solid3D(_) | EntityType::Region(_) | EntityType::Body(_)
            )
        {
            counts.approximated += 1;
            if items.len() < 500 {
                items.push(ReportItem {
                    status: PreservationStatus::Approximated,
                    handle: handle_str,
                    entity_type: entity_type_label(entity),
                    sheet,
                    message_he: "גוף תלת־ממדי מומר מתבנית SAB בינארית לתבנית טקסט SAT ישנה"
                        .to_string(),
                    message_en:
                        "3D modeler body downgraded from binary SAB v2 to legacy SAT v1 text"
                            .to_string(),
                });
            }
        } else {
            counts.understood += 1;
        }
    }

    let base = build_document_report(doc, target_format, target_version, "convert");
    FileReport {
        codec: base.codec,
        codec_version: base.codec_version,
        format: base.format,
        format_version: base.format_version,
        operation: "convert".to_string(),
        counts,
        items,
        font_substitutions: base.font_substitutions,
        warnings,
    }
}

fn entity_type_label(entity: &EntityType) -> String {
    match entity {
        EntityType::Unknown(u) if !u.dxf_name.is_empty() => u.dxf_name.clone(),
        EntityType::Extended(e) if !e.class_name().is_empty() => e.class_name().to_string(),
        other => crate::compact_index::EntityKindTag::from_entity(other)
            .as_str()
            .to_string(),
    }
}
