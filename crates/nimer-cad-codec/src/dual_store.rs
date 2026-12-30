//! Lossless Dual-Store (`LosslessDrawing`) combining the compact raw-byte arena index
//! (`CompactEntityIndex`) with on-demand parsed entity views and differential mutation tracking.

use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::Path;

use acadrust::{
    CadDocument, DwgReadOptions, DwgReader, DwgWriter, DxfReader, DxfReaderConfiguration,
    DxfVersion, DxfWriter,
};
use serde::{Deserialize, Serialize};

use crate::canonical::{export_canonical_document_with_skipped, CanonicalCodecOutput};
use crate::compact_index::{CompactEntityIndex, CompactMemoryStats};
use crate::error::{
    detect_format_and_encryption, format_version_code, CadFormat, CodecError, Result,
};
use crate::report::{build_conversion_report, build_document_report, FileReport};

/// Summary output of `nimer-cad-codec inspect`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectSummary {
    pub format: String,
    pub format_version: String,
    pub code_page: String,
    pub total_entities: usize,
    pub live_entities: usize,
    pub layer_count: usize,
    pub block_count: usize,
    pub layout_count: usize,
    pub entity_counts_by_type: std::collections::BTreeMap<String, usize>,
    pub memory_stats: CompactMemoryStats,
    pub report: FileReport,
}

/// Lossless dual-representation CAD drawing container.
///
/// Unchanged entities keep their verbatim raw DWG record bytes, handles, owners, XDATA,
/// reactors, and proxy payloads. Modified entities re-encode only their own record while
/// preserving handle, owner, layer, XDATA, and untouched fields. Added entities allocate
/// `max_handle + 1`, and deleted entities scrub owner and reactor references cleanly.
pub struct LosslessDrawing {
    pub source_format: CadFormat,
    pub source_version: DxfVersion,
    pub index: CompactEntityIndex,
    pub doc: CadDocument,
    pub dirty_handles: BTreeSet<u64>,
    pub added_handles: BTreeSet<u64>,
    pub deleted_handles: BTreeSet<u64>,
}

impl LosslessDrawing {
    /// Load a `.dwg` or `.dxf` file from disk into the lossless dual-store.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let path_ref = path.as_ref();
        let bytes = std::fs::read(path_ref)?;
        let hint = path_ref.to_str();
        Self::from_bytes_with_hint(&bytes, hint)
    }

    /// Load a `.dwg` or `.dxf` byte buffer into the lossless dual-store.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Self::from_bytes_with_hint(bytes, None)
    }

    /// Load bytes with an optional filename hint (used to give exact RVT/SKP guidance).
    pub fn from_bytes_with_hint(bytes: &[u8], path_hint: Option<&str>) -> Result<Self> {
        let format = detect_format_and_encryption(bytes, path_hint)?;
        let doc = match format {
            CadFormat::Dwg => {
                let options = DwgReadOptions {
                    failsafe: false,
                    skip_roundtrip_data: false,
                    ..DwgReadOptions::default()
                };
                let mut reader = DwgReader::from_stream_with_options(Cursor::new(bytes), options);
                reader.read()?
            }
            CadFormat::Dxf => {
                let config = DxfReaderConfiguration {
                    failsafe: false,
                    ..DxfReaderConfiguration::default()
                };
                let reader =
                    DxfReader::from_reader(Cursor::new(bytes.to_vec()))?.with_configuration(config);
                reader.read()?
            }
        };

        let source_version = doc.version;
        let index = CompactEntityIndex::from_document(&doc);

        Ok(Self {
            source_format: format,
            source_version,
            index,
            doc,
            dirty_handles: BTreeSet::new(),
            added_handles: BTreeSet::new(),
            deleted_handles: BTreeSet::new(),
        })
    }

    /// Produce a fast `InspectSummary` + `FileReport`.
    pub fn inspect(&self) -> InspectSummary {
        let report =
            build_document_report(&self.doc, self.source_format, self.source_version, "read");
        let mut entity_counts_by_type = std::collections::BTreeMap::new();
        let live_blocks: BTreeSet<u64> = self
            .doc
            .block_records
            .iter()
            .map(|br| br.handle.value())
            .collect();
        let mut live_entities = 0usize;
        for rec in self.index.records() {
            if rec
                .flags
                .contains(crate::compact_index::CompactRecordFlags::DELETED)
            {
                continue;
            }
            *entity_counts_by_type
                .entry(rec.kind.as_str().to_string())
                .or_insert(0) += 1;
            if rec.owner_handle == 0 || live_blocks.contains(&rec.owner_handle) {
                live_entities += 1;
            }
        }
        let layout_count = self
            .doc
            .objects
            .values()
            .filter(|o| matches!(o, acadrust::objects::ObjectType::Layout(_)))
            .count();

        InspectSummary {
            format: self.source_format.as_str().to_string(),
            format_version: format_version_code(self.source_version),
            code_page: self.doc.header.code_page.clone(),
            total_entities: self.doc.entity_count(),
            live_entities,
            layer_count: self.doc.layers.len(),
            block_count: self.doc.block_records.len(),
            layout_count,
            entity_counts_by_type,
            memory_stats: self.index.memory_stats(),
            report,
        }
    }

    /// Export full canonical drafting JSON + `FileReport`.
    pub fn to_canonical_output(&self) -> CanonicalCodecOutput {
        let ver_str = format_version_code(self.source_version);
        let mut report =
            build_document_report(&self.doc, self.source_format, self.source_version, "read");
        let (document, skipped_proxy_records) =
            export_canonical_document_with_skipped(&self.doc, &ver_str);
        if skipped_proxy_records > 0 {
            report.warnings.push(crate::report::ReportWarning {
                code: "proxy_skipped_records".to_string(),
                message_he: format!(
                    "דולגו {skipped_proxy_records} רשומות גרפיקת תצוגה לא נתמכות או פגומות"
                ),
                message_en: format!(
                    "Skipped {skipped_proxy_records} unsupported or malformed proxy-graphics records"
                ),
            });
        }
        CanonicalCodecOutput {
            report,
            format: self.source_format.as_str().to_string(),
            format_version: ver_str,
            code_page: self.doc.header.code_page.clone(),
            memory_stats: self.index.memory_stats(),
            document,
        }
    }

    /// Encode back in the drawing's original format and original version.
    pub fn write_same_version_bytes(&self) -> Result<(Vec<u8>, FileReport)> {
        let bytes = match self.source_format {
            CadFormat::Dwg => DwgWriter::write_to_vec(&self.doc)?,
            CadFormat::Dxf => DxfWriter::new(&self.doc).write_to_vec()?,
        };
        let report =
            build_document_report(&self.doc, self.source_format, self.source_version, "write");
        Ok((bytes, report))
    }

    /// Preview `"save_as"` conversion loss report without writing output bytes.
    pub fn preview_conversion_report(
        &self,
        target_format: CadFormat,
        target_version: DxfVersion,
    ) -> FileReport {
        build_conversion_report(
            &self.doc,
            self.source_format,
            self.source_version,
            target_format,
            target_version,
        )
    }

    /// Convert (`"save_as"`) to a target format (`DWG` or `DXF`) and version (`AC1014`..`AC1032`),
    /// returning the serialized bytes and the pre-save/conversion `FileReport`.
    pub fn convert_to_bytes(
        &self,
        target_format: CadFormat,
        target_version: DxfVersion,
    ) -> Result<(Vec<u8>, FileReport)> {
        let report = self.preview_conversion_report(target_format, target_version);

        if target_format == self.source_format && target_version == self.source_version {
            let bytes = match target_format {
                CadFormat::Dwg => DwgWriter::write_to_vec(&self.doc)?,
                CadFormat::Dxf => DxfWriter::new(&self.doc).write_to_vec()?,
            };
            return Ok((bytes, report));
        }

        let mut target_doc = self.doc.clone();
        target_doc.version = target_version;
        if target_version != self.source_version {
            // Invalidate version-specific raw DWG record caches so records re-encode cleanly
            // into the new version's binary stream format.
            for entity in target_doc.entities_mut() {
                entity.common_mut().raw_record = None;
            }
        }

        let bytes = match target_format {
            CadFormat::Dwg => {
                if target_version < DxfVersion::AC1012 {
                    return Err(CodecError::UnsupportedVersion {
                        version: format_version_code(target_version),
                        message_he: "כתיבת קובצי DWG נתמכת מגרסה R13/R14 (AC1012/AC1014) ומעלה."
                            .to_string(),
                        message_en:
                            "DWG writing requires target version R13/R14 (AC1012/AC1014) or newer."
                                .to_string(),
                    });
                }
                DwgWriter::write_to_vec(&target_doc)?
            }
            CadFormat::Dxf => DxfWriter::new(&target_doc)
                .with_version(target_version)
                .write_to_vec()?,
        };

        Ok((bytes, report))
    }

    /// Ensure a handle seed on `doc.header` stays strictly above `index.max_handle()`.
    pub(crate) fn sync_handle_seed(&mut self) {
        let next_seed = self.index.max_handle().saturating_add(1);
        if self.doc.header.handle_seed < next_seed {
            self.doc.header.handle_seed = next_seed;
        }
    }
}
