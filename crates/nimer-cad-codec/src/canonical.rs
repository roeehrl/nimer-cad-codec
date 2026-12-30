//! Canonical Drafting JSON export and geometry mapping.
//!
//! Exports exact curves (lines, arcs, circles, ellipses, NURBS splines, polylines with bulges),
//! annotations (text, mtext, dimensions, leaders, tables), hatches, blocks/inserts, layouts/viewports,
//! 3D solids (raw SAT/SAB payloads), and opaque proxy entities (with bounding boxes and `"foreign"` locks).

use std::collections::{BTreeMap, HashSet};

use acadrust::entities::dimension::Dimension;
use acadrust::entities::hatch::BoundaryEdge;
use acadrust::entities::proxy_graphics::ProxyGraphics;
use acadrust::entities::{Entity, EntityType};
use acadrust::io::dxf::code_page::{encoding_from_code_page, LegacyEncoding};
use acadrust::objects::ObjectType;
use acadrust::types::aci_table::aci_to_rgb;
use acadrust::xdata::XDataValue;
use acadrust::{CadDocument, Color, Vector2, Vector3};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::compact_index::{CompactMemoryStats, EntityKindTag};
use crate::report::{build_owner_sheet_map, format_handle, FileReport};

/// Complete JSON output of `nimer-cad-codec read`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalCodecOutput {
    pub report: FileReport,
    pub format: String,
    pub format_version: String,
    pub code_page: String,
    pub memory_stats: CompactMemoryStats,
    pub document: CanonicalDocumentEnvelope,
}

/// Canonical document envelope for the drafting layer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalDocumentEnvelope {
    pub schema_version: u32,
    pub engine_version: String,
    pub units: String,
    #[serde(default)]
    pub units_explicit: bool,
    #[serde(default)]
    pub header_insunits: i16,
    #[serde(default)]
    pub header_measurement: i16,
    #[serde(default)]
    pub header_lunits: i16,
    #[serde(default)]
    pub insbase: [f64; 3],
    #[serde(default)]
    pub extmin: [f64; 3],
    #[serde(default)]
    pub extmax: [f64; 3],
    #[serde(default)]
    pub ucsorg: [f64; 3],
    pub survey_offset: [f64; 3],
    pub tolerance_m: f64,
    pub layers: Vec<CanonicalLayer>,
    pub blocks: Vec<CanonicalBlockDef>,
    pub layouts: Vec<CanonicalLayout>,
    pub drafting: Vec<CanonicalEntity>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalLayer {
    pub id: String,
    pub handle: String,
    pub name: String,
    pub color_rgba: [u8; 4],
    pub color_aci: Option<u8>,
    pub line_weight_mm: Option<f64>,
    pub linetype: String,
    pub visible: bool,
    pub locked: bool,
    pub frozen: bool,
    pub plottable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalBlockDef {
    pub handle: String,
    pub name: String,
    pub base_point: [f64; 3],
    pub is_anonymous: bool,
    pub is_xref: bool,
    pub xref_path: String,
    pub entity_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalLayout {
    pub handle: String,
    pub name: String,
    pub block_handle: String,
    pub tab_order: i16,
    pub paper_size: String,
    pub paper_width: f64,
    pub paper_height: f64,
    pub plot_scale_numerator: f64,
    pub plot_scale_denominator: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalRef {
    pub file_version: String,
    pub sheet: String,
    pub handles: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalLock {
    pub why: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalEntity {
    pub id: String,
    pub handle: String,
    pub owner_handle: String,
    pub entity_type: String,
    pub sheet: String,
    pub layer_id: String,
    pub layer_name: String,
    pub color: CanonicalColor,
    pub linetype: String,
    pub line_weight_mm: Option<f64>,
    pub invisible: bool,
    pub refs: Vec<CanonicalRef>,
    pub lock: Option<CanonicalLock>,
    pub xdata_apps: Vec<String>,
    pub bbox: Option<[[f64; 3]; 2]>,
    pub geometry: CanonicalGeometry,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_lines: Vec<[[f64; 3]; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_polygons: Vec<Vec<[f64; 3]>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_triangles: Vec<[[f64; 3]; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_texts: Vec<CanonicalProxyText>,
}

/// Decoded text primitive carried inside a proxy-graphics metafile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CanonicalProxyText {
    pub text: String,
    pub position: [f64; 3],
    pub height: f64,
    pub rotation_rad: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum CanonicalColor {
    ByLayer,
    ByBlock,
    None,
    Aci { index: u8, rgba: [u8; 4] },
    Rgb { rgba: [u8; 4] },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PolylineVertex {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub bulge: f64,
    pub start_width: f64,
    pub end_width: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsertAttribute {
    pub handle: String,
    pub tag: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_value: Option<String>,
    pub insert_point: [f64; 3],
    pub height: f64,
    pub rotation_rad: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "edge_kind", rename_all = "snake_case")]
pub enum HatchEdge {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    Arc {
        center: [f64; 2],
        radius: f64,
        start_angle_rad: f64,
        end_angle_rad: f64,
        ccw: bool,
    },
    Ellipse {
        center: [f64; 2],
        major_axis: [f64; 2],
        minor_ratio: f64,
        start_angle_rad: f64,
        end_angle_rad: f64,
        ccw: bool,
    },
    Spline {
        degree: i32,
        knots: Vec<f64>,
        control_points: Vec<[f64; 3]>,
    },
    Polyline {
        closed: bool,
        vertices: Vec<[f64; 3]>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HatchLoop {
    pub flags: u32,
    pub edges: Vec<HatchEdge>,
}

/// Exact curve, annotation, solid, and opaque proxy geometry payloads.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CanonicalGeometry {
    Point {
        location: [f64; 3],
        thickness: f64,
        normal: [f64; 3],
    },
    Line {
        start: [f64; 3],
        end: [f64; 3],
        #[serde(default)]
        thickness: f64,
        #[serde(default = "default_normal")]
        normal: [f64; 3],
    },
    Arc {
        center: [f64; 3],
        radius: f64,
        start_angle_rad: f64,
        end_angle_rad: f64,
        #[serde(default)]
        thickness: f64,
        #[serde(default = "default_normal")]
        normal: [f64; 3],
    },
    Circle {
        center: [f64; 3],
        radius: f64,
        #[serde(default)]
        thickness: f64,
        #[serde(default = "default_normal")]
        normal: [f64; 3],
    },
    Ellipse {
        center: [f64; 3],
        major_axis: [f64; 3],
        minor_axis_ratio: f64,
        start_param: f64,
        end_param: f64,
        #[serde(default = "default_normal")]
        normal: [f64; 3],
    },
    NurbsSpline {
        degree: i32,
        closed: bool,
        rational: bool,
        periodic: bool,
        knots: Vec<f64>,
        control_points: Vec<[f64; 3]>,
        weights: Vec<f64>,
        fit_points: Vec<[f64; 3]>,
    },
    Polyline {
        closed: bool,
        is_3d: bool,
        elevation: f64,
        constant_width: f64,
        vertices: Vec<PolylineVertex>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        normal: Option<[f64; 3]>,
    },
    Text {
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw_value: Option<String>,
        insert_point: [f64; 3],
        alignment_point: Option<[f64; 3]>,
        height: f64,
        rotation_rad: f64,
        width_factor: f64,
        oblique_rad: f64,
        style: String,
        h_align: String,
        v_align: String,
        #[serde(default = "default_normal")]
        normal: [f64; 3],
        #[serde(default)]
        backward: bool,
    },
    MText {
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw_value: Option<String>,
        insert_point: [f64; 3],
        height: f64,
        rectangle_width: f64,
        rotation_rad: f64,
        style: String,
        attachment_point: String,
        drawing_direction: String,
        #[serde(default = "default_normal")]
        normal: [f64; 3],
        #[serde(default)]
        backward: bool,
    },
    Dimension {
        dim_kind: String,
        block_name: String,
        style_name: String,
        text: String,
        actual_measurement: f64,
        definition_point: [f64; 3],
        text_middle_point: [f64; 3],
        first_point: Option<[f64; 3]>,
        second_point: Option<[f64; 3]>,
        rotation_rad: Option<f64>,
        #[serde(default = "default_one")]
        dimlfac: f64,
        #[serde(default = "default_normal")]
        normal: [f64; 3],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        evaluated_p1: Option<[f64; 3]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        evaluated_p2: Option<[f64; 3]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        evaluated_dim_line_point: Option<[f64; 3]>,
    },
    Leader {
        leader_kind: String,
        style_name: String,
        arrow_enabled: bool,
        vertices: Vec<[f64; 3]>,
    },
    Hatch {
        pattern_name: String,
        is_solid: bool,
        is_associative: bool,
        elevation: f64,
        pattern_angle_rad: f64,
        pattern_scale: f64,
        #[serde(default = "default_normal")]
        normal: [f64; 3],
        loops: Vec<HatchLoop>,
    },
    BlockInsert {
        block_name: String,
        insert_point: [f64; 3],
        scale: [f64; 3],
        rotation_rad: f64,
        normal: [f64; 3],
        column_count: u16,
        row_count: u16,
        #[serde(default)]
        column_spacing: f64,
        #[serde(default)]
        row_spacing: f64,
        attributes: Vec<InsertAttribute>,
    },
    Viewport {
        viewport_id: i16,
        center_paper: [f64; 3],
        width_paper: f64,
        height_paper: f64,
        view_center_model: [f64; 3],
        view_target_model: [f64; 3],
        view_direction: [f64; 3],
        view_height_model: f64,
        scale: f64,
        twist_angle_rad: f64,
        is_on: bool,
        is_locked: bool,
        grid_beyond_limits: bool,
        grid_adaptive: bool,
        frozen_layer_handles: Vec<String>,
    },
    Table {
        insert_point: [f64; 3],
        row_count: usize,
        column_count: usize,
        block_name: String,
    },
    Wipeout {
        insertion_point: [f64; 3],
        boundary_vertices: Vec<[f64; 3]>,
    },
    Solid3D {
        body_kind: String,
        acis_encoding: String,
        payload_base64: String,
        byte_len: usize,
        point_of_reference: [f64; 3],
        wireframe_point_present: bool,
        wire_count: usize,
        silhouette_count: usize,
    },
    Mesh {
        vertex_count: usize,
        face_count: usize,
        vertices: Vec<[f64; 3]>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<Vec<usize>>,
    },
    OtherUnderstood {
        dxf_type: String,
    },
    UnknownOpaque {
        dxf_name: String,
        raw_byte_len: usize,
        has_proxy_graphics: bool,
        proxy_bbox: Option<[[f64; 3]; 2]>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        proxy_lines: Vec<[[f64; 3]; 2]>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        proxy_polygons: Vec<Vec<[f64; 3]>>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        proxy_triangles: Vec<[[f64; 3]; 3]>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        proxy_texts: Vec<CanonicalProxyText>,
    },
}

fn default_normal() -> [f64; 3] {
    [0.0, 0.0, 1.0]
}

fn default_one() -> f64 {
    1.0
}

#[inline]
fn v3(v: Vector3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

#[inline]
fn v2(v: Vector2) -> [f64; 2] {
    [v.x, v.y]
}

fn color_to_rgba_and_aci(color: Color) -> ([u8; 4], Option<u8>) {
    match color {
        Color::Index(idx) => {
            let (r, g, b) = aci_to_rgb(idx).unwrap_or((255, 255, 255));
            ([r, g, b, 255], Some(idx))
        }
        Color::Rgb { r, g, b } => ([r, g, b, 255], None),
        _ => ([255, 255, 255, 255], None),
    }
}

fn map_canonical_color(color: Color) -> CanonicalColor {
    match color {
        Color::ByLayer => CanonicalColor::ByLayer,
        Color::ByBlock => CanonicalColor::ByBlock,
        Color::None => CanonicalColor::None,
        Color::Index(index) => {
            let (r, g, b) = aci_to_rgb(index).unwrap_or((255, 255, 255));
            CanonicalColor::Aci {
                index,
                rgba: [r, g, b, 255],
            }
        }
        Color::Rgb { r, g, b } => CanonicalColor::Rgb {
            rgba: [r, g, b, 255],
        },
    }
}

fn map_units(insunits: i16, measurement: i16) -> (&'static str, bool) {
    match insunits {
        1 => ("in", true),
        2 => ("ft", true),
        4 => ("mm", true),
        5 => ("cm", true),
        6 => ("m", true),
        7 => ("km", true),
        14 => ("dm", true),
        _ => {
            if measurement == 0 {
                ("in", false)
            } else {
                ("mm", false)
            }
        }
    }
}

struct StyleFontInfo {
    font_file: String,
    big_font_file: String,
    backward: bool,
}

fn decode_israeli_symbol_name(raw: &str, code_page: &str) -> String {
    if raw.is_empty() || raw.is_ascii() {
        return raw.to_string();
    }
    let from_dos862 = code_page.to_ascii_lowercase().contains("862");
    let ctx = nimer_cad_text::HebrewStyleContext {
        from_dos862,
        ..Default::default()
    };
    let res = nimer_cad_text::normalize_israeli_cad_text(raw, &ctx);
    if !res.logical_text.is_empty() {
        res.logical_text
    } else {
        raw.to_string()
    }
}

fn decode_israeli_entity_text(
    raw: &str,
    style_name: &str,
    generation_flags: u16,
    code_page: &str,
    style_fonts: &BTreeMap<String, StyleFontInfo>,
) -> (String, Option<String>) {
    if raw.is_empty() {
        return (String::new(), None);
    }
    let info = style_fonts.get(&style_name.to_ascii_lowercase());
    let mut font_name: Option<String> = None;
    let mut backward = (generation_flags & 2) != 0;
    if let Some(st) = info {
        backward |= st.backward;
        let shx_font = if nimer_cad_text::is_israeli_7bit_shx_font(&st.font_file) {
            Some(&st.font_file)
        } else if nimer_cad_text::is_israeli_7bit_shx_font(&st.big_font_file) {
            Some(&st.big_font_file)
        } else {
            None
        };
        if let Some(font) = shx_font {
            font_name = Some(font.clone());
            let flags = if backward {
                generation_flags | 2
            } else {
                generation_flags
            };
            if let Some(decoded) = nimer_cad_text::decode_israeli_7bit_shx_text(raw, font, flags) {
                let normalized = nimer_cad_text::normalize_hebrew_label(&decoded);
                if normalized != raw {
                    return (normalized, Some(raw.to_string()));
                }
            }
        } else if !st.font_file.is_empty() {
            font_name = Some(st.font_file.clone());
        }
    }

    let from_dos862 = code_page.to_ascii_lowercase().contains("862");
    let ctx = nimer_cad_text::HebrewStyleContext {
        font_name,
        style_name: (!style_name.is_empty()).then(|| style_name.to_string()),
        backward_flag: backward,
        from_dos862,
    };
    let res = nimer_cad_text::normalize_israeli_cad_text(raw, &ctx);
    if res.logical_text != raw {
        (res.logical_text, Some(raw.to_string()))
    } else {
        (raw.to_string(), None)
    }
}

/// Infer metric drawing units (`"cm"`, `"m"`, `"mm"`) when `$INSUNITS` is unset (`0`)
/// and `$MEASUREMENT != 0`, using building extents, text heights, and door-arc radii.
/// Falls back to `"mm"` when insufficient building-scale evidence is present.
fn infer_unitless_metric_units(doc: &CadDocument) -> &'static str {
    let mut text_heights: Vec<f64> = Vec::new();
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut geom_count = 0usize;
    let mut door_arcs: Vec<f64> = Vec::new();

    for entity in doc.entities() {
        let bb = entity.bounding_box();
        if bb.min.x.is_finite()
            && bb.min.y.is_finite()
            && bb.max.x.is_finite()
            && bb.max.y.is_finite()
        {
            min_x = min_x.min(bb.min.x);
            min_y = min_y.min(bb.min.y);
            max_x = max_x.max(bb.max.x);
            max_y = max_y.max(bb.max.y);
        }
        match entity {
            EntityType::Text(t) if t.height.is_finite() && t.height > 0.0 => {
                text_heights.push(t.height);
            }
            EntityType::MText(m) if m.height.is_finite() && m.height > 0.0 => {
                text_heights.push(m.height);
            }
            EntityType::Arc(a) if a.radius.is_finite() && a.radius > 0.0 => {
                let sweep = (a.end_angle - a.start_angle).rem_euclid(std::f64::consts::TAU);
                if (1.2..=1.95).contains(&sweep) {
                    door_arcs.push(a.radius);
                }
                geom_count += 1;
            }
            EntityType::Line(_)
            | EntityType::LwPolyline(_)
            | EntityType::Polyline2D(_)
            | EntityType::Polyline(_) => {
                geom_count += 1;
            }
            _ => {}
        }
    }

    if geom_count == 0 && text_heights.is_empty() {
        return "mm";
    }
    let span = (max_x - min_x).max(max_y - min_y);
    if !span.is_finite() || span <= 0.0 {
        return "mm";
    }

    let med_text = if !text_heights.is_empty() {
        text_heights.sort_by(|a, b| a.total_cmp(b));
        Some(text_heights[text_heights.len() / 2])
    } else {
        None
    };

    let arc_in_range = |lo: f64, hi: f64| door_arcs.iter().any(|&r| (lo..=hi).contains(&r));

    // Explicit Israeli architectural cm convention: room/building spans 250..20_000,
    // text heights ~8..50 cm, door arcs ~65..115 cm.
    if (250.0..=25_000.0).contains(&span)
        && (med_text.is_some_and(|h| (6.0..=60.0).contains(&h)) || arc_in_range(60.0, 120.0))
    {
        return "cm";
    }
    // Metres: spans 3..250, text heights ~0.08..0.60 m, door arcs ~0.60..1.20 m.
    if (3.0..=300.0).contains(&span)
        && (med_text.is_some_and(|h| (0.06..=0.65).contains(&h)) || arc_in_range(0.60, 1.25))
    {
        return "m";
    }
    // Millimetres: spans 3000..250_000, text heights ~80..600 mm, door arcs ~600..1200 mm.
    if (3_000.0..=300_000.0).contains(&span)
        && (med_text.is_some_and(|h| (60.0..=650.0).contains(&h)) || arc_in_range(600.0, 1_250.0))
    {
        return "mm";
    }
    "mm"
}

/// Deterministic UUID-shaped identifier for a drawing handle (`00000000-0000-4000-8000-<12-hex>`).
fn deterministic_entity_uuid(handle: u64) -> String {
    format!("00000000-0000-4000-8000-{:012x}", handle & 0xFFFF_FFFF_FFFF)
}

/// Export a `CadDocument` into the canonical JSON envelope.
pub fn export_canonical_document(
    doc: &CadDocument,
    file_version_label: &str,
) -> CanonicalDocumentEnvelope {
    export_canonical_document_with_skipped(doc, file_version_label).0
}

/// Export a `CadDocument` into the canonical JSON envelope, also returning the
/// total number of proxy-graphics records skipped across all entities.
pub(crate) fn export_canonical_document_with_skipped(
    doc: &CadDocument,
    file_version_label: &str,
) -> (CanonicalDocumentEnvelope, usize) {
    let (mapped_units, units_explicit) =
        map_units(doc.header.insertion_units, doc.header.measurement);
    let units_str = if !units_explicit && doc.header.measurement != 0 {
        infer_unitless_metric_units(doc)
    } else {
        mapped_units
    };
    let units = units_str.to_string();
    let code_page = doc.header.code_page.as_str();
    let owner_sheets = build_owner_sheet_map(doc);

    let mut style_fonts: BTreeMap<String, StyleFontInfo> = BTreeMap::new();
    for st in doc.text_styles.iter() {
        style_fonts.insert(
            st.name.to_ascii_lowercase(),
            StyleFontInfo {
                font_file: st.font_file.clone(),
                big_font_file: st.big_font_file.clone(),
                backward: st.flags.backward,
            },
        );
    }

    let mut layer_id_by_name: BTreeMap<String, String> = BTreeMap::new();
    let mut layers = Vec::with_capacity(doc.layers.len());
    for (idx, layer) in doc.layers.iter().enumerate() {
        let id = if !layer.handle.is_null() {
            format!("layer-{:X}", layer.handle.value())
        } else {
            format!("layer-{idx}")
        };
        layer_id_by_name.insert(layer.name.clone(), id.clone());
        let (rgba, aci) = color_to_rgba_and_aci(layer.color);
        layers.push(CanonicalLayer {
            id,
            handle: format_handle(layer.handle.value()),
            name: decode_israeli_symbol_name(&layer.name, code_page),
            color_rgba: rgba,
            color_aci: aci,
            line_weight_mm: layer.line_weight.millimeters(),
            linetype: layer.line_type.clone(),
            visible: !layer.flags.off,
            locked: layer.flags.locked,
            frozen: layer.flags.frozen,
            plottable: layer.is_plottable,
        });
    }

    let blocks = doc
        .block_records
        .iter()
        .map(|br| CanonicalBlockDef {
            handle: format_handle(br.handle.value()),
            name: decode_israeli_symbol_name(&br.name, code_page),
            base_point: v3(br.base_point),
            is_anonymous: br.flags.anonymous,
            is_xref: br.flags.is_xref || br.flags.is_xref_overlay,
            xref_path: br.xref_path.clone(),
            entity_count: br.entity_handles.len(),
        })
        .collect();

    let mut layouts: Vec<CanonicalLayout> = doc
        .objects
        .values()
        .filter_map(|obj| match obj {
            ObjectType::Layout(l) => Some(CanonicalLayout {
                handle: format_handle(l.handle.value()),
                name: decode_israeli_symbol_name(&l.name, code_page),
                block_handle: format_handle(l.block_record.value()),
                tab_order: l.tab_order,
                paper_size: l.paper_size.clone(),
                paper_width: l.paper_width,
                paper_height: l.paper_height,
                plot_scale_numerator: l.plot_scale_numerator,
                plot_scale_denominator: l.plot_scale_denominator,
            }),
            _ => None,
        })
        .collect();
    layouts.sort_by_key(|l| (l.tab_order, l.name.clone()));

    let encoding: LegacyEncoding = encoding_from_code_page(&doc.header.code_page)
        .or_else(|| encoding_from_code_page("ANSI_1252"))
        .expect("ANSI_1252 encoding is built in");

    // Pre-index entities owned by anonymous `*D` dimension blocks for O(1) lookup.
    let mut dim_block_handles: BTreeMap<String, u64> = BTreeMap::new();
    let mut dim_block_owner_set: HashSet<u64> = HashSet::new();
    for br in doc.block_records.iter() {
        if br.name.starts_with("*D") || br.name.starts_with("*d") {
            let h = br.handle.value();
            dim_block_handles.insert(br.name.clone(), h);
            dim_block_owner_set.insert(h);
        }
    }
    let mut dim_block_entities: BTreeMap<u64, Vec<&EntityType>> = BTreeMap::new();
    if !dim_block_owner_set.is_empty() {
        for entity in doc.entities() {
            let owner = entity.common().owner_handle.value();
            if dim_block_owner_set.contains(&owner) {
                dim_block_entities.entry(owner).or_default().push(entity);
            }
        }
    }

    let mut drafting = Vec::with_capacity(doc.entity_count());
    let mut skipped_proxy_records = 0usize;
    for entity in doc.entities() {
        let common = entity.common();
        let handle_val = common.handle.value();
        let handle_hex = format_handle(handle_val);
        let sheet = owner_sheets
            .get(&common.owner_handle.value())
            .cloned()
            .unwrap_or_else(|| "Orphan".to_string());
        let layer_id = layer_id_by_name
            .get(&common.layer)
            .cloned()
            .unwrap_or_else(|| format!("layer-{}", common.layer));
        let linetype = if common.linetype.is_empty() {
            "ByLayer".to_string()
        } else {
            common.linetype.clone()
        };
        let bb = entity.bounding_box();
        let bbox = (bb.min.x.is_finite()
            && bb.min.y.is_finite()
            && bb.min.z.is_finite()
            && bb.max.x.is_finite()
            && bb.max.y.is_finite()
            && bb.max.z.is_finite())
        .then(|| [v3(bb.min), v3(bb.max)]);
        let xdata_apps: Vec<String> = common
            .extended_data
            .records()
            .iter()
            .map(|r| r.application_name.clone())
            .collect();

        let is_opaque = matches!(entity, EntityType::Unknown(_) | EntityType::Extended(_));
        let lock = is_opaque.then(|| CanonicalLock {
            why: "foreign".to_string(),
            source: "import".to_string(),
        });

        let proxy_bytes = entity.proxy_graphics_bytes();
        let extracted_proxy = proxy_bytes
            .as_deref()
            .map(|bytes| ProxyGraphics::extract_geometry(bytes, encoding));
        if let Some(pg) = extracted_proxy.as_ref() {
            skipped_proxy_records = skipped_proxy_records.saturating_add(pg.skipped_records);
        }

        let geometry = map_entity_geometry(
            entity,
            bbox,
            doc,
            &dim_block_handles,
            &dim_block_entities,
            &style_fonts,
            extracted_proxy.as_ref(),
        );
        let (proxy_lines, proxy_polygons, proxy_triangles, proxy_texts) =
            if matches!(geometry, CanonicalGeometry::UnknownOpaque { .. }) {
                (Vec::new(), Vec::new(), Vec::new(), Vec::new())
            } else if let Some(pg) = extracted_proxy {
                let parts = split_proxy_geometry(Some(&pg), code_page);
                (parts.lines, parts.polygons, parts.triangles, parts.texts)
            } else {
                (Vec::new(), Vec::new(), Vec::new(), Vec::new())
            };
        let entity_type = match entity {
            EntityType::Unknown(u) if !u.dxf_name.is_empty() => u.dxf_name.clone(),
            EntityType::Extended(e) if !e.class_name().is_empty() => e.class_name().to_string(),
            other => EntityKindTag::from_entity(other).as_str().to_string(),
        };

        drafting.push(CanonicalEntity {
            id: deterministic_entity_uuid(handle_val),
            handle: handle_hex.clone(),
            owner_handle: format_handle(common.owner_handle.value()),
            entity_type,
            sheet: sheet.clone(),
            layer_id,
            layer_name: decode_israeli_symbol_name(&common.layer, code_page),
            color: map_canonical_color(common.color),
            linetype,
            line_weight_mm: common.line_weight.millimeters(),
            invisible: common.invisible,
            refs: vec![CanonicalRef {
                file_version: file_version_label.to_string(),
                sheet,
                handles: vec![handle_hex],
            }],
            lock,
            xdata_apps,
            bbox,
            geometry,
            proxy_lines,
            proxy_polygons,
            proxy_triangles,
            proxy_texts,
        });
    }

    (
        CanonicalDocumentEnvelope {
            schema_version: 1,
            engine_version: env!("CARGO_PKG_VERSION").to_string(),
            units,
            units_explicit,
            header_insunits: doc.header.insertion_units,
            header_measurement: doc.header.measurement,
            header_lunits: doc.header.linear_unit_format,
            insbase: v3(doc.header.model_space_insertion_base),
            extmin: v3(doc.header.model_space_extents_min),
            extmax: v3(doc.header.model_space_extents_max),
            ucsorg: v3(doc.header.model_space_ucs_origin),
            survey_offset: [0.0, 0.0, 0.0],
            tolerance_m: 0.001,
            layers,
            blocks,
            layouts,
            drafting,
        },
        skipped_proxy_records,
    )
}

fn map_entity_geometry(
    entity: &EntityType,
    bbox: Option<[[f64; 3]; 2]>,
    doc: &CadDocument,
    dim_block_handles: &BTreeMap<String, u64>,
    dim_block_entities: &BTreeMap<u64, Vec<&EntityType>>,
    style_fonts: &BTreeMap<String, StyleFontInfo>,
    extracted_proxy: Option<&acadrust::entities::proxy_graphics::ExtractedProxyGraphics>,
) -> CanonicalGeometry {
    let code_page = doc.header.code_page.as_str();
    match entity {
        EntityType::Point(p) => CanonicalGeometry::Point {
            location: v3(p.location),
            thickness: p.thickness,
            normal: v3(p.normal),
        },
        EntityType::Line(l) => CanonicalGeometry::Line {
            start: v3(l.start),
            end: v3(l.end),
            thickness: l.thickness,
            normal: v3(l.normal),
        },
        EntityType::Arc(a) => CanonicalGeometry::Arc {
            center: v3(a.center),
            radius: a.radius,
            start_angle_rad: a.start_angle,
            end_angle_rad: a.end_angle,
            thickness: a.thickness,
            normal: v3(a.normal),
        },
        EntityType::Circle(c) => CanonicalGeometry::Circle {
            center: v3(c.center),
            radius: c.radius,
            thickness: c.thickness,
            normal: v3(c.normal),
        },
        EntityType::Ellipse(e) => CanonicalGeometry::Ellipse {
            center: v3(e.center),
            major_axis: v3(e.major_axis),
            minor_axis_ratio: e.minor_axis_ratio,
            start_param: e.start_parameter,
            end_param: e.end_parameter,
            normal: v3(e.normal),
        },
        EntityType::Spline(s) => CanonicalGeometry::NurbsSpline {
            degree: s.degree,
            closed: s.flags.closed,
            rational: s.flags.rational,
            periodic: s.flags.periodic,
            knots: s.knots.clone(),
            control_points: s.control_points.iter().copied().map(v3).collect(),
            weights: s.weights.clone(),
            fit_points: s.fit_points.iter().copied().map(v3).collect(),
        },
        EntityType::LwPolyline(p) => CanonicalGeometry::Polyline {
            closed: p.is_closed,
            is_3d: false,
            elevation: p.elevation,
            constant_width: p.constant_width,
            vertices: p
                .vertices
                .iter()
                .map(|vx| PolylineVertex {
                    x: vx.location.x,
                    y: vx.location.y,
                    z: p.elevation,
                    bulge: vx.bulge,
                    start_width: vx.start_width,
                    end_width: vx.end_width,
                })
                .collect(),
            normal: Some(v3(p.normal)),
        },
        EntityType::Polyline2D(p) => CanonicalGeometry::Polyline {
            closed: p.is_closed(),
            is_3d: false,
            elevation: p.elevation,
            constant_width: p.start_width,
            vertices: p
                .vertices
                .iter()
                .map(|vx| PolylineVertex {
                    x: vx.location.x,
                    y: vx.location.y,
                    z: vx.location.z,
                    bulge: vx.bulge,
                    start_width: vx.start_width,
                    end_width: vx.end_width,
                })
                .collect(),
            normal: Some(v3(p.normal)),
        },
        EntityType::Polyline3D(p) => CanonicalGeometry::Polyline {
            closed: p.flags.closed,
            is_3d: true,
            elevation: p.elevation,
            constant_width: 0.0,
            vertices: p
                .vertices
                .iter()
                .map(|vx| PolylineVertex {
                    x: vx.position.x,
                    y: vx.position.y,
                    z: vx.position.z,
                    bulge: 0.0,
                    start_width: 0.0,
                    end_width: 0.0,
                })
                .collect(),
            normal: None,
        },
        EntityType::Polyline(p) => CanonicalGeometry::Polyline {
            closed: p.is_closed(),
            is_3d: p.flags.is_3d(),
            elevation: 0.0,
            constant_width: 0.0,
            vertices: p
                .vertices
                .iter()
                .map(|vx| PolylineVertex {
                    x: vx.location.x,
                    y: vx.location.y,
                    z: vx.location.z,
                    bulge: 0.0,
                    start_width: 0.0,
                    end_width: 0.0,
                })
                .collect(),
            normal: None,
        },
        EntityType::Text(t) => {
            let (value, raw_value) = decode_israeli_entity_text(
                &t.value,
                &t.style,
                u16::from_ne_bytes(t.generation_flags.to_ne_bytes()),
                code_page,
                style_fonts,
            );
            CanonicalGeometry::Text {
                value,
                raw_value,
                insert_point: v3(t.insertion_point),
                alignment_point: t.alignment_point.map(v3),
                height: t.height,
                rotation_rad: t.rotation,
                width_factor: t.width_factor,
                oblique_rad: t.oblique_angle,
                style: t.style.clone(),
                h_align: format!("{:?}", t.horizontal_alignment),
                v_align: format!("{:?}", t.vertical_alignment),
                normal: v3(t.normal),
                backward: (t.generation_flags & 2) != 0,
            }
        }
        EntityType::MText(m) => {
            let (value, raw_value) =
                decode_israeli_entity_text(&m.value, &m.style, 0, code_page, style_fonts);
            CanonicalGeometry::MText {
                value,
                raw_value,
                insert_point: v3(m.insertion_point),
                height: m.height,
                rectangle_width: m.rectangle_width,
                rotation_rad: m.rotation,
                style: m.style.clone(),
                attachment_point: format!("{:?}", m.attachment_point),
                drawing_direction: format!("{:?}", m.drawing_direction),
                normal: v3(m.normal),
                backward: false,
            }
        }
        EntityType::Dimension(d) => {
            let base = d.base();
            let (dim_kind, first_point, second_point, rotation_rad) = match d.as_ref() {
                Dimension::Aligned(al) => (
                    "aligned",
                    Some(v3(al.first_point)),
                    Some(v3(al.second_point)),
                    None,
                ),
                Dimension::Linear(ln) => (
                    "linear",
                    Some(v3(ln.first_point)),
                    Some(v3(ln.second_point)),
                    Some(ln.rotation),
                ),
                Dimension::Radius(rd) => ("radius", Some(v3(rd.angle_vertex)), None, None),
                Dimension::Diameter(dm) => ("diameter", Some(v3(dm.angle_vertex)), None, None),
                Dimension::Angular2Ln(a2) => (
                    "angular_2line",
                    Some(v3(a2.first_point)),
                    Some(v3(a2.second_point)),
                    None,
                ),
                Dimension::Angular3Pt(a3) => (
                    "angular_3point",
                    Some(v3(a3.first_point)),
                    Some(v3(a3.second_point)),
                    None,
                ),
                Dimension::Ordinate(or) => (
                    "ordinate",
                    Some(v3(or.feature_location)),
                    Some(v3(or.leader_endpoint)),
                    None,
                ),
                Dimension::Arc(ar) => (
                    "arc_length",
                    Some(v3(ar.first_extension_point)),
                    Some(v3(ar.second_extension_point)),
                    None,
                ),
                Dimension::LargeRadial(lr) => (
                    "jogged_radial",
                    Some(v3(lr.chord_point)),
                    Some(v3(lr.override_center)),
                    None,
                ),
            };
            let dimlfac =
                resolve_effective_dimlfac(&base.common.extended_data, &base.style_name, doc);
            let is_zero = |p: Option<[f64; 3]>| {
                p.is_none_or(|v| v[0].abs() < 1e-12 && v[1].abs() < 1e-12 && v[2].abs() < 1e-12)
            };
            let eval = if is_zero(first_point) || is_zero(second_point) {
                if let Some(&block_h) = dim_block_handles.get(&base.block_name) {
                    if let Some(ents) = dim_block_entities.get(&block_h) {
                        extract_dim_block_endpoints(
                            ents,
                            base.definition_point,
                            base.insertion_point,
                            base.insertion_rotation,
                        )
                    } else {
                        EvaluatedDimEndpoints::default()
                    }
                } else {
                    EvaluatedDimEndpoints::default()
                }
            } else {
                EvaluatedDimEndpoints::default()
            };
            CanonicalGeometry::Dimension {
                dim_kind: dim_kind.to_string(),
                block_name: base.block_name.clone(),
                style_name: base.style_name.clone(),
                text: decode_israeli_symbol_name(&base.text, code_page),
                actual_measurement: base.actual_measurement,
                definition_point: v3(base.definition_point),
                text_middle_point: v3(base.text_middle_point),
                first_point,
                second_point,
                rotation_rad,
                dimlfac,
                normal: v3(base.normal),
                evaluated_p1: eval.p1,
                evaluated_p2: eval.p2,
                evaluated_dim_line_point: eval.dim_line_point,
            }
        }
        EntityType::Leader(l) => CanonicalGeometry::Leader {
            leader_kind: "leader".to_string(),
            style_name: l.dimension_style.clone(),
            arrow_enabled: l.arrow_enabled,
            vertices: l.vertices.iter().copied().map(v3).collect(),
        },
        EntityType::MultiLeader(ml) => CanonicalGeometry::Leader {
            leader_kind: "multileader".to_string(),
            style_name: String::new(),
            arrow_enabled: true,
            vertices: ml
                .context
                .leader_roots
                .iter()
                .flat_map(|r| r.lines.iter())
                .flat_map(|ln| ln.points.iter().copied().map(v3))
                .collect(),
        },
        EntityType::Hatch(h) => CanonicalGeometry::Hatch {
            pattern_name: h.pattern.name.clone(),
            is_solid: h.is_solid,
            is_associative: h.is_associative,
            elevation: h.elevation,
            pattern_angle_rad: h.pattern_angle,
            pattern_scale: h.pattern_scale,
            normal: v3(h.normal),
            loops: h
                .paths
                .iter()
                .map(|path| HatchLoop {
                    flags: path.flags.bits(),
                    edges: path
                        .edges
                        .iter()
                        .map(|edge| match edge {
                            BoundaryEdge::Line(le) => HatchEdge::Line {
                                start: v2(le.start),
                                end: v2(le.end),
                            },
                            BoundaryEdge::CircularArc(ca) => HatchEdge::Arc {
                                center: v2(ca.center),
                                radius: ca.radius,
                                start_angle_rad: ca.start_angle,
                                end_angle_rad: ca.end_angle,
                                ccw: ca.counter_clockwise,
                            },
                            BoundaryEdge::EllipticArc(ea) => HatchEdge::Ellipse {
                                center: v2(ea.center),
                                major_axis: v2(ea.major_axis_endpoint),
                                minor_ratio: ea.minor_axis_ratio,
                                start_angle_rad: ea.start_angle,
                                end_angle_rad: ea.end_angle,
                                ccw: ea.counter_clockwise,
                            },
                            BoundaryEdge::Spline(se) => HatchEdge::Spline {
                                degree: se.degree,
                                knots: se.knots.clone(),
                                control_points: se.control_points.iter().copied().map(v3).collect(),
                            },
                            BoundaryEdge::Polyline(pe) => HatchEdge::Polyline {
                                closed: pe.is_closed,
                                vertices: pe.vertices.iter().copied().map(v3).collect(),
                            },
                        })
                        .collect(),
                })
                .collect(),
        },
        EntityType::Insert(ins) => CanonicalGeometry::BlockInsert {
            block_name: ins.block_name.clone(),
            insert_point: v3(ins.insert_point),
            scale: [ins.x_scale(), ins.y_scale(), ins.z_scale()],
            rotation_rad: ins.rotation,
            normal: v3(ins.normal),
            column_count: ins.column_count,
            row_count: ins.row_count,
            column_spacing: ins.column_spacing,
            row_spacing: ins.row_spacing,
            attributes: ins
                .attributes
                .iter()
                .map(|a| {
                    let flags = u16::from_ne_bytes(a.text_generation_flags.to_ne_bytes());
                    let (value, raw_value) = decode_israeli_entity_text(
                        &a.value,
                        &a.text_style,
                        flags,
                        code_page,
                        style_fonts,
                    );
                    InsertAttribute {
                        handle: format_handle(a.common.handle.value()),
                        tag: decode_israeli_symbol_name(&a.tag, code_page),
                        value,
                        raw_value,
                        insert_point: v3(a.insertion_point),
                        height: a.height,
                        rotation_rad: a.rotation,
                    }
                })
                .collect(),
        },
        EntityType::Viewport(vp) => CanonicalGeometry::Viewport {
            viewport_id: vp.id,
            center_paper: v3(vp.center),
            width_paper: vp.width,
            height_paper: vp.height,
            view_center_model: v3(vp.view_center),
            view_target_model: v3(vp.view_target),
            view_direction: v3(vp.view_direction),
            view_height_model: vp.view_height,
            scale: vp.scale(),
            twist_angle_rad: vp.twist_angle,
            is_on: vp.is_on(),
            is_locked: vp.is_locked(),
            grid_beyond_limits: vp.grid_flags.beyond_limits,
            grid_adaptive: vp.grid_flags.adaptive,
            frozen_layer_handles: vp
                .frozen_layers
                .iter()
                .map(|h| format_handle(h.value()))
                .collect(),
        },
        EntityType::Table(tbl) => CanonicalGeometry::Table {
            insert_point: v3(tbl.insertion_point),
            row_count: tbl.rows.len(),
            column_count: tbl.columns.len(),
            block_name: tbl.block_name.clone(),
        },
        EntityType::Wipeout(wp) => CanonicalGeometry::Wipeout {
            insertion_point: v3(wp.insertion_point),
            boundary_vertices: wp.world_boundary_vertices().into_iter().map(v3).collect(),
        },
        EntityType::Solid3D(s) => export_acis_geometry(
            "3dsolid",
            &s.acis_data,
            s.point_of_reference,
            s.wires.len(),
            s.silhouettes.len(),
        ),
        EntityType::Region(r) => export_acis_geometry(
            "region",
            &r.acis_data,
            r.point_of_reference,
            r.wires.len(),
            r.silhouettes.len(),
        ),
        EntityType::Body(b) => export_acis_geometry(
            "body",
            &b.acis_data,
            b.point_of_reference,
            b.wires.len(),
            b.silhouettes.len(),
        ),
        EntityType::Surface(sf) => export_acis_geometry(
            "surface",
            &sf.acis_data,
            sf.point_of_reference,
            sf.wires.len(),
            sf.silhouettes.len(),
        ),
        EntityType::Mesh(m) => CanonicalGeometry::Mesh {
            vertex_count: m.vertices.len(),
            face_count: m.faces.len(),
            vertices: m.vertices.iter().copied().map(v3).collect(),
            faces: m.faces.iter().map(|f| f.vertices.clone()).collect(),
        },
        EntityType::Unknown(u) => {
            let parts = split_proxy_geometry(extracted_proxy, code_page);
            CanonicalGeometry::UnknownOpaque {
                dxf_name: if u.dxf_name.is_empty() {
                    "ACAD_PROXY_ENTITY".to_string()
                } else {
                    u.dxf_name.clone()
                },
                raw_byte_len: u.raw_dwg_data.as_ref().map_or(0, Vec::len),
                has_proxy_graphics: u.common.graphic_data.is_some(),
                proxy_bbox: bbox,
                proxy_lines: parts.lines,
                proxy_polygons: parts.polygons,
                proxy_triangles: parts.triangles,
                proxy_texts: parts.texts,
            }
        }
        EntityType::Extended(ext) => {
            let parts = split_proxy_geometry(extracted_proxy, code_page);
            CanonicalGeometry::UnknownOpaque {
                dxf_name: {
                    let n = ext.class_name();
                    if n.is_empty() {
                        "ACAD_PROXY_ENTITY".to_string()
                    } else {
                        n.to_string()
                    }
                },
                raw_byte_len: ext.common.raw_record.as_ref().map_or(0, |r| r.data.len()),
                has_proxy_graphics: ext.common.graphic_data.is_some(),
                proxy_bbox: bbox,
                proxy_lines: parts.lines,
                proxy_polygons: parts.polygons,
                proxy_triangles: parts.triangles,
                proxy_texts: parts.texts,
            }
        }
        other => CanonicalGeometry::OtherUnderstood {
            dxf_type: EntityKindTag::from_entity(other).as_str().to_string(),
        },
    }
}

fn export_acis_geometry(
    body_kind: &str,
    acis: &acadrust::entities::solid3d::AcisData,
    point_of_reference: Vector3,
    wire_count: usize,
    silhouette_count: usize,
) -> CanonicalGeometry {
    let (acis_encoding, raw_bytes) = if acis.is_binary && !acis.sab_data.is_empty() {
        ("sab".to_string(), acis.sab_data.as_slice())
    } else {
        ("sat".to_string(), acis.sat_data.as_bytes())
    };
    CanonicalGeometry::Solid3D {
        body_kind: body_kind.to_string(),
        acis_encoding,
        payload_base64: BASE64.encode(raw_bytes),
        byte_len: raw_bytes.len(),
        point_of_reference: v3(point_of_reference),
        wireframe_point_present: acis.wireframe_point_present,
        wire_count,
        silhouette_count,
    }
}

#[derive(Default)]
struct ProxyGeometryParts {
    lines: Vec<[[f64; 3]; 2]>,
    polygons: Vec<Vec<[f64; 3]>>,
    triangles: Vec<[[f64; 3]; 3]>,
    texts: Vec<CanonicalProxyText>,
}

fn split_proxy_geometry(
    pg: Option<&acadrust::entities::proxy_graphics::ExtractedProxyGraphics>,
    code_page: &str,
) -> ProxyGeometryParts {
    match pg {
        Some(extracted) => ProxyGeometryParts {
            lines: extracted.lines.clone(),
            polygons: extracted.polygons.clone(),
            triangles: extracted.triangles.clone(),
            texts: extracted
                .texts
                .iter()
                .map(|t| CanonicalProxyText {
                    text: decode_israeli_symbol_name(&t.text, code_page),
                    position: t.position,
                    height: t.height,
                    rotation_rad: t.rotation_rad,
                })
                .collect(),
        },
        None => ProxyGeometryParts::default(),
    }
}

/// Resolve effective `dimlfac`:
/// 1. Entity XDATA `ACAD` `DSTYLE` override code `144`
/// 2. `doc.dim_styles` entry `dimlfac`
/// 3. `doc.header.dim_linear_scale`
/// 4. Default `1.0`
fn resolve_effective_dimlfac(
    xdata: &acadrust::xdata::ExtendedData,
    style_name: &str,
    doc: &CadDocument,
) -> f64 {
    if let Some(record) = xdata.get_record("ACAD") {
        if let Some(start) = record
            .values
            .iter()
            .position(|v| matches!(v, XDataValue::String(s) if s.eq_ignore_ascii_case("DSTYLE")))
        {
            let mut values = record.values[start + 1..].iter();
            if matches!(values.next(), Some(XDataValue::ControlString(s)) if s == "{") {
                while let Some(code) = values.next() {
                    let code = match code {
                        XDataValue::ControlString(s) if s == "}" => break,
                        XDataValue::Integer16(c) => *c,
                        _ => continue,
                    };
                    let Some(val) = values.next() else {
                        break;
                    };
                    if code == 144 {
                        if let XDataValue::Real(v)
                        | XDataValue::Distance(v)
                        | XDataValue::ScaleFactor(v) = val
                        {
                            if v.is_finite() && *v != 0.0 {
                                return *v;
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(style) = doc.dim_styles.get(style_name) {
        if style.dimlfac.is_finite() && style.dimlfac != 0.0 {
            return style.dimlfac;
        }
    }
    let header_val = doc.header.dim_linear_scale;
    if header_val.is_finite() && header_val != 0.0 {
        return header_val;
    }
    1.0
}

#[derive(Default)]
struct EvaluatedDimEndpoints {
    p1: Option<[f64; 3]>,
    p2: Option<[f64; 3]>,
    dim_line_point: Option<[f64; 3]>,
}

/// Extract evaluated witness endpoints (`p1`, `p2`) and dimension baseline midpoint
/// from an anonymous `*D` dimension block's `Line` and `Point` entities.
fn extract_dim_block_endpoints(
    entities: &[&EntityType],
    definition_point: Vector3,
    insertion_point: Vector3,
    insertion_rotation: f64,
) -> EvaluatedDimEndpoints {
    let has_rot = insertion_rotation.is_finite() && insertion_rotation.abs() > 1e-12;
    let (sin_r, cos_r) = if has_rot {
        insertion_rotation.sin_cos()
    } else {
        (0.0, 1.0)
    };
    let xform = |p: Vector3| -> Vector3 {
        let rx = if has_rot {
            p.x * cos_r - p.y * sin_r
        } else {
            p.x
        };
        let ry = if has_rot {
            p.x * sin_r + p.y * cos_r
        } else {
            p.y
        };
        Vector3::new(
            rx + insertion_point.x,
            ry + insertion_point.y,
            p.z + insertion_point.z,
        )
    };

    let mut lines: Vec<(Vector3, Vector3)> = Vec::new();
    let mut def_points: Vec<Vector3> = Vec::new();
    let mut other_points: Vec<Vector3> = Vec::new();

    for e in entities {
        match e {
            EntityType::Line(ln) => {
                let s = xform(ln.start);
                let end = xform(ln.end);
                let d = end - s;
                let len = (d.x * d.x + d.y * d.y + d.z * d.z).sqrt();
                if len.is_finite() && len > 1e-9 {
                    lines.push((s, end));
                }
            }
            EntityType::Point(pt) => {
                let loc = xform(pt.location);
                if pt.common.layer.eq_ignore_ascii_case("defpoints") {
                    def_points.push(loc);
                } else {
                    other_points.push(loc);
                }
            }
            _ => {}
        }
    }

    let pts = if !def_points.is_empty() {
        def_points
    } else {
        other_points
    };

    if lines.is_empty() {
        return EvaluatedDimEndpoints {
            p1: pts.first().copied().map(v3),
            p2: pts.get(1).copied().map(v3),
            dim_line_point: None,
        };
    }

    if lines.len() == 1 {
        let (s, e) = lines[0];
        let mid = [(s.x + e.x) * 0.5, (s.y + e.y) * 0.5, (s.z + e.z) * 0.5];
        return EvaluatedDimEndpoints {
            p1: pts.first().copied().map(v3).or(Some(v3(s))),
            p2: pts.get(1).copied().map(v3).or(Some(v3(e))),
            dim_line_point: Some(mid),
        };
    }

    let vlen = |v: Vector3| (v.x * v.x + v.y * v.y + v.z * v.z).sqrt();
    let vdot = |a: Vector3, b: Vector3| a.x * b.x + a.y * b.y + a.z * b.z;
    let vcross = |a: Vector3, b: Vector3| {
        Vector3::new(
            a.y * b.z - a.z * b.y,
            a.z * b.x - a.x * b.z,
            a.x * b.y - a.y * b.x,
        )
    };
    let line_dist = |p: Vector3, a: Vector3, dir: Vector3| vlen(vcross(p - a, dir));

    // Find the line closest to `definition_point` to identify the dimension baseline.
    let mut best_idx = 0usize;
    let mut best_score = f64::INFINITY;
    for (i, &(s, e)) in lines.iter().enumerate() {
        let d = e - s;
        let l = vlen(d);
        if l <= 1e-9 {
            continue;
        }
        let u = Vector3::new(d.x / l, d.y / l, d.z / l);
        let dist = line_dist(definition_point, s, u);
        // Prefer closer line; break ties by longer segment.
        let score = dist - l * 1e-9;
        if score < best_score {
            best_score = score;
            best_idx = i;
        }
    }

    let (base_s, base_e) = lines[best_idx];
    let base_d = base_e - base_s;
    let base_len = vlen(base_d);
    let u = Vector3::new(
        base_d.x / base_len,
        base_d.y / base_len,
        base_d.z / base_len,
    );

    // Collect all segments collinear with the dimension line (handles split dim lines around text).
    let mut t_min = f64::INFINITY;
    let mut t_max = f64::NEG_INFINITY;
    let mut ext_candidates: Vec<(f64, Vector3)> = Vec::new();
    let tol = 1e-3 + base_len * 1e-4;

    for &(s, e) in &lines {
        let d = e - s;
        let l = vlen(d);
        if l <= 1e-9 {
            continue;
        }
        let dir = Vector3::new(d.x / l, d.y / l, d.z / l);
        let align = vdot(dir, u).abs();
        let ds = line_dist(s, base_s, u);
        let de = line_dist(e, base_s, u);
        if align > 0.99 && ds <= tol && de <= tol {
            let ts = vdot(s - base_s, u);
            let te = vdot(e - base_s, u);
            t_min = t_min.min(ts).min(te);
            t_max = t_max.max(ts).max(te);
        } else if align <= 0.25 {
            // Extension line (roughly perpendicular to dimension line; excludes 45-degree ticks):
            // take the endpoint farther from the dimension baseline.
            let far = if ds >= de { s } else { e };
            let t = vdot(far - base_s, u);
            ext_candidates.push((t, far));
        }
    }

    let dim_mid = if t_min.is_finite() && t_max.is_finite() {
        let tm = (t_min + t_max) * 0.5;
        Some([
            base_s.x + u.x * tm,
            base_s.y + u.y * tm,
            base_s.z + u.z * tm,
        ])
    } else {
        Some([
            (base_s.x + base_e.x) * 0.5,
            (base_s.y + base_e.y) * 0.5,
            (base_s.z + base_e.z) * 0.5,
        ])
    };

    ext_candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut p1 = ext_candidates.first().map(|(_, p)| v3(*p));
    let mut p2 = (ext_candidates.len() >= 2)
        .then(|| ext_candidates.last().map(|(_, p)| v3(*p)))
        .flatten();

    if p1.is_none() || p2.is_none() {
        let non_def: Vec<Vector3> = pts
            .iter()
            .copied()
            .filter(|p| {
                let dp = *p - definition_point;
                vlen(dp) > 1e-6
            })
            .collect();
        if p1.is_none() {
            p1 = non_def.first().copied().map(v3);
        }
        if p2.is_none() {
            p2 = non_def.get(1).copied().map(v3);
        }
    }

    EvaluatedDimEndpoints {
        p1,
        p2,
        dim_line_point: dim_mid,
    }
}
