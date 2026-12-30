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

#[test]
fn header_units_insbase_hatch_normal_insert_spacing_dim_ticks_proxy_and_shx() {
    use acadrust::entities::extended_entity::{
        ExtendedEntity, ExtendedEntityData, ProxyEntityData,
    };
    use acadrust::entities::insert::Insert;
    use acadrust::tables::TextStyle;
    use nimer_cad_codec::{build_conversion_report, PreservationStatus};

    // 1. C1/C2/C3: metric INSUNITS, explicit flag, header metadata & extended codes (7=km, 14=dm).
    let mut doc = CadDocument::with_version(DxfVersion::AC1027);
    doc.header.insertion_units = 5; // cm
    doc.header.measurement = 1;
    doc.header.linear_unit_format = 2;
    doc.header.model_space_insertion_base = Vector3::new(100.0, 200.0, 0.0);
    doc.header.model_space_extents_min = Vector3::new(-10.0, -20.0, 0.0);
    doc.header.model_space_extents_max = Vector3::new(500.0, 300.0, 50.0);
    doc.header.model_space_ucs_origin = Vector3::new(1.0, 2.0, 3.0);

    // 2. Israeli 7-bit SHX font style (MORAN_M, backward=true)
    let mut moran = TextStyle::new("STYLE_A");
    moran.font_file = "MORAN_M".to_string();
    moran.flags.backward = true;
    doc.text_styles.add(moran).unwrap();

    let mut shx_text = Text::with_value("p/ tufk", Vector3::new(1.0, 1.0, 0.0));
    shx_text.style = "STYLE_A".to_string();
    shx_text.generation_flags = 2;
    doc.add_entity(EntityType::Text(shx_text)).unwrap();

    // 3. C4: Insert array spacings
    let mut ins = Insert::new("CHAIR", Vector3::new(10.0, 20.0, 0.0));
    ins.column_count = 3;
    ins.row_count = 2;
    ins.column_spacing = 1.5;
    ins.row_spacing = 2.5;
    doc.add_entity(EntityType::Insert(ins)).unwrap();

    // 4. C6: Hatch normal
    let mut hatch = Hatch::new();
    hatch.normal = Vector3::new(0.0, 0.0, -1.0);
    doc.add_entity(EntityType::Hatch(Box::new(hatch))).unwrap();

    // 5. C7: Dimension with 45-degree tick marks in *D2 block + insertion rotation/offset.
    //    Ticks have |dot(dir, u)| = 0.707 and MUST NOT be chosen as extension lines.
    let mut br = BlockRecord::new("*D2");
    let br_h = Handle::new(0x0D02);
    br.handle = br_h;
    doc.block_records.add(br).unwrap();
    let add_blk_line = |doc: &mut CadDocument, x0: f64, y0: f64, x1: f64, y1: f64| {
        let mut ln = Line::from_coords(x0, y0, 0.0, x1, y1, 0.0);
        ln.common.owner_handle = br_h;
        doc.add_entity(EntityType::Line(ln)).unwrap();
    };
    // Baseline in block local coords: (0, 10) -> (40, 10)
    add_blk_line(&mut doc, 0.0, 10.0, 40.0, 10.0);
    // True perpendicular extension lines: x=0 and x=40 going down to y=0
    add_blk_line(&mut doc, 0.0, 0.0, 0.0, 12.0);
    add_blk_line(&mut doc, 40.0, 0.0, 40.0, 12.0);
    // 45-degree tick marks at baseline ends (would reach y=15 if mistakenly picked)
    add_blk_line(&mut doc, -5.0, 5.0, 5.0, 15.0);
    add_blk_line(&mut doc, 35.0, 5.0, 45.0, 15.0);

    let mut dim_tick = DimensionLinear::new(Vector3::ZERO, Vector3::ZERO);
    dim_tick.base.block_name = "*D2".to_string();
    dim_tick.base.definition_point = Vector3::new(100.0, 110.0, 0.0);
    dim_tick.base.insertion_point = Vector3::new(100.0, 100.0, 0.0);
    doc.add_entity(EntityType::Dimension(Box::new(Dimension::Linear(dim_tick))))
        .unwrap();

    // Dimension with explicit non-zero first/second points must NOT invoke *D2 fallback.
    let mut dim_explicit =
        DimensionLinear::new(Vector3::new(2.0, 3.0, 0.0), Vector3::new(8.0, 3.0, 0.0));
    dim_explicit.base.block_name = "*D2".to_string();
    doc.add_entity(EntityType::Dimension(Box::new(Dimension::Linear(
        dim_explicit,
    ))))
    .unwrap();

    // 6. C9: DXF-style ExtendedEntityData::Proxy with graphics stored in proxy.graphics (not common.graphic_data)
    let raw_pg = CheckedProxyGraphics {
        records: vec![CheckedProxyGraphicRecord::Command(
            ProxyGraphicCommand::Polyline(vec![
                Vector3::new(1.0, 2.0, 0.0),
                Vector3::new(5.0, 2.0, 0.0),
            ]),
        )],
    }
    .encode_checked()
    .unwrap();
    let proxy = ProxyEntityData {
        proxy_id: 498,
        class_id: 500,
        dxf_subclass: String::new(),
        version: 0,
        dwg_version: 0,
        maintenance_version: 0,
        from_dxf: true,
        graphics: acadrust::objects::ProxyPayload::from_bytes(&raw_pg),
        payload: acadrust::objects::ProxyPayload::from_bytes(&[]),
        text_payload: acadrust::objects::ProxyPayload::from_bytes(&[]),
        object_ids: Vec::new(),
        dxf_data: Vec::new(),
    };
    let proxy_ent = EntityType::Extended(Box::new(ExtendedEntity {
        common: Default::default(),
        data: ExtendedEntityData::Proxy(proxy),
    }));
    doc.add_entity(proxy_ent).unwrap();

    // Export canonical envelope
    let env = export_canonical_document(&doc, "AC1027");
    assert_eq!(env.units, "cm");
    assert!(env.units_explicit);
    assert_eq!(env.header_insunits, 5);
    assert_eq!(env.header_measurement, 1);
    assert_eq!(env.header_lunits, 2);
    assert_eq!(env.insbase, [100.0, 200.0, 0.0]);
    assert_eq!(env.extmin, [-10.0, -20.0, 0.0]);
    assert_eq!(env.extmax, [500.0, 300.0, 50.0]);
    assert_eq!(env.ucsorg, [1.0, 2.0, 3.0]);

    // Check SHX decoded text + preserved raw_value + untouched CadDocument
    let (decoded_val, raw_val) = env
        .drafting
        .iter()
        .find_map(|e| match &e.geometry {
            CanonicalGeometry::Text {
                value, raw_value, ..
            } => Some((value.clone(), raw_value.clone())),
            _ => None,
        })
        .unwrap();
    assert_eq!(decoded_val, "פ. אוכל");
    assert_eq!(raw_val.as_deref(), Some("p/ tufk"));
    let doc_raw = doc
        .entities()
        .find_map(|e| match e {
            EntityType::Text(t) => Some(t.value.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(doc_raw, "p/ tufk");

    // Check C4 insert spacing
    let spacings = env
        .drafting
        .iter()
        .find_map(|e| match &e.geometry {
            CanonicalGeometry::BlockInsert {
                column_spacing,
                row_spacing,
                ..
            } => Some((*column_spacing, *row_spacing)),
            _ => None,
        })
        .unwrap();
    assert_eq!(spacings, (1.5, 2.5));

    // Check C6 hatch normal
    let h_norm = env
        .drafting
        .iter()
        .find_map(|e| match &e.geometry {
            CanonicalGeometry::Hatch { normal, .. } => Some(*normal),
            _ => None,
        })
        .unwrap();
    assert_eq!(h_norm, [0.0, 0.0, -1.0]);

    // Check C7 dimension endpoints: shifted by insertion_point (100,100) and NOT polluted by 45-deg ticks
    let dims: Vec<_> = env
        .drafting
        .iter()
        .filter_map(|e| match &e.geometry {
            CanonicalGeometry::Dimension {
                evaluated_p1,
                evaluated_p2,
                ..
            } => Some((*evaluated_p1, *evaluated_p2)),
            _ => None,
        })
        .collect();
    assert_eq!(dims.len(), 2);
    assert_eq!(dims[0].0, Some([100.0, 100.0, 0.0]));
    assert_eq!(dims[0].1, Some([140.0, 100.0, 0.0]));
    assert_eq!(dims[1].0, None);
    assert_eq!(dims[1].1, None);

    // Check C9 proxy graphics extracted from ExtendedEntityData::Proxy
    let proxy_lines = env
        .drafting
        .iter()
        .find_map(|e| match &e.geometry {
            CanonicalGeometry::UnknownOpaque { proxy_lines, .. } => Some(proxy_lines.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(proxy_lines.len(), 1);
    assert_eq!(proxy_lines[0], [[1.0, 2.0, 0.0], [5.0, 2.0, 0.0]]);

    // Check C8 report: DWG->DXF opaque entity WITH proxy graphics is Approximated, not Lost
    let rep = build_conversion_report(
        &doc,
        CadFormat::Dwg,
        DxfVersion::AC1027,
        CadFormat::Dxf,
        DxfVersion::AC1027,
    );
    assert!(
        rep.items
            .iter()
            .any(|i| i.status == PreservationStatus::Approximated
                && i.message_en.contains("graphics were preserved")),
        "expected Approximated status for proxy with graphics: {:?}",
        rep.items
    );

    // Check extended INSUNITS codes (7=km, 14=dm) and implicit units_explicit=false
    doc.header.insertion_units = 7;
    assert_eq!(export_canonical_document(&doc, "AC1027").units, "km");
    doc.header.insertion_units = 14;
    assert_eq!(export_canonical_document(&doc, "AC1027").units, "dm");
    doc.header.insertion_units = 0;
    doc.header.measurement = 1;
    let implicit = export_canonical_document(&doc, "AC1027");
    assert_eq!(implicit.units, "mm");
    assert!(!implicit.units_explicit);
}

#[test]
fn israeli_codepages_visual_hebrew_and_unitless_cm_inference() {
    use acadrust::io::dxf::code_page::{
        code_page_is_faithful, dwg_code_page_index, encoding_from_code_page,
    };

    // DOS862 / CP862 exact table with Israeli CAD 0x9E -> ±
    let dos862 = encoding_from_code_page("DOS862").expect("DOS862 encoding");
    assert_eq!(dos862.name(), "CP862");
    assert_eq!(dwg_code_page_index("DOS862"), 34);
    assert!(code_page_is_faithful("DOS862"));
    let (decoded, _, err) = dos862.decode(&[0x8E, 0x8E, 0x83, 0x20, 0x9E, b'0', b'.', b'0', b'0']);
    assert!(!err);
    assert_eq!(decoded.as_ref(), "ממד ±0.00");

    // Hebrew code page aliases
    assert_eq!(
        encoding_from_code_page("CP1255").unwrap().name(),
        "windows-1255"
    );
    assert_eq!(
        encoding_from_code_page("ISO-8859-8").unwrap().name(),
        "ISO-8859-8"
    );

    // Visual-order Hebrew & double-apostrophe normalization + unitless Israeli cm inference
    let mut doc = CadDocument::with_version(DxfVersion::AC1027);
    doc.header.insertion_units = 0;
    doc.header.measurement = 1;
    doc.header.code_page = "DOS862".to_string();

    let mut style = acadrust::tables::TextStyle::new("HEB");
    style.font_file = "hebtxt.shx".to_string();
    doc.text_styles.add(style).unwrap();

    // Building-scale walls in centimetres (400 cm x 300 cm room)
    doc.add_entity(EntityType::Line(Line::from_coords(
        0.0, 0.0, 0.0, 400.0, 0.0, 0.0,
    )))
    .unwrap();
    doc.add_entity(EntityType::Line(Line::from_coords(
        400.0, 0.0, 0.0, 400.0, 300.0, 0.0,
    )))
    .unwrap();
    let mut t = Text::new();
    t.value = "ד''ממ".to_string();
    t.insertion_point = Vector3::new(150.0, 150.0, 0.0);
    t.height = 20.0;
    t.style = "HEB".to_string();
    doc.add_entity(EntityType::Text(t)).unwrap();

    let mut t2 = Text::new();
    t2.value = "בוטר רדח".to_string();
    t2.insertion_point = Vector3::new(150.0, 220.0, 0.0);
    t2.height = 20.0;
    t2.style = "HEB".to_string();
    doc.add_entity(EntityType::Text(t2)).unwrap();

    let env = export_canonical_document(&doc, "AC1027");
    assert_eq!(env.units, "cm");
    assert!(!env.units_explicit);

    let texts: Vec<String> = env
        .drafting
        .iter()
        .filter_map(|e| match &e.geometry {
            CanonicalGeometry::Text { value, .. } => Some(value.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.contains(&"ממ\"ד".to_string()), "got texts: {texts:?}");
    assert!(
        texts.contains(&"חדר רטוב".to_string()),
        "got texts: {texts:?}"
    );
}
