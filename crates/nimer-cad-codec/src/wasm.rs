//! Coarse WebAssembly (`wasm-bindgen`) entry points for browser/WebWorker execution.
//!
//! Designed so each JS <-> WASM boundary crossing transfers one flat `Uint8Array` or JSON
//! buffer rather than making chatty per-entity calls (`DESIGN.md` §1 finding 6, §7 rule 6).

use wasm_bindgen::prelude::*;

use crate::diff::diff_documents;
use crate::dual_store::LosslessDrawing;
use crate::error::{parse_dxf_version, CadFormat};
use crate::patch::{apply_patch_and_verify, PatchRequest};

fn to_js_err(err: crate::error::CodecError) -> JsValue {
    JsValue::from_str(&err.to_json_value().to_string())
}

/// Inspect a `.dwg` or `.dxf` byte buffer and return JSON `InspectSummary` (including `FileReport` and `CompactMemoryStats`).
#[wasm_bindgen]
pub fn wasm_inspect(bytes: &[u8]) -> std::result::Result<String, JsValue> {
    let drawing = LosslessDrawing::from_bytes(bytes).map_err(to_js_err)?;
    let summary = drawing.inspect();
    serde_json::to_string(&summary).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Read a `.dwg` or `.dxf` byte buffer and export the full Canonical Drafting JSON + `FileReport`.
#[wasm_bindgen]
pub fn wasm_read_canonical(bytes: &[u8]) -> std::result::Result<String, JsValue> {
    let drawing = LosslessDrawing::from_bytes(bytes).map_err(to_js_err)?;
    let out = drawing.to_canonical_output();
    serde_json::to_string(&out).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Preview `"save_as"` conversion loss report as JSON before converting.
#[wasm_bindgen]
pub fn wasm_preview_convert_report(
    bytes: &[u8],
    target_format: &str,
    target_version: &str,
) -> std::result::Result<String, JsValue> {
    let drawing = LosslessDrawing::from_bytes(bytes).map_err(to_js_err)?;
    let fmt = CadFormat::parse_str(target_format).map_err(to_js_err)?;
    let ver = parse_dxf_version(target_version).map_err(to_js_err)?;
    let report = drawing.preview_conversion_report(fmt, ver);
    serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
}

/// Apply JSON `PatchRequest` (`move_wall`, `update_entity`, `add_entity`, `delete_entity`)
/// to input `.dwg`/`.dxf` bytes, verify differential preservation, and return patched bytes.
#[wasm_bindgen]
pub fn wasm_patch(bytes: &[u8], ops_json: &str) -> std::result::Result<Vec<u8>, JsValue> {
    let req: PatchRequest = serde_json::from_str(ops_json).map_err(|e| to_js_err(e.into()))?;
    let (patched_bytes, _, _) = apply_patch_and_verify(bytes, None, &req).map_err(to_js_err)?;
    Ok(patched_bytes)
}

/// Convert input `.dwg`/`.dxf` bytes to `(target_format, target_version)` and return serialized bytes.
#[wasm_bindgen]
pub fn wasm_convert(
    bytes: &[u8],
    target_format: &str,
    target_version: &str,
) -> std::result::Result<Vec<u8>, JsValue> {
    let drawing = LosslessDrawing::from_bytes(bytes).map_err(to_js_err)?;
    let fmt = CadFormat::parse_str(target_format).map_err(to_js_err)?;
    let ver = parse_dxf_version(target_version).map_err(to_js_err)?;
    let (out_bytes, _) = drawing.convert_to_bytes(fmt, ver).map_err(to_js_err)?;
    Ok(out_bytes)
}

/// Compare two `.dwg`/`.dxf` byte buffers object-by-object by handle and return JSON `DiffReport`.
#[wasm_bindgen]
pub fn wasm_diff(bytes_a: &[u8], bytes_b: &[u8]) -> std::result::Result<String, JsValue> {
    let doc_a = LosslessDrawing::from_bytes(bytes_a).map_err(to_js_err)?;
    let doc_b = LosslessDrawing::from_bytes(bytes_b).map_err(to_js_err)?;
    let diff = diff_documents(&doc_a.doc, &doc_b.doc);
    serde_json::to_string(&diff).map_err(|e| JsValue::from_str(&e.to_string()))
}
