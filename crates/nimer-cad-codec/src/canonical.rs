//! Canonical Drafting JSON export and geometry mapping (`ENGINE_SPEC.md` §§3.1–3.2).
//!
//! Exports exact curves (lines, arcs, circles, ellipses, NURBS splines, polylines with bulges),
//! annotations (text, mtext, dimensions, leaders, tables), hatches, blocks/inserts, layouts/viewports,
//! 3D solids (raw SAT/SAB payloads), and opaque proxy entities (with bounding boxes and `"foreign"` locks).

use std::collections::BTreeMap;

use acadrust::entities::dimension::Dimension;
use acadrust::entities::hatch::BoundaryEdge;
use acadrust::entities::{Entity, EntityType};
use acadrust::objects::ObjectType;
use acadrust::types::aci_table::aci_to_rgb;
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

/// Canonical document envelope matching `ENGINE_SPEC.md` §3.2 for the drafting layer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CanonicalDocumentEnvelope {
    pub schema_version: u32,
    pub engine_version: String,
    pub units: String,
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
        insert_point: [f64; 3],
        alignment_point: Option<[f64; 3]>,
        height: f64,
        rotation_rad: f64,
        width_factor: f64,
        oblique_rad: f64,
        style: String,
        h_align: String,
        v_align: String,
    },
    MText {
        value: String,
        insert_point: [f64; 3],
        height: f64,
        rectangle_width: f64,
        rotation_rad: f64,
        style: String,
        attachment_point: String,
        drawing_direction: String,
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
    },
    OtherUnderstood {
        dxf_type: String,
    },
    UnknownOpaque {
        dxf_name: String,
        raw_byte_len: usize,
        has_proxy_graphics: bool,
        proxy_bbox: Option<[[f64; 3]; 2]>,
    },
}

fn default_normal() -> [f64; 3] {
    [0.0, 0.0, 1.0]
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

fn map_units(insunits: i16, measurement: i16) -> &'static str {
    match insunits {
        1 => "in",
        2 => "ft",
        4 => "mm",
        5 => "cm",
        6 => "m",
        _ => {
            if measurement == 0 {
                "in"
            } else {
                "mm"
            }
        }
    }
}

/// Deterministic UUID-shaped identifier for a drawing handle (`00000000-0000-4000-8000-<12-hex>`).
fn deterministic_entity_uuid(handle: u64) -> String {
    format!("00000000-0000-4000-8000-{:012x}", handle & 0xFFFF_FFFF_FFFF)
}

/// Export a `CadDocument` into the canonical JSON envelope (`ENGINE_SPEC.md` §3.2).
pub fn export_canonical_document(
    doc: &CadDocument,
    file_version_label: &str,
) -> CanonicalDocumentEnvelope {
    let units = map_units(doc.header.insertion_units, doc.header.measurement).to_string();
    let owner_sheets = build_owner_sheet_map(doc);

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
            name: layer.name.clone(),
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
            name: br.name.clone(),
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
                name: l.name.clone(),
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

    let mut drafting = Vec::with_capacity(doc.entity_count());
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

        let geometry = map_entity_geometry(entity, bbox);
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
            layer_name: common.layer.clone(),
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
        });
    }

    CanonicalDocumentEnvelope {
        schema_version: 1,
        engine_version: env!("CARGO_PKG_VERSION").to_string(),
        units,
        survey_offset: [0.0, 0.0, 0.0],
        tolerance_m: 0.001,
        layers,
        blocks,
        layouts,
        drafting,
    }
}

fn map_entity_geometry(entity: &EntityType, bbox: Option<[[f64; 3]; 2]>) -> CanonicalGeometry {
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
        EntityType::Text(t) => CanonicalGeometry::Text {
            value: t.value.clone(),
            insert_point: v3(t.insertion_point),
            alignment_point: t.alignment_point.map(v3),
            height: t.height,
            rotation_rad: t.rotation,
            width_factor: t.width_factor,
            oblique_rad: t.oblique_angle,
            style: t.style.clone(),
            h_align: format!("{:?}", t.horizontal_alignment),
            v_align: format!("{:?}", t.vertical_alignment),
        },
        EntityType::MText(m) => CanonicalGeometry::MText {
            value: m.value.clone(),
            insert_point: v3(m.insertion_point),
            height: m.height,
            rectangle_width: m.rectangle_width,
            rotation_rad: m.rotation,
            style: m.style.clone(),
            attachment_point: format!("{:?}", m.attachment_point),
            drawing_direction: format!("{:?}", m.drawing_direction),
        },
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
            CanonicalGeometry::Dimension {
                dim_kind: dim_kind.to_string(),
                block_name: base.block_name.clone(),
                style_name: base.style_name.clone(),
                text: base.text.clone(),
                actual_measurement: base.actual_measurement,
                definition_point: v3(base.definition_point),
                text_middle_point: v3(base.text_middle_point),
                first_point,
                second_point,
                rotation_rad,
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
            attributes: ins
                .attributes
                .iter()
                .map(|a| InsertAttribute {
                    handle: format_handle(a.common.handle.value()),
                    tag: a.tag.clone(),
                    value: a.value.clone(),
                    insert_point: v3(a.insertion_point),
                    height: a.height,
                    rotation_rad: a.rotation,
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
        },
        EntityType::Unknown(u) => CanonicalGeometry::UnknownOpaque {
            dxf_name: if u.dxf_name.is_empty() {
                "ACAD_PROXY_ENTITY".to_string()
            } else {
                u.dxf_name.clone()
            },
            raw_byte_len: u.raw_dwg_data.as_ref().map_or(0, Vec::len),
            has_proxy_graphics: u.common.graphic_data.is_some(),
            proxy_bbox: bbox,
        },
        EntityType::Extended(ext) => CanonicalGeometry::UnknownOpaque {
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
        },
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
