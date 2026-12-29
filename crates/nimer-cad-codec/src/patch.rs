//! Lossless single-entity and batch patching (`move_wall`, `update_entity`, `add_entity`,
//! `delete_entity`, optional `save_as`), with automatic post-write differential verification!

use std::collections::BTreeSet;

use acadrust::entities::{
    Arc, Circle, Ellipse, EntityType, Insert, Line, LwPolyline, LwVertex, MText, Point, Spline,
    Text,
};
use acadrust::{Color, Handle, Layer, Vector2, Vector3};
use serde::{Deserialize, Serialize};

use crate::canonical::{CanonicalGeometry, PolylineVertex};
use crate::compact_index::is_entity_opaque;
use crate::diff::{diff_documents, DiffReport};
use crate::dual_store::LosslessDrawing;
use crate::error::{parse_dxf_version, CadFormat, CodecError, Result};
use crate::report::{format_handle, FileReport};

/// Batch patch request JSON schema (`nimer-cad-codec patch --ops <ops.json>`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchRequest {
    pub ops: Vec<PatchOp>,
    #[serde(default)]
    pub save_as: Option<SaveAsTarget>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveAsTarget {
    pub format: String,
    pub version: String,
}

/// Supported lossless patch operations.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PatchOp {
    /// Translate one wall entity (`handle`) or a paired wall entity set (`handles`) by `delta`,
    /// or assign explicit `start` and `end` endpoints on a single wall line.
    MoveWall {
        #[serde(default)]
        handle: Option<String>,
        #[serde(default)]
        handles: Vec<String>,
        #[serde(default)]
        delta: Option<[f64; 3]>,
        #[serde(default)]
        start: Option<[f64; 3]>,
        #[serde(default)]
        end: Option<[f64; 3]>,
    },
    /// Update geometry or properties of an existing entity while preserving handle, owner, XDATA, and untouched fields.
    UpdateEntity {
        handle: String,
        #[serde(default)]
        layer: Option<String>,
        #[serde(default)]
        color_aci: Option<i16>,
        #[serde(default)]
        linetype: Option<String>,
        #[serde(default)]
        start: Option<[f64; 3]>,
        #[serde(default)]
        end: Option<[f64; 3]>,
        #[serde(default)]
        center: Option<[f64; 3]>,
        #[serde(default)]
        radius: Option<f64>,
        #[serde(default)]
        start_angle_rad: Option<f64>,
        #[serde(default)]
        end_angle_rad: Option<f64>,
        #[serde(default)]
        insert_point: Option<[f64; 3]>,
        #[serde(default)]
        rotation_rad: Option<f64>,
        #[serde(default)]
        height: Option<f64>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        closed: Option<bool>,
        #[serde(default)]
        vertices: Option<Vec<PolylineVertex>>,
    },
    /// Add a new entity with handle strictly allocated at `max_handle + 1`.
    AddEntity {
        #[serde(default = "default_sheet")]
        sheet: String,
        #[serde(default = "default_layer")]
        layer: String,
        #[serde(default)]
        color_aci: Option<i16>,
        #[serde(default)]
        linetype: Option<String>,
        geometry: CanonicalGeometry,
    },
    /// Delete an entity by handle and clean its owner block list and reactor references.
    DeleteEntity { handle: String },
}

fn default_sheet() -> String {
    "Model".to_string()
}

fn default_layer() -> String {
    "0".to_string()
}

/// Complete verification & file report returned by `apply_patch_and_verify`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatchOutcomeReport {
    pub file_report: FileReport,
    pub modified_handles: Vec<String>,
    pub added_handles: Vec<String>,
    pub deleted_handles: Vec<String>,
    pub untouched_live_entities: usize,
    pub unintended_modified_handles: Vec<String>,
    pub verification_passed: bool,
    pub diff_summary: DiffSummaryCompact,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffSummaryCompact {
    pub live_entities_before: usize,
    pub live_entities_after: usize,
    pub modified_count: usize,
    pub added_count: usize,
    pub removed_count: usize,
}

pub fn parse_handle_hex(s: &str) -> Result<u64> {
    let trimmed = s.trim().trim_start_matches("0x").trim_start_matches("0X");
    u64::from_str_radix(trimmed, 16).map_err(|_| CodecError::InvalidOperation {
        message: format!("Invalid hexadecimal entity handle '{s}'"),
    })
}

impl LosslessDrawing {
    /// Apply a batch of patch operations in memory to this dual-store drawing.
    pub fn apply_ops(&mut self, ops: &[PatchOp]) -> Result<()> {
        for op in ops {
            match op {
                PatchOp::MoveWall {
                    handle,
                    handles,
                    delta,
                    start,
                    end,
                } => {
                    let mut targets = Vec::new();
                    if let Some(h) = handle {
                        targets.push(parse_handle_hex(h)?);
                    }
                    for h in handles {
                        targets.push(parse_handle_hex(h)?);
                    }
                    if targets.is_empty() {
                        return Err(CodecError::InvalidOperation {
                            message: "move_wall requires 'handle' or non-empty 'handles'"
                                .to_string(),
                        });
                    }
                    for h_val in targets {
                        self.apply_move_wall_one(h_val, *delta, *start, *end)?;
                    }
                }
                PatchOp::UpdateEntity {
                    handle,
                    layer,
                    color_aci,
                    linetype,
                    start,
                    end,
                    center,
                    radius,
                    start_angle_rad,
                    end_angle_rad,
                    insert_point,
                    rotation_rad,
                    height,
                    text,
                    closed,
                    vertices,
                } => {
                    let h_val = parse_handle_hex(handle)?;
                    if let Some(layer_name) = layer {
                        self.ensure_layer_exists(layer_name);
                    }
                    let entity = self.doc.get_entity_mut(Handle::new(h_val)).ok_or_else(|| {
                        CodecError::EntityNotFound {
                            handle: format_handle(h_val),
                        }
                    })?;
                    if is_entity_opaque(entity) {
                        return Err(CodecError::EntityLockedOpaque {
                            handle: format_handle(h_val),
                            entity_type: "ACAD_PROXY_ENTITY".to_string(),
                        });
                    }
                    // Clear verbatim raw_record ONLY on this modified entity; keep handle, owner, xdata, reactors!
                    entity.common_mut().raw_record = None;
                    if let Some(layer_name) = layer {
                        entity.common_mut().layer = layer_name.clone();
                        entity.common_mut().layer_handle = None;
                    }
                    if let Some(aci) = color_aci {
                        entity.common_mut().color = Color::from_index(*aci);
                    }
                    if let Some(lt) = linetype {
                        entity.common_mut().linetype = if lt.eq_ignore_ascii_case("ByLayer") {
                            String::new()
                        } else {
                            lt.clone()
                        };
                        entity.common_mut().linetype_handle = None;
                    }

                    match entity {
                        EntityType::Line(l) => {
                            if let Some([x, y, z]) = start {
                                l.start = Vector3::new(*x, *y, *z);
                            }
                            if let Some([x, y, z]) = end {
                                l.end = Vector3::new(*x, *y, *z);
                            }
                        }
                        EntityType::Arc(a) => {
                            if let Some([x, y, z]) = center {
                                a.center = Vector3::new(*x, *y, *z);
                            }
                            if let Some(r) = radius {
                                a.radius = *r;
                            }
                            if let Some(sa) = start_angle_rad {
                                a.start_angle = *sa;
                            }
                            if let Some(ea) = end_angle_rad {
                                a.end_angle = *ea;
                            }
                        }
                        EntityType::Circle(c) => {
                            if let Some([x, y, z]) = center {
                                c.center = Vector3::new(*x, *y, *z);
                            }
                            if let Some(r) = radius {
                                c.radius = *r;
                            }
                        }
                        EntityType::Point(p) => {
                            if let Some([x, y, z]) = insert_point.or(*center).or(*start) {
                                p.location = Vector3::new(x, y, z);
                            }
                        }
                        EntityType::LwPolyline(pl) => {
                            if let Some(c) = closed {
                                pl.is_closed = *c;
                            }
                            if let Some(verts) = vertices {
                                pl.vertices = verts
                                    .iter()
                                    .map(|v| LwVertex {
                                        location: Vector2::new(v.x, v.y),
                                        bulge: v.bulge,
                                        start_width: v.start_width,
                                        end_width: v.end_width,
                                        vertex_id: 0,
                                    })
                                    .collect();
                            }
                        }
                        EntityType::Text(t) => {
                            if let Some(val) = text {
                                t.value = val.clone();
                            }
                            if let Some([x, y, z]) = insert_point {
                                t.insertion_point = Vector3::new(*x, *y, *z);
                            }
                            if let Some(rot) = rotation_rad {
                                t.rotation = *rot;
                            }
                            if let Some(h) = height {
                                t.height = *h;
                            }
                        }
                        EntityType::MText(m) => {
                            if let Some(val) = text {
                                m.value = val.clone();
                            }
                            if let Some([x, y, z]) = insert_point {
                                m.insertion_point = Vector3::new(*x, *y, *z);
                            }
                            if let Some(rot) = rotation_rad {
                                m.rotation = *rot;
                            }
                            if let Some(h) = height {
                                m.height = *h;
                            }
                        }
                        EntityType::Insert(ins) => {
                            if let Some([x, y, z]) = insert_point {
                                ins.insert_point = Vector3::new(*x, *y, *z);
                            }
                            if let Some(rot) = rotation_rad {
                                ins.rotation = *rot;
                            }
                        }
                        _ => {}
                    }

                    let updated_clone = entity.clone();
                    self.index.mark_modified(h_val, &updated_clone);
                    if !self.added_handles.contains(&h_val) {
                        self.dirty_handles.insert(h_val);
                    }
                }
                PatchOp::AddEntity {
                    sheet,
                    layer,
                    color_aci,
                    linetype,
                    geometry,
                } => {
                    self.ensure_layer_exists(layer);
                    let new_handle_val = self.index.allocate_next_handle();
                    self.sync_handle_seed();

                    let mut entity = build_entity_from_canonical(geometry)?;
                    let (owner_handle, is_paper) = self.resolve_sheet_owner(sheet)?;

                    {
                        let common = entity.common_mut();
                        common.handle = Handle::new(new_handle_val);
                        common.owner_handle = owner_handle;
                        common.layer = layer.clone();
                        common.raw_record = None;
                        if let Some(aci) = color_aci {
                            common.color = Color::from_index(*aci);
                        }
                        if let Some(lt) = linetype {
                            if !lt.eq_ignore_ascii_case("ByLayer") {
                                common.linetype = lt.clone();
                            }
                        }
                    }

                    // Register into CadDocument while keeping our explicitly allocated `max_handle + 1`!
                    let assigned = if sheet.eq_ignore_ascii_case("Model")
                        || sheet.eq_ignore_ascii_case("*Model_Space")
                    {
                        self.doc.add_entity(entity)?
                    } else {
                        self.doc.add_entity_to_layout(entity, sheet)?
                    };
                    let assigned_val = assigned.value();
                    if let Some(added_ent) = self.doc.get_entity(assigned).cloned() {
                        self.index.register_added(&added_ent, is_paper);
                    }
                    self.added_handles.insert(assigned_val);
                    self.sync_handle_seed();
                }
                PatchOp::DeleteEntity { handle } => {
                    let h_val = parse_handle_hex(handle)?;
                    let h = Handle::new(h_val);
                    let removed = self.doc.remove_entity(h);
                    if removed.is_none() {
                        return Err(CodecError::EntityNotFound {
                            handle: format_handle(h_val),
                        });
                    }
                    // Scrub any reactor references pointing to `h` on surviving objects
                    // WITHOUT invalidating raw records on unrelated entities unless they actually pointed to `h`!
                    self.scrub_deleted_handle_references(h);
                    self.index.mark_deleted(h_val);
                    if !self.added_handles.remove(&h_val) {
                        self.dirty_handles.remove(&h_val);
                        self.deleted_handles.insert(h_val);
                    }
                }
            }
        }
        Ok(())
    }

    fn apply_move_wall_one(
        &mut self,
        h_val: u64,
        delta: Option<[f64; 3]>,
        start: Option<[f64; 3]>,
        end: Option<[f64; 3]>,
    ) -> Result<()> {
        let entity = self.doc.get_entity_mut(Handle::new(h_val)).ok_or_else(|| {
            CodecError::EntityNotFound {
                handle: format_handle(h_val),
            }
        })?;
        if is_entity_opaque(entity) {
            return Err(CodecError::EntityLockedOpaque {
                handle: format_handle(h_val),
                entity_type: "ACAD_PROXY_ENTITY".to_string(),
            });
        }
        entity.common_mut().raw_record = None;

        match entity {
            EntityType::Line(l) => {
                if let Some([dx, dy, dz]) = delta {
                    let offset = Vector3::new(dx, dy, dz);
                    l.start = l.start + offset;
                    l.end = l.end + offset;
                }
                if let Some([x, y, z]) = start {
                    l.start = Vector3::new(x, y, z);
                }
                if let Some([x, y, z]) = end {
                    l.end = Vector3::new(x, y, z);
                }
            }
            EntityType::LwPolyline(pl) => {
                let [dx, dy, dz] = delta.ok_or_else(|| CodecError::InvalidOperation {
                    message: "move_wall on LwPolyline requires 'delta'".to_string(),
                })?;
                for v in &mut pl.vertices {
                    v.location.x += dx;
                    v.location.y += dy;
                }
                pl.elevation += dz;
            }
            EntityType::Polyline2D(pl) => {
                let [dx, dy, dz] = delta.ok_or_else(|| CodecError::InvalidOperation {
                    message: "move_wall on Polyline2D requires 'delta'".to_string(),
                })?;
                let offset = Vector3::new(dx, dy, dz);
                for v in &mut pl.vertices {
                    v.location = v.location + offset;
                }
                pl.elevation += dz;
            }
            EntityType::Arc(a) => {
                let [dx, dy, dz] = delta.ok_or_else(|| CodecError::InvalidOperation {
                    message: "move_wall on Arc requires 'delta'".to_string(),
                })?;
                a.center = a.center + Vector3::new(dx, dy, dz);
            }
            other => {
                return Err(CodecError::InvalidOperation {
                    message: format!(
                        "move_wall target {:X} is not a wall curve (found {:?})",
                        h_val,
                        crate::compact_index::EntityKindTag::from_entity(other)
                    ),
                });
            }
        }

        let updated = entity.clone();
        self.index.mark_modified(h_val, &updated);
        if !self.added_handles.contains(&h_val) {
            self.dirty_handles.insert(h_val);
        }
        Ok(())
    }

    fn ensure_layer_exists(&mut self, layer_name: &str) {
        if self.doc.layers.get(layer_name).is_none() {
            let mut layer = Layer::new(layer_name);
            let h = self.index.allocate_next_handle();
            layer.handle = Handle::new(h);
            let _ = self.doc.layers.add(layer);
            self.sync_handle_seed();
        }
    }

    fn resolve_sheet_owner(&self, sheet: &str) -> Result<(Handle, bool)> {
        if sheet.eq_ignore_ascii_case("Model") || sheet.eq_ignore_ascii_case("*Model_Space") {
            if let Some(ms) = self.doc.block_records.get("*Model_Space") {
                return Ok((ms.handle, false));
            }
        }
        for obj in self.doc.objects.values() {
            if let acadrust::objects::ObjectType::Layout(layout) = obj {
                if layout.name.eq_ignore_ascii_case(sheet) && !layout.block_record.is_null() {
                    let is_paper = !sheet.eq_ignore_ascii_case("Model");
                    return Ok((layout.block_record, is_paper));
                }
            }
        }
        if let Some(br) = self.doc.block_records.get(sheet) {
            return Ok((br.handle, br.is_paper_space()));
        }
        Err(CodecError::InvalidOperation {
            message: format!("Target sheet or layout '{sheet}' not found in drawing"),
        })
    }

    fn scrub_deleted_handle_references(&mut self, deleted: Handle) {
        for br in self.doc.block_records.iter_mut() {
            br.entity_handles.retain(|&eh| eh != deleted);
        }
        // Only touch entities that actually held a reactor pointing to `deleted`,
        // keeping `raw_record` intact on every other entity!
        let referring_entities: Vec<Handle> = self
            .doc
            .entities()
            .filter(|e| e.common().reactors.contains(&deleted))
            .map(|e| e.common().handle)
            .collect();
        for eh in referring_entities {
            if let Some(ent) = self.doc.get_entity_mut(eh) {
                ent.common_mut().reactors.retain(|&r| r != deleted);
                ent.common_mut().raw_record = None;
            }
        }
    }
}

fn build_entity_from_canonical(geom: &CanonicalGeometry) -> Result<EntityType> {
    match geom {
        CanonicalGeometry::Line {
            start,
            end,
            thickness,
            normal,
        } => {
            let mut l = Line::from_points(
                Vector3::new(start[0], start[1], start[2]),
                Vector3::new(end[0], end[1], end[2]),
            );
            l.thickness = *thickness;
            l.normal = Vector3::new(normal[0], normal[1], normal[2]);
            Ok(EntityType::Line(l))
        }
        CanonicalGeometry::Circle {
            center,
            radius,
            thickness,
            normal,
        } => {
            let mut c = Circle::new();
            c.center = Vector3::new(center[0], center[1], center[2]);
            c.radius = *radius;
            c.thickness = *thickness;
            c.normal = Vector3::new(normal[0], normal[1], normal[2]);
            Ok(EntityType::Circle(c))
        }
        CanonicalGeometry::Arc {
            center,
            radius,
            start_angle_rad,
            end_angle_rad,
            thickness,
            normal,
        } => {
            let mut a = Arc::from_center_radius_angles(
                Vector3::new(center[0], center[1], center[2]),
                *radius,
                *start_angle_rad,
                *end_angle_rad,
            );
            a.thickness = *thickness;
            a.normal = Vector3::new(normal[0], normal[1], normal[2]);
            Ok(EntityType::Arc(a))
        }
        CanonicalGeometry::Ellipse {
            center,
            major_axis,
            minor_axis_ratio,
            start_param,
            end_param,
            normal,
        } => {
            let mut e = Ellipse::from_center_axes(
                Vector3::new(center[0], center[1], center[2]),
                Vector3::new(major_axis[0], major_axis[1], major_axis[2]),
                *minor_axis_ratio,
            );
            e.start_parameter = *start_param;
            e.end_parameter = *end_param;
            e.normal = Vector3::new(normal[0], normal[1], normal[2]);
            Ok(EntityType::Ellipse(e))
        }
        CanonicalGeometry::Point {
            location,
            thickness,
            normal,
        } => {
            let mut p = Point::new();
            p.location = Vector3::new(location[0], location[1], location[2]);
            p.thickness = *thickness;
            p.normal = Vector3::new(normal[0], normal[1], normal[2]);
            Ok(EntityType::Point(p))
        }
        CanonicalGeometry::Polyline {
            closed,
            elevation,
            constant_width,
            vertices,
            normal,
            ..
        } => {
            let mut pl = LwPolyline::new();
            pl.is_closed = *closed;
            pl.elevation = *elevation;
            pl.constant_width = *constant_width;
            if let Some(n) = normal {
                pl.normal = Vector3::new(n[0], n[1], n[2]);
            }
            pl.vertices = vertices
                .iter()
                .map(|v| LwVertex {
                    location: Vector2::new(v.x, v.y),
                    bulge: v.bulge,
                    start_width: v.start_width,
                    end_width: v.end_width,
                    vertex_id: 0,
                })
                .collect();
            Ok(EntityType::LwPolyline(pl))
        }
        CanonicalGeometry::NurbsSpline {
            degree,
            closed,
            rational,
            periodic,
            knots,
            control_points,
            weights,
            fit_points,
        } => {
            let mut s = Spline::from_control_points(
                *degree,
                control_points
                    .iter()
                    .map(|p| Vector3::new(p[0], p[1], p[2]))
                    .collect(),
            );
            s.flags.closed = *closed;
            s.flags.rational = *rational;
            s.flags.periodic = *periodic;
            if !knots.is_empty() {
                s.knots = knots.clone();
            }
            s.weights = weights.clone();
            s.fit_points = fit_points
                .iter()
                .map(|p| Vector3::new(p[0], p[1], p[2]))
                .collect();
            Ok(EntityType::Spline(s))
        }
        CanonicalGeometry::Text {
            value,
            insert_point,
            height,
            rotation_rad,
            width_factor,
            oblique_rad,
            style,
            ..
        } => {
            let mut t = Text::with_value(
                value.clone(),
                Vector3::new(insert_point[0], insert_point[1], insert_point[2]),
            );
            t.height = *height;
            t.rotation = *rotation_rad;
            t.width_factor = *width_factor;
            t.oblique_angle = *oblique_rad;
            if !style.is_empty() {
                t.style = style.clone();
            }
            Ok(EntityType::Text(t))
        }
        CanonicalGeometry::MText {
            value,
            insert_point,
            height,
            rectangle_width,
            rotation_rad,
            style,
            ..
        } => {
            let mut m = MText::new();
            m.value = value.clone();
            m.insertion_point = Vector3::new(insert_point[0], insert_point[1], insert_point[2]);
            m.height = *height;
            m.rectangle_width = *rectangle_width;
            m.rotation = *rotation_rad;
            if !style.is_empty() {
                m.style = style.clone();
            }
            Ok(EntityType::MText(Box::new(m)))
        }
        CanonicalGeometry::BlockInsert {
            block_name,
            insert_point,
            scale,
            rotation_rad,
            normal,
            ..
        } => {
            let mut ins = Insert::new(
                block_name.clone(),
                Vector3::new(insert_point[0], insert_point[1], insert_point[2]),
            )
            .with_scale(scale[0], scale[1], scale[2])
            .with_rotation(*rotation_rad)
            .with_normal(Vector3::new(normal[0], normal[1], normal[2]));
            ins.common.raw_record = None;
            Ok(EntityType::Insert(ins))
        }
        other => Err(CodecError::InvalidOperation {
            message: format!("add_entity geometry kind is not supported for creation: {other:?}"),
        }),
    }
}

/// Execute a `PatchRequest` against raw input `.dwg`/`.dxf` bytes, serialize back (in the original
/// version or `save_as` target), re-read the output, and run differential verification to prove
/// ONLY the targeted handles changed!
pub fn apply_patch_and_verify(
    input_bytes: &[u8],
    path_hint: Option<&str>,
    request: &PatchRequest,
) -> Result<(Vec<u8>, PatchOutcomeReport, DiffReport)> {
    let baseline = LosslessDrawing::from_bytes_with_hint(input_bytes, path_hint)?;
    let mut working = LosslessDrawing::from_bytes_with_hint(input_bytes, path_hint)?;
    working.apply_ops(&request.ops)?;

    let (out_bytes, mut file_report) = if let Some(save_as) = &request.save_as {
        let tgt_fmt = CadFormat::parse_str(&save_as.format)?;
        let tgt_ver = parse_dxf_version(&save_as.version)?;
        working.convert_to_bytes(tgt_fmt, tgt_ver)?
    } else {
        let (bytes, mut rep) = working.write_same_version_bytes()?;
        rep.operation = "patch".to_string();
        (bytes, rep)
    };
    if request.save_as.is_none() {
        file_report.operation = "patch".to_string();
    }

    // Re-read the written bytes and verify differential integrity!
    let reloaded = LosslessDrawing::from_bytes(&out_bytes)?;
    let diff = diff_documents(&baseline.doc, &reloaded.doc);

    let expected_modified: BTreeSet<String> = working
        .dirty_handles
        .iter()
        .copied()
        .map(format_handle)
        .collect();
    let expected_added: BTreeSet<String> = working
        .added_handles
        .iter()
        .copied()
        .map(format_handle)
        .collect();
    let expected_deleted: BTreeSet<String> = working
        .deleted_handles
        .iter()
        .copied()
        .map(format_handle)
        .collect();

    let unintended_modified_handles: Vec<String> = diff
        .modified_entities
        .iter()
        .filter(|e| !expected_modified.contains(&e.handle))
        .map(|e| e.handle.clone())
        .collect();

    let actual_added: BTreeSet<String> = diff.added_handles.iter().cloned().collect();
    let actual_removed: BTreeSet<String> = diff.removed_handles.iter().cloned().collect();

    let verification_passed = if request.save_as.is_none() {
        unintended_modified_handles.is_empty()
            && actual_added == expected_added
            && actual_removed == expected_deleted
    } else {
        // Cross-version "save_as" may legitimately approximate/drop unsupported entities (reported in FileReport)
        actual_added == expected_added
    };

    if request.save_as.is_none() && !verification_passed {
        return Err(CodecError::VerificationFailed {
            details: format!(
                "Unintended handle mutations detected: unintended_modified={:?}, expected_added={:?}, actual_added={:?}, expected_deleted={:?}, actual_removed={:?}",
                unintended_modified_handles,
                expected_added,
                actual_added,
                expected_deleted,
                actual_removed
            ),
        });
    }

    let outcome = PatchOutcomeReport {
        file_report,
        modified_handles: expected_modified.into_iter().collect(),
        added_handles: expected_added.into_iter().collect(),
        deleted_handles: expected_deleted.into_iter().collect(),
        untouched_live_entities: diff.unchanged_live_entities,
        unintended_modified_handles,
        verification_passed,
        diff_summary: DiffSummaryCompact {
            live_entities_before: diff.live_entities_a,
            live_entities_after: diff.live_entities_b,
            modified_count: diff.modified_entities.len(),
            added_count: diff.added_handles.len(),
            removed_count: diff.removed_handles.len(),
        },
    };

    Ok((out_bytes, outcome, diff))
}
