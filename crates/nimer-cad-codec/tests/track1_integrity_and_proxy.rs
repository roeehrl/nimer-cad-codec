//! Synthetic unit and round-trip tests covering bit-reader desync reporting,
//! version integrity (AC18/AC21/AC27/AC32), hatch polyline bulge preservation,
//! proxy-graphics metafile extraction, dimension `dimlfac` / `*D` block evaluation,
//! mesh faces, and Text/MText `normal` / `backward` exports.

use std::io::Cursor;

use acadrust::entities::dimension::{Dimension, DimensionLinear};
use acadrust::entities::hatch::{
    BoundaryEdge, BoundaryPath, BoundaryPathFlags, Hatch, PolylineEdge,
};
use acadrust::entities::mesh::{Mesh, MeshFace};
use acadrust::entities::proxy_graphics::{
    CheckedProxyGraphicRecord, CheckedProxyGraphics, ProxyGraphicCommand, ProxyGraphics,
    ProxyLegacyText, ProxyLwPolyline, ProxyUnicodeText, MAX_PROXY_GRAPHICS_BYTES,
    MAX_PROXY_GRAPHICS_RECORDS, MAX_PROXY_TRANSFORM_DEPTH,
};
use acadrust::entities::text::Text;
use acadrust::entities::unknown_entity::UnknownEntity;
use acadrust::entities::{EntityType, Line, MText, Point};
use acadrust::io::dwg::dwg_stream_readers::bit_reader::DwgBitReader;
use acadrust::io::dwg::DwgVersion;
use acadrust::io::dxf::code_page::encoding_from_code_page;
use acadrust::notification::NotificationType;
use acadrust::tables::{BlockRecord, DimStyle};
use acadrust::xdata::{ExtendedDataRecord, XDataValue};
use acadrust::{CadDocument, DwgReader, DwgWriter, DxfVersion, Handle, Vector3};
use nimer_cad_codec::{
    build_document_report, export_canonical_document, CadFormat, CanonicalGeometry,
};

#[test]
fn bit_reader_desync_records_offsets_and_surfaces_in_file_report() {
    // Prefix pattern: 0b11 (BL desync), 0b11 (BD desync), 0b11 (try_BL -> None), 0b10 (BL -> 0)
    let mut reader = DwgBitReader::new(vec![0xFE], DwgVersion::AC24, DxfVersion::AC1024);
    assert_eq!(reader.read_bit_long(), 0);
    assert_eq!(reader.read_bit_double(), 0.0);
    assert_eq!(reader.try_read_bit_long(), None);
    assert_eq!(reader.read_bit_long(), 0);
    assert_eq!(reader.bit_desync_count(), 3);
    assert_eq!(reader.bit_desync_offsets(), &[0, 2, 4]);

    let mut doc = CadDocument::with_version(DxfVersion::AC1024);
    doc.notifications.notify(
        NotificationType::Warning,
        "bit desync: 3 invalid 0b11 prefix(es) in record handle 0x2A (first at bit 0)",
    );
    let report = build_document_report(&doc, CadFormat::Dwg, DxfVersion::AC1024, "read");
    assert!(
        report.warnings.iter().any(|w| w.code == "bit_desync"),
        "expected bit_desync warning in FileReport, got {:?}",
        report.warnings
    );
}

#[test]
fn dwg_roundtrip_ac18_ac21_ac27_ac32_versions_and_checksums() {
    for (ver, expected_dwg) in [
        (DxfVersion::AC1018, DwgVersion::AC18),
        (DxfVersion::AC1021, DwgVersion::AC21),
        (DxfVersion::AC1027, DwgVersion::AC27),
        (DxfVersion::AC1032, DwgVersion::AC32),
    ] {
        assert_eq!(DwgVersion::from_dxf_version(ver).unwrap(), expected_dwg);
        let mut doc = CadDocument::with_version(ver);
        for i in 0..40 {
            let x = i as f64 * 10.0;
            doc.add_entity(EntityType::Line(Line::from_coords(
                x,
                0.0,
                0.0,
                x + 5.0,
                12.5,
                0.0,
            )))
            .unwrap();
        }
        let bytes = DwgWriter::write_to_vec(&doc).unwrap();
        let reloaded = DwgReader::from_stream(Cursor::new(bytes)).read().unwrap();
        assert_eq!(reloaded.version, ver);
        assert_eq!(
            reloaded.entity_count(),
            40,
            "round-trip entity count mismatch for {ver:?}"
        );
        let checksum_mismatches: Vec<_> = reloaded
            .notifications
            .iter()
            .filter(|n| n.message.to_ascii_lowercase().contains("checksum mismatch"))
            .collect();
        assert!(
            checksum_mismatches.is_empty(),
            "unexpected checksum mismatch for {ver:?}: {checksum_mismatches:?}"
        );
    }
}

#[test]
fn hatch_non_polyline_path_preserves_polyline_bulge_arcs() {
    let mut hatch = Hatch::new();
    let mut path = BoundaryPath::new();
    // Deliberately omit POLYLINE flag (bit 2) so the edge-list path executes.
    path.flags = BoundaryPathFlags::EXTERNAL;
    path.edges.push(BoundaryEdge::Polyline(PolylineEdge {
        vertices: vec![
            Vector3::new(0.0, 0.0, 1.0),  // CCW semicircle bulge to (10, 0)
            Vector3::new(10.0, 0.0, 0.0), // Straight line to (10, 5)
            Vector3::new(10.0, 5.0, 0.0), // Straight line closing back to (0, 0)
        ],
        is_closed: true,
    }));
    hatch.paths.push(path);

    let mut doc = CadDocument::with_version(DxfVersion::AC1027);
    doc.add_entity(EntityType::Hatch(Box::new(hatch))).unwrap();
    let bytes = DwgWriter::write_to_vec(&doc).unwrap();
    let reloaded = DwgReader::from_stream(Cursor::new(bytes)).read().unwrap();
    let decoded_hatch = reloaded
        .entities()
        .find_map(|e| match e {
            EntityType::Hatch(h) => Some(h),
            _ => None,
        })
        .expect("hatch survived DWG round-trip");
    assert_eq!(decoded_hatch.paths.len(), 1);
    let edges = &decoded_hatch.paths[0].edges;
    assert_eq!(edges.len(), 3, "closed 3-vertex polyline must emit 3 edges");
    match &edges[0] {
        BoundaryEdge::CircularArc(arc) => {
            assert!((arc.center.x - 5.0).abs() < 1e-9);
            assert!((arc.center.y - 0.0).abs() < 1e-9);
            assert!((arc.radius - 5.0).abs() < 1e-9);
            assert!(arc.counter_clockwise);
            assert!((arc.end_angle - arc.start_angle - std::f64::consts::PI).abs() < 1e-9);
        }
        other => panic!("expected CircularArc for bulged polyline segment, got {other:?}"),
    }
    assert!(matches!(edges[1], BoundaryEdge::Line(_)));
    assert!(matches!(edges[2], BoundaryEdge::Line(_)));
}

#[test]
fn proxy_graphics_raises_limits_and_extracts_full_primitives_with_transforms() {
    assert_eq!(MAX_PROXY_GRAPHICS_BYTES, 64 << 20);
    assert_eq!(MAX_PROXY_GRAPHICS_RECORDS, 1_000_000);
    assert_eq!(MAX_PROXY_TRANSFORM_DEPTH, 64);

    // Translation (+10, +20, +30) in row-major 4x4 matrix.
    let translate = [
        1.0, 0.0, 0.0, 10.0, //
        0.0, 1.0, 0.0, 20.0, //
        0.0, 0.0, 1.0, 30.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    let inner_translate = [
        1.0, 0.0, 0.0, 5.0, //
        0.0, 1.0, 0.0, -2.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ];
    let legacy_enc = encoding_from_code_page("ANSI_1255").unwrap();
    let legacy_bytes = acadrust::io::dxf::code_page::encode_legacy_string("שלום", legacy_enc);

    let checked = CheckedProxyGraphics {
        records: vec![
            CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::PushTransform(translate)),
            CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::PushTransform(inner_translate)),
            CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::Polyline(vec![
                Vector3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            ])),
            CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::PopTransform),
            // Unknown opcode should be skipped without aborting extraction.
            CheckedProxyGraphicRecord::Unknown {
                record_type: 999,
                data: vec![1, 2, 3, 4],
            },
            // LwPolyline with a semicircle bulge.
            CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::LwPolyline(Box::new(
                ProxyLwPolyline {
                    flags: 0,
                    const_width: None,
                    elevation: None,
                    thickness: None,
                    extrusion: None,
                    points: vec![[0.0, 0.0], [4.0, 0.0]],
                    bulges: vec![1.0, 0.0],
                    vertex_ids: Vec::new(),
                    widths: Vec::new(),
                },
            ))),
            // 2x2 Mesh quad.
            CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::Mesh {
                rows: 2,
                columns: 2,
                vertices: vec![
                    Vector3::new(0.0, 0.0, 0.0),
                    Vector3::new(2.0, 0.0, 0.0),
                    Vector3::new(0.0, 2.0, 0.0),
                    Vector3::new(2.0, 2.0, 0.0),
                ],
                traits: Vec::new(),
            }),
            // Shell face with an outer square and a negative hole loop.
            CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::Shell {
                vertices: vec![
                    Vector3::new(0.0, 0.0, 0.0),
                    Vector3::new(10.0, 0.0, 0.0),
                    Vector3::new(10.0, 10.0, 0.0),
                    Vector3::new(0.0, 10.0, 0.0),
                    Vector3::new(3.0, 3.0, 0.0),
                    Vector3::new(7.0, 3.0, 0.0),
                    Vector3::new(7.0, 7.0, 0.0),
                    Vector3::new(3.0, 7.0, 0.0),
                ],
                face_list: vec![4, 0, 1, 2, 3, -4, 4, 5, 6, 7],
                traits: Vec::new(),
            }),
            CheckedProxyGraphicRecord::UnicodeText(ProxyUnicodeText {
                position: Vector3::new(1.0, 2.0, 3.0),
                normal: Vector3::UNIT_Z,
                direction: Vector3::UNIT_X,
                height: 2.5,
                width_factor: 1.0,
                oblique_angle: 0.0,
                text: "PROXY_U16".to_string(),
            }),
            CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::LegacyText(Box::new(
                ProxyLegacyText {
                    position: Vector3::new(0.0, 0.0, 0.0),
                    normal: Vector3::UNIT_Z,
                    direction: Vector3::UNIT_Y,
                    text: legacy_bytes,
                    height: 3.0,
                    width_factor: 1.0,
                    oblique_angle: 0.0,
                    styling: None,
                },
            ))),
            CheckedProxyGraphicRecord::Command(ProxyGraphicCommand::PopTransform),
        ],
    };

    let mut raw = checked.encode_checked().unwrap();
    // Append trailing alignment padding bytes after declared total_size.
    raw.extend_from_slice(&[0, 0, 0, 0]);

    let extracted = ProxyGraphics::extract_geometry(&raw, legacy_enc);
    assert_eq!(extracted.skipped_records, 1);
    // Nested transform (10+5, 20-2, 30+0) -> (15, 18, 30) to (16, 18, 30).
    assert_eq!(extracted.lines[0], [[15.0, 18.0, 30.0], [16.0, 18.0, 30.0]]);
    // LwPolyline bulge produced multiple tessellated segments.
    assert!(extracted.lines.len() >= 10);
    // Mesh (1 quad = 2 tris) + Shell with hole (>= 6 tris) => >= 8 triangles.
    assert!(extracted.polygons.len() >= 2);
    assert!(extracted.triangles.len() >= 8);
    assert_eq!(extracted.texts.len(), 2);
    assert_eq!(extracted.texts[0].text, "PROXY_U16");
    assert_eq!(extracted.texts[0].position, [11.0, 22.0, 33.0]);
    assert_eq!(extracted.texts[1].text, "שלום");
    assert_eq!(extracted.texts[1].position, [10.0, 20.0, 30.0]);
    assert!((extracted.texts[1].rotation_rad - std::f64::consts::FRAC_PI_2).abs() < 1e-9);

    // Export both an UnknownEntity and a regular Line carrying graphic_data.
    let mut doc = CadDocument::with_version(DxfVersion::AC1024);
    doc.header.code_page = "ANSI_1255".to_string();

    let mut unk = UnknownEntity::new("CUSTOM_PROXY");
    unk.common.graphic_data = Some(raw.clone());
    doc.add_entity(EntityType::Unknown(unk)).unwrap();

    let mut line = Line::from_coords(0.0, 0.0, 0.0, 5.0, 0.0, 0.0);
    line.common.graphic_data = Some(raw);
    doc.add_entity(EntityType::Line(line)).unwrap();

    let env = export_canonical_document(&doc, "AC1024");
    let unk_ent = env
        .drafting
        .iter()
        .find(|e| e.entity_type == "CUSTOM_PROXY")
        .unwrap();
    match &unk_ent.geometry {
        CanonicalGeometry::UnknownOpaque {
            proxy_lines,
            proxy_polygons,
            proxy_triangles,
            proxy_texts,
            ..
        } => {
            assert!(!proxy_lines.is_empty());
            assert!(!proxy_polygons.is_empty());
            assert!(!proxy_triangles.is_empty());
            assert_eq!(proxy_texts.len(), 2);
        }
        other => panic!("expected UnknownOpaque, got {other:?}"),
    }

    let line_ent = env
        .drafting
        .iter()
        .find(|e| matches!(e.geometry, CanonicalGeometry::Line { .. }))
        .unwrap();
    assert!(!line_ent.proxy_lines.is_empty());
    assert!(!line_ent.proxy_polygons.is_empty());
    assert!(!line_ent.proxy_triangles.is_empty());
    assert_eq!(line_ent.proxy_texts.len(), 2);
}

#[test]
fn canonical_exports_dimension_dimlfac_block_endpoints_text_normal_backward_and_mesh_faces() {
    let mut doc = CadDocument::with_version(DxfVersion::AC1027);
    doc.header.dim_linear_scale = 2.0;

    let mut style = DimStyle::new("METRIC_100");
    style.dimlfac = 5.0;
    doc.dim_styles.add(style).unwrap();

    // Anonymous *D1 dimension block with extension lines and dimension line.
    let mut br = BlockRecord::new("*D1");
    let br_handle = Handle::new(0x0D01);
    br.handle = br_handle;
    doc.block_records.add(br).unwrap();

    let mut dim_line = Line::from_coords(10.0, 20.0, 0.0, 50.0, 20.0, 0.0);
    dim_line.common.owner_handle = br_handle;
    doc.add_entity(EntityType::Line(dim_line)).unwrap();

    let mut ext1 = Line::from_coords(10.0, 0.0, 0.0, 10.0, 22.0, 0.0);
    ext1.common.owner_handle = br_handle;
    doc.add_entity(EntityType::Line(ext1)).unwrap();

    let mut ext2 = Line::from_coords(50.0, 2.0, 0.0, 50.0, 22.0, 0.0);
    ext2.common.owner_handle = br_handle;
    doc.add_entity(EntityType::Line(ext2)).unwrap();

    let mut def_pt = Point::from_coords(10.0, 20.0, 0.0);
    def_pt.common.layer = "Defpoints".to_string();
    def_pt.common.owner_handle = br_handle;
    doc.add_entity(EntityType::Point(def_pt)).unwrap();

    // Dimension with zero first/second points and XDATA DSTYLE override 144 -> 10.0.
    let mut dim = DimensionLinear::new(Vector3::ZERO, Vector3::ZERO);
    dim.base.block_name = "*D1".to_string();
    dim.base.style_name = "METRIC_100".to_string();
    dim.base.definition_point = Vector3::new(10.0, 20.0, 0.0);
    dim.base.normal = Vector3::new(0.0, 1.0, 0.0);
    let mut xrec = ExtendedDataRecord::new("ACAD");
    xrec.values.push(XDataValue::String("DSTYLE".to_string()));
    xrec.values.push(XDataValue::ControlString("{".to_string()));
    xrec.values.push(XDataValue::Integer16(144));
    xrec.values.push(XDataValue::Real(10.0));
    xrec.values.push(XDataValue::ControlString("}".to_string()));
    dim.base.common.extended_data.upsert_record(xrec);
    doc.add_entity(EntityType::Dimension(Box::new(Dimension::Linear(dim))))
        .unwrap();

    // Second dimension using style dimlfac (5.0).
    let mut dim_style =
        DimensionLinear::new(Vector3::new(0.0, 0.0, 0.0), Vector3::new(4.0, 0.0, 0.0));
    dim_style.base.style_name = "METRIC_100".to_string();
    doc.add_entity(EntityType::Dimension(Box::new(Dimension::Linear(
        dim_style,
    ))))
    .unwrap();

    // Third dimension falling back to header dim_linear_scale (2.0).
    let mut dim_hdr =
        DimensionLinear::new(Vector3::new(0.0, 0.0, 0.0), Vector3::new(4.0, 0.0, 0.0));
    dim_hdr.base.style_name = "NO_SUCH_STYLE".to_string();
    doc.add_entity(EntityType::Dimension(Box::new(Dimension::Linear(dim_hdr))))
        .unwrap();

    // Text with non-default normal and backward bit set (generation_flags = 2).
    let mut text = Text::with_value("MIRRORED", Vector3::new(1.0, 2.0, 0.0));
    text.normal = Vector3::new(0.0, 0.0, -1.0);
    text.generation_flags = 2;
    doc.add_entity(EntityType::Text(text)).unwrap();

    // MText with non-default normal.
    let mut mtext = MText::with_value("MULTI", Vector3::new(3.0, 4.0, 0.0));
    mtext.normal = Vector3::new(1.0, 0.0, 0.0);
    doc.add_entity(EntityType::MText(Box::new(mtext))).unwrap();

    // Mesh with explicit face indices.
    let mut mesh = Mesh::new();
    mesh.vertices = vec![
        Vector3::new(0.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(1.0, 1.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    ];
    mesh.faces = vec![MeshFace::new(vec![0, 1, 2, 3])];
    doc.add_entity(EntityType::Mesh(mesh)).unwrap();

    let env = export_canonical_document(&doc, "AC1027");
    let dims: Vec<_> = env
        .drafting
        .iter()
        .filter_map(|e| match &e.geometry {
            CanonicalGeometry::Dimension {
                dimlfac,
                normal,
                evaluated_p1,
                evaluated_p2,
                evaluated_dim_line_point,
                ..
            } => Some((
                *dimlfac,
                *normal,
                *evaluated_p1,
                *evaluated_p2,
                *evaluated_dim_line_point,
            )),
            _ => None,
        })
        .collect();
    assert_eq!(dims.len(), 3);
    assert_eq!(dims[0].0, 10.0);
    assert_eq!(dims[0].1, [0.0, 1.0, 0.0]);
    assert_eq!(dims[0].2, Some([10.0, 0.0, 0.0]));
    assert_eq!(dims[0].3, Some([50.0, 2.0, 0.0]));
    assert_eq!(dims[0].4, Some([30.0, 20.0, 0.0]));
    assert_eq!(dims[1].0, 5.0);
    assert_eq!(dims[2].0, 2.0);

    let txt = env
        .drafting
        .iter()
        .find_map(|e| match &e.geometry {
            CanonicalGeometry::Text {
                normal, backward, ..
            } => Some((*normal, *backward)),
            _ => None,
        })
        .unwrap();
    assert_eq!(txt, ([0.0, 0.0, -1.0], true));

    let mtxt = env
        .drafting
        .iter()
        .find_map(|e| match &e.geometry {
            CanonicalGeometry::MText {
                normal, backward, ..
            } => Some((*normal, *backward)),
            _ => None,
        })
        .unwrap();
    assert_eq!(mtxt, ([1.0, 0.0, 0.0], false));

    let faces = env
        .drafting
        .iter()
        .find_map(|e| match &e.geometry {
            CanonicalGeometry::Mesh { faces, .. } => Some(faces.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(faces, vec![vec![0, 1, 2, 3]]);
}
