//! # `nimer-cad-codec`
//!
//! Lossless `.dwg` (R10–2018) and `.dxf` reader, writer, patcher, and differential verifier
//! in Rust and WebAssembly, licensed under **MPL-2.0**.
//!
//! ## Architecture Highlights
//! - **Compact Arena & Index (`CompactEntityIndex`)**: fixed 56-byte `CompactEntityRecord` entries
//!   plus a contiguous raw-byte arena (`Vec<u8>`) keeping index overhead lightweight for WebAssembly
//!   and mobile browsers.
//! - **Lossless Dual-Store (`LosslessDrawing`)**: untouched entities retain their original raw DWG
//!   records, handles, owners, XDATA, reactors, and unknown proxy payloads; modified entities re-encode
//!   only their own record; added entities allocate `max_handle + 1`; deleted entities scrub owner and
//!   reactor references cleanly.
//! - **Transparent `FileReport`**: every read, write, patch, and `"save_as"` conversion reports
//!   counts and items for `understood`, `kept_opaque`, `approximated`, and `lost` records with
//!   Hebrew-first bilingual diagnostics (`message_he`, `message_en`).
//! - **Object-by-Object Differential Verifier (`diff_documents`)**: matches entities by handle
//!   (`u64`) and verifies that single-entity patches leave zero unintended changes across the drawing.

pub mod canonical;
pub mod compact_index;
pub mod diff;
pub mod dual_store;
pub mod error;
pub mod patch;
pub mod report;

#[cfg(feature = "wasm")]
pub mod wasm;

pub use acadrust as core;
pub use canonical::{
    export_canonical_document, CanonicalCodecOutput, CanonicalColor, CanonicalDocumentEnvelope,
    CanonicalEntity, CanonicalGeometry, CanonicalLayer, CanonicalLayout, CanonicalProxyText,
    PolylineVertex,
};
pub use compact_index::{
    CompactEntityIndex, CompactEntityRecord, CompactMemoryStats, CompactRecordFlags, EntityKindTag,
};
pub use diff::{diff_documents, DiffReport, EntityDiffEntry};
pub use dual_store::{InspectSummary, LosslessDrawing};
pub use error::{
    detect_format_and_encryption, format_version_code, parse_dxf_version, CadFormat, CodecError,
    Result,
};
pub use patch::{
    apply_patch_and_verify, DiffSummaryCompact, PatchOp, PatchOutcomeReport, PatchRequest,
    SaveAsTarget,
};
pub use report::{
    build_conversion_report, build_document_report, FileReport, FontSubstitution,
    PreservationStatus, ReportCounts, ReportItem, ReportWarning,
};
