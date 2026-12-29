//! Object-by-object differential CAD comparison machine (`nimer-cad-codec diff`).
//!
//! Matches every entity **by handle** (`u64`) rather than array order, separates live
//! block/space entities from retained DWG erased-block orphans, and reports exact field-level
//! differences across headers, symbol tables, and entities.

use std::collections::{BTreeMap, BTreeSet};

use acadrust::entities::{EntityCommon, EntityType};
use acadrust::{CadDocument, Handle};
use serde::{Deserialize, Serialize};

use crate::compact_index::EntityKindTag;
use crate::report::{build_owner_sheet_map, format_handle};

/// Structured differential comparison report between two drawings (`file_a` and `file_b`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffReport {
    pub identical: bool,
    pub total_differences: usize,
    pub version_a: String,
    pub version_b: String,
    pub live_entities_a: usize,
    pub live_entities_b: usize,
    pub unchanged_live_entities: usize,
    pub added_handles: Vec<String>,
    pub removed_handles: Vec<String>,
    pub modified_entities: Vec<EntityDiffEntry>,
    pub table_diffs: Vec<String>,
    pub header_diffs: Vec<String>,
    pub orphan_only_in_a: usize,
    pub orphan_only_in_b: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntityDiffEntry {
    pub handle: String,
    pub entity_type: String,
    pub sheet: String,
    pub layer: String,
    pub field_diffs: Vec<String>,
}

/// Compare two `CadDocument` instances object-by-object by handle.
pub fn diff_documents(doc_a: &CadDocument, doc_b: &CadDocument) -> DiffReport {
    let mut header_diffs = Vec::new();
    let mut table_diffs = Vec::new();

    compare_headers(&doc_a.header, &doc_b.header, &mut header_diffs);
    compare_tables(doc_a, doc_b, &mut table_diffs);

    let sheets_a = build_owner_sheet_map(doc_a);
    let sheets_b = build_owner_sheet_map(doc_b);

    let live_blocks_a: BTreeSet<u64> = doc_a
        .block_records
        .iter()
        .map(|br| br.handle.value())
        .collect();
    let live_blocks_b: BTreeSet<u64> = doc_b
        .block_records
        .iter()
        .map(|br| br.handle.value())
        .collect();

    let mut live_a: BTreeMap<u64, &EntityType> = BTreeMap::new();
    let mut orphans_a: BTreeSet<u64> = BTreeSet::new();
    for e in doc_a.entities() {
        let h = e.common().handle.value();
        let owner = e.common().owner_handle.value();
        if owner == 0 || live_blocks_a.contains(&owner) {
            live_a.insert(h, e);
        } else {
            orphans_a.insert(h);
        }
    }

    let mut live_b: BTreeMap<u64, &EntityType> = BTreeMap::new();
    let mut orphans_b: BTreeSet<u64> = BTreeSet::new();
    for e in doc_b.entities() {
        let h = e.common().handle.value();
        let owner = e.common().owner_handle.value();
        if owner == 0 || live_blocks_b.contains(&owner) {
            live_b.insert(h, e);
        } else {
            orphans_b.insert(h);
        }
    }

    let mut removed_handles = Vec::new();
    let mut added_handles = Vec::new();
    let mut modified_entities = Vec::new();
    let mut unchanged_live_entities = 0usize;

    for (&handle, &ent_a) in &live_a {
        match live_b.get(&handle) {
            None => {
                removed_handles.push(format_handle(handle));
            }
            Some(&ent_b) => {
                let diffs = compare_entity_pair(doc_a, ent_a, doc_b, ent_b);
                if diffs.is_empty() {
                    unchanged_live_entities += 1;
                } else {
                    let sheet = sheets_a
                        .get(&ent_a.common().owner_handle.value())
                        .or_else(|| sheets_b.get(&ent_b.common().owner_handle.value()))
                        .cloned()
                        .unwrap_or_else(|| "Model".to_string());
                    modified_entities.push(EntityDiffEntry {
                        handle: format_handle(handle),
                        entity_type: EntityKindTag::from_entity(ent_a).as_str().to_string(),
                        sheet,
                        layer: ent_a.common().layer.clone(),
                        field_diffs: diffs,
                    });
                }
            }
        }
    }

    for &handle in live_b.keys() {
        if !live_a.contains_key(&handle) {
            added_handles.push(format_handle(handle));
        }
    }

    let orphan_only_in_a = orphans_a.difference(&orphans_b).count();
    let orphan_only_in_b = orphans_b.difference(&orphans_a).count();

    let total_differences = header_diffs.len()
        + table_diffs.len()
        + removed_handles.len()
        + added_handles.len()
        + modified_entities.len();

    DiffReport {
        identical: total_differences == 0,
        total_differences,
        version_a: doc_a.version.as_str().to_string(),
        version_b: doc_b.version.as_str().to_string(),
        live_entities_a: live_a.len(),
        live_entities_b: live_b.len(),
        unchanged_live_entities,
        added_handles,
        removed_handles,
        modified_entities,
        table_diffs,
        header_diffs,
        orphan_only_in_a,
        orphan_only_in_b,
    }
}

fn compare_headers(
    a: &acadrust::document::HeaderVariables,
    b: &acadrust::document::HeaderVariables,
    out: &mut Vec<String>,
) {
    macro_rules! cmp_eq {
        ($field:ident) => {
            if a.$field != b.$field {
                out.push(format!(
                    "{}: {:?} -> {:?}",
                    stringify!($field),
                    a.$field,
                    b.$field
                ));
            }
        };
    }
    macro_rules! cmp_f64 {
        ($field:ident) => {
            if (a.$field - b.$field).abs() > 1e-9 {
                out.push(format!(
                    "{}: {} -> {}",
                    stringify!($field),
                    a.$field,
                    b.$field
                ));
            }
        };
    }
    cmp_eq!(insertion_units);
    cmp_eq!(measurement);
    cmp_eq!(ortho_mode);
    cmp_eq!(fill_mode);
    cmp_eq!(mirror_text);
    cmp_eq!(linear_unit_format);
    cmp_eq!(linear_unit_precision);
    cmp_f64!(linetype_scale);
    cmp_f64!(text_height);
    cmp_f64!(dim_scale);
    cmp_f64!(dim_arrow_size);
    cmp_f64!(dim_text_height);
}

fn is_anonymous_block_name(name: &str) -> bool {
    name.starts_with('*')
        && !name.eq_ignore_ascii_case("*Model_Space")
        && !name.to_ascii_uppercase().starts_with("*PAPER_SPACE")
}

fn canonical_block_ref_key(doc: &CadDocument, block_name: &str) -> String {
    if is_anonymous_block_name(block_name) {
        if let Some(br) = doc.block_records.get(block_name) {
            if !br.handle.is_null() {
                let prefix = &block_name[..block_name.len().min(2)].to_ascii_uppercase();
                return format!("{prefix}@{:X}", br.handle.value());
            }
        }
    }
    block_name.to_ascii_uppercase()
}

fn compare_tables(a: &CadDocument, b: &CadDocument, out: &mut Vec<String>) {
    let layers_a: BTreeSet<String> = a.layers.iter().map(|l| l.name.to_uppercase()).collect();
    let layers_b: BTreeSet<String> = b.layers.iter().map(|l| l.name.to_uppercase()).collect();
    if layers_a != layers_b {
        out.push(format!(
            "Layers differ: count {} -> {}",
            layers_a.len(),
            layers_b.len()
        ));
    }
    let named_blocks_a: BTreeSet<String> = a
        .block_records
        .iter()
        .filter(|br| !is_anonymous_block_name(&br.name))
        .map(|br| br.name.to_uppercase())
        .collect();
    let named_blocks_b: BTreeSet<String> = b
        .block_records
        .iter()
        .filter(|br| !is_anonymous_block_name(&br.name))
        .map(|br| br.name.to_uppercase())
        .collect();
    let anon_count_a = a
        .block_records
        .iter()
        .filter(|br| is_anonymous_block_name(&br.name))
        .count();
    let anon_count_b = b
        .block_records
        .iter()
        .filter(|br| is_anonymous_block_name(&br.name))
        .count();
    if named_blocks_a != named_blocks_b || anon_count_a != anon_count_b {
        out.push(format!(
            "BlockRecords differ: named {} -> {}, anonymous {} -> {}",
            named_blocks_a.len(),
            named_blocks_b.len(),
            anon_count_a,
            anon_count_b
        ));
    }
}

fn normalize_common_for_diff(common: &mut EntityCommon) {
    common.raw_record = None;
    common.layer_handle = None;
    common.linetype_handle = None;
    common.owner_handle = Handle::NULL;
    common.reactors.clear();
    common.xdictionary_handle = None;
    common.color_book_handle = None;
    common.full_visual_style_handle = None;
    common.face_visual_style_handle = None;
    common.edge_visual_style_handle = None;
    common.material_handle = None;
    common.plotstyle_handle = None;
    common.entity_mode = None;
    common.r12_metadata = None;
    common.has_ds_data = false;
    common.extended_data.raw_dwg_eed.clear();
    if common.linetype.eq_ignore_ascii_case("ByLayer") {
        common.linetype.clear();
    }
}

fn normalize_entity_for_diff(doc: &CadDocument, entity: &mut EntityType) {
    normalize_common_for_diff(entity.common_mut());
    match entity {
        EntityType::Dimension(d) => {
            let base = d.base_mut();
            if !base.block_name.is_empty() {
                base.block_name = canonical_block_ref_key(doc, &base.block_name);
            }
        }
        EntityType::Table(t) => {
            if !t.block_name.is_empty() {
                t.block_name = canonical_block_ref_key(doc, &t.block_name);
            }
            t.block_record_handle = None;
            t.table_style_handle = None;
        }
        EntityType::Polyline3D(p) => {
            p.seqend_handle = None;
            for v in &mut p.vertices {
                v.handle = Handle::NULL;
                v.layer.clear();
            }
        }
        EntityType::Polyline2D(p) => {
            p.seqend_handle = None;
            for v in &mut p.vertices {
                v.handle = Handle::NULL;
            }
        }
        EntityType::PolyfaceMesh(pf) => {
            pf.seqend_handle = None;
            for v in &mut pf.vertices {
                normalize_common_for_diff(&mut v.common);
            }
            for f in &mut pf.faces {
                normalize_common_for_diff(&mut f.common);
            }
        }
        EntityType::Hatch(h) => {
            for path in &mut h.paths {
                path.boundary_handles.clear();
            }
        }
        EntityType::MLine(ml) => {
            ml.style_handle = None;
        }
        EntityType::MultiLeader(mld) => {
            mld.style_handle = None;
            mld.line_type_handle = None;
            mld.arrowhead_handle = None;
            mld.text_style_handle = None;
            mld.block_content_handle = None;
            mld.context.text_style_handle = None;
            mld.context.block_content_handle = None;
            mld.context.scale_handle = None;
            for root in &mut mld.context.leader_roots {
                for line in &mut root.lines {
                    line.line_type_handle = None;
                    line.arrowhead_handle = None;
                }
            }
            for attr in &mut mld.block_attributes {
                attr.attribute_definition_handle = None;
            }
        }
        EntityType::Tolerance(t) => {
            t.dimension_style_handle = None;
        }
        EntityType::Shape(s) => {
            s.style_handle = None;
        }
        EntityType::Leader(l) => {
            l.annotation_handle = Handle::NULL;
        }
        EntityType::Viewport(v) => {
            v.dxf_status = None;
            v.ucs_handle = Handle::NULL;
            v.base_ucs_handle = Handle::NULL;
            v.background_handle = Handle::NULL;
            v.shade_plot_handle = Handle::NULL;
            v.visual_style_handle = Handle::NULL;
            v.sun_handle = Handle::NULL;
            v.clip_boundary_handle = Handle::NULL;
            v.frozen_layers.clear();
        }
        EntityType::Insert(ins) => {
            if !ins.block_name.is_empty() {
                ins.block_name = canonical_block_ref_key(doc, &ins.block_name);
            }
            ins.seqend_handle = None;
            for attr in &mut ins.attributes {
                normalize_common_for_diff(&mut attr.common);
                attr.attdef_handle = Handle::NULL;
            }
        }
        EntityType::RasterImage(r) => {
            r.definition_handle = None;
            r.definition_reactor_handle = None;
        }
        EntityType::Wipeout(w) => {
            w.definition_handle = None;
            w.definition_reactor_handle = None;
        }
        EntityType::Text(t) => {
            t.style = t.style.to_uppercase();
        }
        EntityType::MText(m) => {
            m.style = m.style.to_uppercase();
        }
        EntityType::Solid3D(s) => {
            s.history_handle = None;
        }
        EntityType::Body(b) => {
            b.history_handle = None;
        }
        EntityType::Surface(sf) => {
            sf.history_handle = None;
        }
        _ => {}
    }
}

fn compare_entity_pair(
    doc_a: &CadDocument,
    ent_a: &EntityType,
    doc_b: &CadDocument,
    ent_b: &EntityType,
) -> Vec<String> {
    let mut a = ent_a.clone();
    let mut b = ent_b.clone();

    let mut diffs = Vec::new();
    let ca = a.common();
    let cb = b.common();
    if !ca.layer.eq_ignore_ascii_case(&cb.layer) {
        diffs.push(format!("common.layer: {:?} -> {:?}", ca.layer, cb.layer));
    }
    if ca.color != cb.color {
        diffs.push(format!("common.color: {:?} -> {:?}", ca.color, cb.color));
    }
    if ca.line_weight != cb.line_weight {
        diffs.push(format!(
            "common.line_weight: {:?} -> {:?}",
            ca.line_weight, cb.line_weight
        ));
    }
    if (ca.linetype_scale - cb.linetype_scale).abs() > 1e-9 {
        diffs.push(format!(
            "common.linetype_scale: {} -> {}",
            ca.linetype_scale, cb.linetype_scale
        ));
    }
    if ca.invisible != cb.invisible {
        diffs.push(format!(
            "common.invisible: {} -> {}",
            ca.invisible, cb.invisible
        ));
    }

    normalize_entity_for_diff(doc_a, &mut a);
    normalize_entity_for_diff(doc_b, &mut b);

    if a != b {
        let dbg_a = format!("{a:#?}");
        let dbg_b = format!("{b:#?}");
        let lines_a: Vec<&str> = dbg_a.lines().collect();
        let lines_b: Vec<&str> = dbg_b.lines().collect();
        let max_len = lines_a.len().max(lines_b.len());
        let mut shown = 0usize;
        for idx in 0..max_len {
            let la = lines_a.get(idx).copied().unwrap_or("<missing>").trim();
            let lb = lines_b.get(idx).copied().unwrap_or("<missing>").trim();
            if la != lb {
                if shown < 8 {
                    diffs.push(format!("line {}: {} -> {}", idx + 1, la, lb));
                }
                shown += 1;
            }
        }
        if shown > 8 {
            diffs.push(format!("... and {} more line differences", shown - 8));
        }
    }

    diffs
}
