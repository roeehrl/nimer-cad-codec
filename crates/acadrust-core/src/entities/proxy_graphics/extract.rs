//! Tolerant proxy-graphics metafile walker and geometry extractor.
//!
//! Decodes every valid primitive from a proxy-graphics byte stream even when
//! trailing alignment padding or unknown/malformed opcodes appear, maintaining
//! a 4x4 row-major transform matrix stack.

use std::f64::consts::TAU;

use super::*;
use crate::io::dxf::code_page::LegacyEncoding;
use crate::types::Vector3;

/// Decoded text primitive extracted from a proxy-graphics stream.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ExtractedProxyText {
    pub text: String,
    pub position: [f64; 3],
    pub height: f64,
    pub rotation_rad: f64,
}

/// Flattened world-space geometry extracted from a proxy-graphics metafile.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ExtractedProxyGraphics {
    pub lines: Vec<[[f64; 3]; 2]>,
    pub polygons: Vec<Vec<[f64; 3]>>,
    pub triangles: Vec<[[f64; 3]; 3]>,
    pub texts: Vec<ExtractedProxyText>,
    pub skipped_records: usize,
}

const IDENTITY_4X4: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

impl ProxyGraphics {
    /// Tolerantly walk a proxy-graphics metafile and extract transformed lines,
    /// polygons, triangles, and text primitives.
    ///
    /// Unknown or malformed records and trailing alignment padding are skipped
    /// cleanly so all valid geometry in the stream is still recovered.
    pub fn extract_geometry(data: &[u8], encoding: LegacyEncoding) -> ExtractedProxyGraphics {
        let mut out = ExtractedProxyGraphics::default();
        if data.len() < HEADER_SIZE || data.len() > MAX_PROXY_GRAPHICS_BYTES {
            return out;
        }
        let declared_total = read_u32(data, 0).unwrap_or(0) as usize;
        let record_count = read_u32(data, 4).unwrap_or(0) as usize;
        let limit = if declared_total >= HEADER_SIZE && declared_total <= data.len() {
            declared_total
        } else {
            data.len()
        };
        let max_records = record_count.min(MAX_PROXY_GRAPHICS_RECORDS);

        let mut stack: Vec<[f64; 16]> = vec![IDENTITY_4X4];
        let mut offset = HEADER_SIZE;

        for _ in 0..max_records {
            if offset + RECORD_HEADER_SIZE > limit {
                break;
            }
            let Some(record_size) = read_u32(data, offset).map(|v| v as usize) else {
                break;
            };
            let Some(record_type) = read_u32(data, offset + 4) else {
                break;
            };
            if record_size < RECORD_HEADER_SIZE {
                break;
            }
            let Some(record_end) = offset.checked_add(record_size) else {
                break;
            };
            if record_end > limit {
                break;
            }
            let payload = &data[offset + RECORD_HEADER_SIZE..record_end];
            offset = record_end;

            let current = *stack.last().unwrap_or(&IDENTITY_4X4);

            // Type 36: single-line UTF-16 text (handled separately from `records::decode`).
            if record_type == 36 {
                if let Some(txt) = decode_unicode_text(payload) {
                    emit_text(
                        &mut out,
                        &current,
                        txt.text,
                        txt.position,
                        txt.direction,
                        txt.height,
                    );
                } else {
                    out.skipped_records += 1;
                }
                continue;
            }
            if record_type == 21 {
                continue;
            }

            let decoded = decode_command_tolerant(record_type, payload);
            let Some(cmd) = decoded else {
                out.skipped_records += 1;
                continue;
            };

            match cmd {
                ProxyGraphicCommand::PushTransform(m) => {
                    if stack.len() <= MAX_PROXY_TRANSFORM_DEPTH && m.iter().all(|v| v.is_finite()) {
                        stack.push(mul_mat4(&current, &m));
                    } else if stack.len() <= MAX_PROXY_TRANSFORM_DEPTH {
                        stack.push(current);
                    }
                }
                ProxyGraphicCommand::PushTransform2(bytes) => {
                    if stack.len() <= MAX_PROXY_TRANSFORM_DEPTH {
                        if bytes.len() >= 128 {
                            let mut m = [0.0f64; 16];
                            let mut ok = true;
                            for (i, slot) in m.iter_mut().enumerate() {
                                match read_f64(&bytes, i * 8) {
                                    Some(v) if v.is_finite() => *slot = v,
                                    _ => {
                                        ok = false;
                                        break;
                                    }
                                }
                            }
                            if ok {
                                stack.push(mul_mat4(&current, &m));
                            } else {
                                stack.push(current);
                            }
                        } else {
                            stack.push(current);
                        }
                    }
                }
                ProxyGraphicCommand::PopTransform => {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                }
                ProxyGraphicCommand::Polyline(pts)
                | ProxyGraphicCommand::PolylineWithNormal { vertices: pts, .. } => {
                    emit_polyline(&mut out, &current, &pts, false);
                }
                ProxyGraphicCommand::Polygon(pts) => {
                    let xformed: Vec<[f64; 3]> =
                        pts.iter().map(|p| transform_point(&current, *p)).collect();
                    if xformed.len() >= 3 {
                        triangulate_polygon_3d(&xformed, &[], &mut out.triangles);
                        out.polygons.push(xformed);
                    } else if xformed.len() == 2 {
                        out.lines.push([xformed[0], xformed[1]]);
                    }
                }
                ProxyGraphicCommand::LwPolyline(lw) => {
                    emit_lwpolyline(&mut out, &current, &lw);
                }
                ProxyGraphicCommand::Circle {
                    center,
                    radius,
                    normal,
                } => {
                    if radius.is_finite() && radius > 0.0 {
                        let pts = sample_circle(center, radius, normal, 32);
                        emit_polyline(&mut out, &current, &pts, true);
                    }
                }
                ProxyGraphicCommand::Circle3([p0, p1, p2]) => {
                    if let Some((center, radius, normal)) = circle_from_3pts(p0, p1, p2) {
                        let pts = sample_circle(center, radius, normal, 32);
                        emit_polyline(&mut out, &current, &pts, true);
                    }
                }
                ProxyGraphicCommand::CircularArc {
                    center,
                    radius,
                    normal,
                    start_direction,
                    sweep_angle,
                    arc_type,
                } => {
                    if radius.is_finite() && radius > 0.0 && sweep_angle.is_finite() {
                        let pts = sample_arc(center, radius, normal, start_direction, sweep_angle);
                        emit_polyline(&mut out, &current, &pts, false);
                        if arc_type == 1 && pts.len() >= 2 {
                            // Sector (pie slice): connect ends to center.
                            let c = transform_point(&current, center);
                            let p_first = transform_point(&current, pts[0]);
                            let p_last = transform_point(&current, *pts.last().unwrap());
                            out.lines.push([p_last, c]);
                            out.lines.push([c, p_first]);
                        } else if arc_type == 2 && pts.len() >= 2 {
                            // Chord: close arc directly.
                            let p_first = transform_point(&current, pts[0]);
                            let p_last = transform_point(&current, *pts.last().unwrap());
                            out.lines.push([p_last, p_first]);
                        }
                    }
                }
                ProxyGraphicCommand::CircularArc3 { points, arc_type } => {
                    if let Some(pts) = sample_arc3(points[0], points[1], points[2]) {
                        emit_polyline(&mut out, &current, &pts, false);
                        if arc_type == 1 && pts.len() >= 2 {
                            if let Some((center, _, _)) =
                                circle_from_3pts(points[0], points[1], points[2])
                            {
                                let c = transform_point(&current, center);
                                let p_first = transform_point(&current, pts[0]);
                                let p_last = transform_point(&current, *pts.last().unwrap());
                                out.lines.push([p_last, c]);
                                out.lines.push([c, p_first]);
                            }
                        } else if arc_type == 2 && pts.len() >= 2 {
                            let p_first = transform_point(&current, pts[0]);
                            let p_last = transform_point(&current, *pts.last().unwrap());
                            out.lines.push([p_last, p_first]);
                        }
                    }
                }
                ProxyGraphicCommand::Mesh {
                    rows,
                    columns,
                    vertices,
                    ..
                } => {
                    let r_count = rows as usize;
                    let c_count = columns as usize;
                    if r_count >= 2 && c_count >= 2 && vertices.len() >= r_count * c_count {
                        for r in 0..(r_count - 1) {
                            for c in 0..(c_count - 1) {
                                let p00 = transform_point(&current, vertices[r * c_count + c]);
                                let p01 = transform_point(&current, vertices[r * c_count + c + 1]);
                                let p11 =
                                    transform_point(&current, vertices[(r + 1) * c_count + c + 1]);
                                let p10 =
                                    transform_point(&current, vertices[(r + 1) * c_count + c]);
                                out.polygons.push(vec![p00, p01, p11, p10]);
                                out.triangles.push([p00, p01, p11]);
                                out.triangles.push([p00, p11, p10]);
                            }
                        }
                    }
                }
                ProxyGraphicCommand::Shell {
                    vertices,
                    face_list,
                    ..
                } => {
                    emit_shell(&mut out, &current, &vertices, &face_list);
                }
                ProxyGraphicCommand::StyledUnicodeText(txt) => {
                    emit_text(
                        &mut out,
                        &current,
                        txt.text,
                        txt.position,
                        txt.direction,
                        txt.height,
                    );
                }
                ProxyGraphicCommand::LegacyText(txt) => {
                    let (decoded_str, _, _) = encoding.decode(&txt.text);
                    let decoded_str =
                        crate::io::dxf::code_page::decode_legacy_escapes_in(&decoded_str, encoding);
                    emit_text(
                        &mut out,
                        &current,
                        decoded_str,
                        txt.position,
                        txt.direction,
                        txt.height,
                    );
                }
                _ => {
                    // Trait/state/bounds records (colors, layers, extents, etc.)
                }
            }
        }

        out
    }
}

fn decode_command_tolerant(kind: u32, payload: &[u8]) -> Option<ProxyGraphicCommand> {
    if let Ok(Some(cmd)) = records::decode(kind, payload) {
        return Some(cmd);
    }
    // Tolerate up to 3 trailing zero alignment padding bytes.
    let mut len = payload.len();
    for _ in 0..3 {
        if len == 0 || payload[len - 1] != 0 {
            break;
        }
        len -= 1;
        if let Ok(Some(cmd)) = records::decode(kind, &payload[..len]) {
            return Some(cmd);
        }
    }
    None
}

fn mul_mat4(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut out = [0.0f64; 16];
    for r in 0..4 {
        for c in 0..4 {
            out[r * 4 + c] = (0..4).map(|k| a[r * 4 + k] * b[k * 4 + c]).sum();
        }
    }
    out
}

fn transform_point(m: &[f64; 16], p: Vector3) -> [f64; 3] {
    let w = m[12] * p.x + m[13] * p.y + m[14] * p.z + m[15];
    let inv_w = if w.is_finite() && w.abs() > 1e-12 {
        1.0 / w
    } else {
        1.0
    };
    [
        (m[0] * p.x + m[1] * p.y + m[2] * p.z + m[3]) * inv_w,
        (m[4] * p.x + m[5] * p.y + m[6] * p.z + m[7]) * inv_w,
        (m[8] * p.x + m[9] * p.y + m[10] * p.z + m[11]) * inv_w,
    ]
}

fn transform_dir(m: &[f64; 16], v: Vector3) -> Vector3 {
    Vector3::new(
        m[0] * v.x + m[1] * v.y + m[2] * v.z,
        m[4] * v.x + m[5] * v.y + m[6] * v.z,
        m[8] * v.x + m[9] * v.y + m[10] * v.z,
    )
}

fn emit_polyline(
    out: &mut ExtractedProxyGraphics,
    mat: &[f64; 16],
    pts: &[Vector3],
    closed: bool,
) {
    if pts.len() < 2 {
        return;
    }
    let count = if closed { pts.len() } else { pts.len() - 1 };
    for i in 0..count {
        let a = transform_point(mat, pts[i]);
        let b = transform_point(mat, pts[(i + 1) % pts.len()]);
        out.lines.push([a, b]);
    }
}

fn emit_text(
    out: &mut ExtractedProxyGraphics,
    mat: &[f64; 16],
    text: String,
    position: Vector3,
    direction: Vector3,
    height: f64,
) {
    let pos = transform_point(mat, position);
    let dir = transform_dir(mat, direction);
    let scale = (dir.x * dir.x + dir.y * dir.y + dir.z * dir.z).sqrt();
    let dir_scale = if scale.is_finite() && scale > 1e-12 {
        scale
    } else {
        1.0
    };
    let rotation_rad = if dir.x.abs() > 1e-12 || dir.y.abs() > 1e-12 {
        dir.y.atan2(dir.x)
    } else {
        0.0
    };
    out.texts.push(ExtractedProxyText {
        text,
        position: pos,
        height: if height.is_finite() {
            height * dir_scale
        } else {
            0.0
        },
        rotation_rad,
    });
}

fn arbitrary_axis_basis(normal: Vector3) -> (Vector3, Vector3, Vector3) {
    let len = (normal.x * normal.x + normal.y * normal.y + normal.z * normal.z).sqrt();
    let n = if len > 1e-12 && len.is_finite() {
        Vector3::new(normal.x / len, normal.y / len, normal.z / len)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    let ref_axis = if n.x.abs() < 1.0 / 64.0 && n.y.abs() < 1.0 / 64.0 {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
    };
    let ax = cross(ref_axis, n);
    let ax_len = (ax.x * ax.x + ax.y * ax.y + ax.z * ax.z).sqrt();
    let ax = if ax_len > 1e-12 {
        Vector3::new(ax.x / ax_len, ax.y / ax_len, ax.z / ax_len)
    } else {
        Vector3::new(1.0, 0.0, 0.0)
    };
    let ay = cross(n, ax);
    (ax, ay, n)
}

fn cross(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

fn dot(a: Vector3, b: Vector3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn sub(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn add(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn scale_v(a: Vector3, s: f64) -> Vector3 {
    Vector3::new(a.x * s, a.y * s, a.z * s)
}

fn emit_lwpolyline(out: &mut ExtractedProxyGraphics, mat: &[f64; 16], lw: &ProxyLwPolyline) {
    let n = lw.points.len();
    if n < 2 {
        return;
    }
    let elev = lw.elevation.unwrap_or(0.0);
    let (ax, ay, az) = match lw.extrusion {
        Some(ext) => arbitrary_axis_basis(ext),
        None => (
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
    };
    let ocs_to_wcs = |x: f64, y: f64| -> Vector3 {
        add(add(scale_v(ax, x), scale_v(ay, y)), scale_v(az, elev))
    };

    let seg_count = if lw.is_closed() { n } else { n - 1 };
    let mut pts_3d: Vec<Vector3> = Vec::with_capacity(n + 16);
    for i in 0..seg_count {
        let p0 = lw.points[i];
        let p1 = lw.points[(i + 1) % n];
        if i == 0 {
            pts_3d.push(ocs_to_wcs(p0[0], p0[1]));
        }
        let bulge = lw.bulges.get(i).copied().unwrap_or(0.0);
        if bulge.is_finite() && bulge.abs() > 1e-12 {
            let dx = p1[0] - p0[0];
            let dy = p1[1] - p0[1];
            let chord = (dx * dx + dy * dy).sqrt();
            if chord > 1e-12 {
                let abs_b = bulge.abs();
                let radius = chord * (1.0 + abs_b * abs_b) / (4.0 * abs_b);
                let mx = (p0[0] + p1[0]) * 0.5;
                let my = (p0[1] + p1[1]) * 0.5;
                let h = chord * (1.0 - bulge * bulge) / (4.0 * bulge);
                let cx = mx + (-dy / chord) * h;
                let cy = my + (dx / chord) * h;
                let a0 = (p0[1] - cy).atan2(p0[0] - cx);
                let sweep = 4.0 * bulge.atan();
                let steps = ((sweep.abs() / (TAU / 32.0)).ceil() as usize).clamp(4, 32);
                for s in 1..=steps {
                    let ang = a0 + sweep * (s as f64 / steps as f64);
                    pts_3d.push(ocs_to_wcs(cx + radius * ang.cos(), cy + radius * ang.sin()));
                }
                continue;
            }
        }
        pts_3d.push(ocs_to_wcs(p1[0], p1[1]));
    }
    emit_polyline(out, mat, &pts_3d, false);
}

fn sample_circle(center: Vector3, radius: f64, normal: Vector3, segments: usize) -> Vec<Vector3> {
    let (ax, ay, _) = arbitrary_axis_basis(normal);
    (0..segments)
        .map(|i| {
            let a = TAU * (i as f64 / segments as f64);
            add(
                center,
                add(scale_v(ax, radius * a.cos()), scale_v(ay, radius * a.sin())),
            )
        })
        .collect()
}

fn sample_arc(
    center: Vector3,
    radius: f64,
    normal: Vector3,
    start_direction: Vector3,
    sweep_angle: f64,
) -> Vec<Vector3> {
    let (_, _, n) = arbitrary_axis_basis(normal);
    let sd_len = (start_direction.x * start_direction.x
        + start_direction.y * start_direction.y
        + start_direction.z * start_direction.z)
        .sqrt();
    let u = if sd_len > 1e-12 && sd_len.is_finite() {
        scale_v(start_direction, 1.0 / sd_len)
    } else {
        arbitrary_axis_basis(n).0
    };
    let v = cross(n, u);
    let steps = ((sweep_angle.abs() / (TAU / 32.0)).ceil() as usize).clamp(4, 64);
    (0..=steps)
        .map(|i| {
            let a = sweep_angle * (i as f64 / steps as f64);
            add(
                center,
                add(scale_v(u, radius * a.cos()), scale_v(v, radius * a.sin())),
            )
        })
        .collect()
}

fn circle_from_3pts(p0: Vector3, p1: Vector3, p2: Vector3) -> Option<(Vector3, f64, Vector3)> {
    let a = sub(p1, p0);
    let b = sub(p2, p0);
    let axb = cross(a, b);
    let denom = 2.0 * dot(axb, axb);
    if !denom.is_finite() || denom <= 1e-18 {
        return None;
    }
    let a2 = dot(a, a);
    let b2 = dot(b, b);
    let num = add(scale_v(cross(axb, a), b2), scale_v(cross(b, axb), a2));
    let offset = scale_v(num, 1.0 / denom);
    let center = add(p0, offset);
    let radius = dot(offset, offset).sqrt();
    let n_len = dot(axb, axb).sqrt();
    let normal = scale_v(axb, 1.0 / n_len);
    (radius.is_finite() && radius > 0.0).then_some((center, radius, normal))
}

fn sample_arc3(p0: Vector3, p1: Vector3, p2: Vector3) -> Option<Vec<Vector3>> {
    let (center, radius, normal) = circle_from_3pts(p0, p1, p2)?;
    let r0 = sub(p0, center);
    let r1 = sub(p1, center);
    let r2 = sub(p2, center);
    let u = scale_v(r0, 1.0 / radius);
    let v = cross(normal, u);
    let mut a1 = dot(r1, v).atan2(dot(r1, u));
    let mut a2 = dot(r2, v).atan2(dot(r2, u));
    if a1 < 0.0 {
        a1 += TAU;
    }
    if a2 < 0.0 {
        a2 += TAU;
    }
    let sweep = if a1 <= a2 { a2 } else { a2 - TAU };
    Some(sample_arc(center, radius, normal, u, sweep))
}

fn emit_shell(
    out: &mut ExtractedProxyGraphics,
    mat: &[f64; 16],
    vertices: &[Vector3],
    face_list: &[i32],
) {
    let mut faces: Vec<(Vec<usize>, Vec<Vec<usize>>)> = Vec::new();
    let mut idx = 0usize;
    while idx < face_list.len() {
        let count_raw = face_list[idx];
        idx += 1;
        let is_hole = count_raw < 0;
        let count = count_raw.unsigned_abs() as usize;
        if idx + count > face_list.len() {
            break;
        }
        let mut loop_indices = Vec::with_capacity(count);
        let mut valid = count >= 3;
        for &vi in &face_list[idx..idx + count] {
            if vi < 0 || (vi as usize) >= vertices.len() {
                valid = false;
                break;
            }
            loop_indices.push(vi as usize);
        }
        idx += count;
        if !valid {
            continue;
        }
        if is_hole {
            if let Some(last) = faces.last_mut() {
                last.1.push(loop_indices);
            }
        } else {
            faces.push((loop_indices, Vec::new()));
        }
    }

    for (outer, holes) in faces {
        let outer_pts: Vec<[f64; 3]> = outer
            .iter()
            .map(|&i| transform_point(mat, vertices[i]))
            .collect();
        if outer_pts.len() < 3 {
            continue;
        }
        out.polygons.push(outer_pts.clone());
        if holes.is_empty() {
            // Simple ear/fan triangulation in 2D projection
            triangulate_polygon_3d(&outer_pts, &[], &mut out.triangles);
        } else {
            let hole_pts: Vec<Vec<[f64; 3]>> = holes
                .iter()
                .map(|h| {
                    h.iter()
                        .map(|&i| transform_point(mat, vertices[i]))
                        .collect()
                })
                .collect();
            for hp in &hole_pts {
                for i in 0..hp.len() {
                    out.lines.push([hp[i], hp[(i + 1) % hp.len()]]);
                }
            }
            triangulate_polygon_3d(&outer_pts, &hole_pts, &mut out.triangles);
        }
    }
}

fn triangulate_polygon_3d(
    outer: &[[f64; 3]],
    holes: &[Vec<[f64; 3]>],
    out_tris: &mut Vec<[[f64; 3]; 3]>,
) {
    if outer.len() < 3 {
        return;
    }
    // Newell normal for best-fit projection plane.
    let mut nx = 0.0;
    let mut ny = 0.0;
    let mut nz = 0.0;
    for i in 0..outer.len() {
        let a = outer[i];
        let b = outer[(i + 1) % outer.len()];
        nx += (a[1] - b[1]) * (a[2] + b[2]);
        ny += (a[2] - b[2]) * (a[0] + b[0]);
        nz += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let (ax, ay, _) = arbitrary_axis_basis(Vector3::new(nx, ny, nz));
    let origin = Vector3::new(outer[0][0], outer[0][1], outer[0][2]);
    let proj = |p: [f64; 3]| -> [f64; 2] {
        let d = sub(Vector3::new(p[0], p[1], p[2]), origin);
        [dot(d, ax), dot(d, ay)]
    };

    let mut ring3: Vec<[f64; 3]> = outer.to_vec();
    let mut ring2: Vec<[f64; 2]> = outer.iter().copied().map(proj).collect();
    if signed_area_2d(&ring2) < 0.0 {
        ring3.reverse();
        ring2.reverse();
    }

    // Bridge each hole into the outer ring using rightmost hole vertex -> visible outer vertex.
    let mut sorted_holes: Vec<(f64, Vec<[f64; 3]>, Vec<[f64; 2]>)> = holes
        .iter()
        .filter(|h| h.len() >= 3)
        .map(|h| {
            let mut h3 = h.clone();
            let mut h2: Vec<[f64; 2]> = h3.iter().copied().map(proj).collect();
            if signed_area_2d(&h2) > 0.0 {
                h3.reverse();
                h2.reverse();
            }
            let max_x = h2
                .iter()
                .map(|p| p[0])
                .fold(f64::NEG_INFINITY, f64::max);
            (max_x, h3, h2)
        })
        .collect();
    sorted_holes.sort_by(|a, b| b.0.total_cmp(&a.0));

    for (_, h3, h2) in sorted_holes {
        let mut h_idx = 0usize;
        for (i, p) in h2.iter().enumerate() {
            if p[0] > h2[h_idx][0] {
                h_idx = i;
            }
        }
        let hp = h2[h_idx];
        // Pick closest visible outer vertex with x >= hp.x (fallback to closest overall).
        let mut best_o = 0usize;
        let mut best_dist = f64::INFINITY;
        for (i, op) in ring2.iter().enumerate() {
            if op[0] + 1e-9 >= hp[0] {
                let d = (op[0] - hp[0]).powi(2) + (op[1] - hp[1]).powi(2);
                if d < best_dist {
                    best_dist = d;
                    best_o = i;
                }
            }
        }
        if !best_dist.is_finite() {
            for (i, op) in ring2.iter().enumerate() {
                let d = (op[0] - hp[0]).powi(2) + (op[1] - hp[1]).powi(2);
                if d < best_dist {
                    best_dist = d;
                    best_o = i;
                }
            }
        }

        let mut merged3 = Vec::with_capacity(ring3.len() + h3.len() + 2);
        let mut merged2 = Vec::with_capacity(ring2.len() + h2.len() + 2);
        merged3.extend_from_slice(&ring3[..=best_o]);
        merged2.extend_from_slice(&ring2[..=best_o]);
        for k in 0..=h3.len() {
            let idx = (h_idx + k) % h3.len();
            merged3.push(h3[idx]);
            merged2.push(h2[idx]);
        }
        merged3.extend_from_slice(&ring3[best_o..]);
        merged2.extend_from_slice(&ring2[best_o..]);
        ring3 = merged3;
        ring2 = merged2;
    }

    // Ear clipping on merged 2D ring.
    let mut indices: Vec<usize> = (0..ring2.len()).collect();
    let mut guard = indices.len().saturating_mul(indices.len()).max(16);
    while indices.len() > 3 && guard > 0 {
        guard -= 1;
        let len = indices.len();
        let mut clipped = false;
        for i in 0..len {
            let prev = indices[(i + len - 1) % len];
            let curr = indices[i];
            let next = indices[(i + 1) % len];
            let (a, b, c) = (ring2[prev], ring2[curr], ring2[next]);
            if orient2d(a, b, c) <= 1e-12 {
                continue;
            }
            let any_inside = indices.iter().any(|&k| {
                if k == prev || k == curr || k == next {
                    return false;
                }
                let p = ring2[k];
                if same_pt_2d(p, a) || same_pt_2d(p, b) || same_pt_2d(p, c) {
                    return false;
                }
                point_in_triangle_2d(p, a, b, c)
            });
            if !any_inside {
                out_tris.push([ring3[prev], ring3[curr], ring3[next]]);
                indices.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if indices.len() == 3 {
        out_tris.push([ring3[indices[0]], ring3[indices[1]], ring3[indices[2]]]);
    }
}

fn signed_area_2d(pts: &[[f64; 2]]) -> f64 {
    let mut area = 0.0;
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        area += a[0] * b[1] - b[0] * a[1];
    }
    area * 0.5
}

fn orient2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn same_pt_2d(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() <= 1e-12 && (a[1] - b[1]).abs() <= 1e-12
}

fn point_in_triangle_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> bool {
    let o1 = orient2d(a, b, p);
    let o2 = orient2d(b, c, p);
    let o3 = orient2d(c, a, p);
    o1 >= -1e-12 && o2 >= -1e-12 && o3 >= -1e-12
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transform_point_applies_homogeneous_w_divide() {
        let mut m = IDENTITY_4X4;
        m[3] = 4.0;
        m[7] = 6.0;
        m[11] = 2.0;
        m[15] = 2.0;
        let p = transform_point(&m, Vector3::new(2.0, 4.0, 6.0));
        assert!((p[0] - 3.0).abs() < 1e-9);
        assert!((p[1] - 5.0).abs() < 1e-9);
        assert!((p[2] - 4.0).abs() < 1e-9);
    }

    #[test]
    fn concave_polygon_triangulation_avoids_exterior_triangles() {
        // L-shaped concave polygon in XY plane (area = 3.0).
        let l_shape = vec![
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
        ];
        let mut tris = Vec::new();
        triangulate_polygon_3d(&l_shape, &[], &mut tris);
        assert_eq!(tris.len(), 4);
        let total_area: f64 = tris
            .iter()
            .map(|t| {
                0.5 * ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                    - (t[1][1] - t[0][1]) * (t[2][0] - t[0][0]))
                    .abs()
            })
            .sum();
        assert!((total_area - 3.0).abs() < 1e-9);
        // No triangle centroid may lie in the missing upper-right quadrant (x > 1, y > 1).
        for t in &tris {
            let cx = (t[0][0] + t[1][0] + t[2][0]) / 3.0;
            let cy = (t[0][1] + t[1][1] + t[2][1]) / 3.0;
            assert!(!(cx > 1.0 + 1e-6 && cy > 1.0 + 1e-6));
        }
    }
}
