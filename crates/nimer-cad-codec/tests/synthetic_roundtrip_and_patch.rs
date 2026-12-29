//! 100% synthetic integration, round-trip, Hebrew encoding, and differential patching tests.
//!
//! Zero external `.dwg` or `.dxf` files are stored in the repository; every test drawing
//! is constructed in memory by Rust code.

use acadrust::entities::acis::primitives::build_box;
use acadrust::entities::dimension::{Dimension, DimensionLinear};
use acadrust::entities::hatch::{BoundaryEdge, BoundaryPath, BoundaryPathFlags, Hatch, LineEdge};
use acadrust::entities::solid3d::{Solid3D, Wire};
use acadrust::entities::surface::{Surface, SurfaceKind};
use acadrust::entities::unknown_entity::UnknownEntity;
use acadrust::entities::{
    Arc, AttributeDefinition, AttributeEntity, Circle, Ellipse, EntityType, GridFlags, Insert,
    Line, LwPolyline, LwVertex, MText, Point, Spline, Text, Viewport, ViewportStatusFlags,
};
use acadrust::xdata::{ExtendedDataRecord, XDataValue};
use acadrust::{
    AppId, BlockRecord, CadDocument, Color, DwgWriter, DxfVersion, DxfWriter, Handle, Layer,
    Vector2, Vector3,
};

use nimer_cad_codec::{
    apply_patch_and_verify, diff_documents, CadFormat, CanonicalGeometry, CodecError,
    CompactEntityRecord, LosslessDrawing, PatchOp, PatchRequest, PreservationStatus,
};

/// Build a rich synthetic architectural drawing in memory for a given `DxfVersion`.
fn build_synthetic_architectural_doc(version: DxfVersion, include_hebrew: bool) -> CadDocument {
    let mut doc = CadDocument::with_version(version);
    doc.header.insertion_units = 5; // cm
    doc.header.measurement = 1; // metric
    if version < DxfVersion::AC1021 && include_hebrew {
        doc.header.code_page = "ANSI_1255".to_string();
    }

    // Register custom APPID for XDATA testing
    let _ = doc.app_ids.add(AppId::new("CUSTOM_APP_META"));

    // Layers
    let mut walls_layer = Layer::new("A-WALL");
    walls_layer.color = Color::Index(1);
    let _ = doc.layers.add(walls_layer);

    let mut openings_layer = Layer::new("A-DOOR");
    openings_layer.color = Color::Index(3);
    let _ = doc.layers.add(openings_layer);

    let mut notes_layer = Layer::new(if include_hebrew {
        "הערות"
    } else {
        "A-ANNO"
    });
    notes_layer.color = Color::Index(7);
    let _ = doc.layers.add(notes_layer);

    // Block definition ("DOOR_90") with geometry + attribute definition
    let mut door_block = BlockRecord::new("DOOR_90");
    let mut leaf = Line::from_coords(0.0, 0.0, 0.0, 0.0, 90.0, 0.0);
    leaf.common.layer = "0".to_string();
    let mut swing = Arc::from_coords(0.0, 0.0, 0.0, 90.0, 0.0, std::f64::consts::FRAC_PI_2);
    swing.common.layer = "0".to_string();
    let mut attdef = AttributeDefinition::new(
        "DOOR_TAG".to_string(),
        "Door Number".to_string(),
        "D-01".to_string(),
    );
    attdef.insertion_point = Vector3::new(15.0, 15.0, 0.0);
    attdef.height = 10.0;

    let leaf_h = doc.add_entity(EntityType::Line(leaf)).unwrap();
    let swing_h = doc.add_entity(EntityType::Arc(swing)).unwrap();
    let attdef_h = doc
        .add_entity(EntityType::AttributeDefinition(attdef))
        .unwrap();
    door_block
        .entity_handles
        .extend([leaf_h, swing_h, attdef_h]);
    // Move those 3 entities from *Model_Space into DOOR_90
    if let Some(ms) = doc.block_records.get_mut("*Model_Space") {
        ms.entity_handles
            .retain(|h| *h != leaf_h && *h != swing_h && *h != attdef_h);
    }
    doc.block_records.add(door_block).unwrap();
    let door_block_handle = doc.block_records.get("DOOR_90").unwrap().handle;
    for h in [leaf_h, swing_h, attdef_h] {
        if let Some(e) = doc.get_entity_mut(h) {
            e.common_mut().owner_handle = door_block_handle;
        }
    }

    // Wall lines with XDATA
    for i in 0..8 {
        let y = (i as f64) * 300.0;
        let mut wall = Line::from_coords(0.0, y, 0.0, 600.0, y, 0.0);
        wall.common.layer = "A-WALL".to_string();
        let mut xrec = ExtendedDataRecord::new("CUSTOM_APP_META");
        xrec.values
            .push(XDataValue::String(format!("WALL_SEG_{i}")));
        xrec.values.push(XDataValue::Real(20.0));
        wall.common.extended_data.upsert_record(xrec);
        doc.add_entity(EntityType::Line(wall)).unwrap();
    }

    // LwPolyline room boundary with bulge arc segment
    let mut room_poly = LwPolyline::new();
    room_poly.common.layer = "A-WALL".to_string();
    room_poly.is_closed = true;
    room_poly.vertices = vec![
        LwVertex::from_coords(0.0, 0.0),
        LwVertex::with_bulge(Vector2::new(400.0, 0.0), 0.25),
        LwVertex::from_coords(400.0, 320.0),
        LwVertex::from_coords(0.0, 320.0),
    ];
    doc.add_entity(EntityType::LwPolyline(room_poly)).unwrap();

    // Exact Circle, Ellipse, Spline, Point
    let mut col_circle = Circle::new();
    col_circle.common.layer = "A-WALL".to_string();
    col_circle.center = Vector3::new(200.0, 150.0, 0.0);
    col_circle.radius = 25.0;
    doc.add_entity(EntityType::Circle(col_circle)).unwrap();

    let mut arch_ellipse = Ellipse::from_center_axes(
        Vector3::new(300.0, 150.0, 0.0),
        Vector3::new(80.0, 0.0, 0.0),
        0.5,
    );
    arch_ellipse.common.layer = "A-WALL".to_string();
    doc.add_entity(EntityType::Ellipse(arch_ellipse)).unwrap();

    let mut spline = Spline::from_control_points(
        3,
        vec![
            Vector3::new(0.0, 0.0, 0.0),
            Vector3::new(100.0, 50.0, 0.0),
            Vector3::new(200.0, -30.0, 0.0),
            Vector3::new(300.0, 0.0, 0.0),
        ],
    );
    spline.common.layer = "A-WALL".to_string();
    doc.add_entity(EntityType::Spline(spline)).unwrap();

    let mut pt = Point::new();
    pt.location = Vector3::new(50.0, 50.0, 0.0);
    doc.add_entity(EntityType::Point(pt)).unwrap();

    // Hatch
    let mut hatch = Hatch::solid();
    hatch.common.layer = "A-WALL".to_string();
    let mut boundary = BoundaryPath::with_flags(BoundaryPathFlags::EXTERNAL);
    boundary.add_edge(BoundaryEdge::Line(LineEdge {
        start: Vector2::new(0.0, 0.0),
        end: Vector2::new(100.0, 0.0),
    }));
    boundary.add_edge(BoundaryEdge::Line(LineEdge {
        start: Vector2::new(100.0, 0.0),
        end: Vector2::new(100.0, 20.0),
    }));
    boundary.add_edge(BoundaryEdge::Line(LineEdge {
        start: Vector2::new(100.0, 20.0),
        end: Vector2::new(0.0, 20.0),
    }));
    boundary.add_edge(BoundaryEdge::Line(LineEdge {
        start: Vector2::new(0.0, 20.0),
        end: Vector2::new(0.0, 0.0),
    }));
    hatch.paths.push(boundary);
    doc.add_entity(EntityType::Hatch(Box::new(hatch))).unwrap();

    // Block Insert with Attribute
    let mut ins = Insert::new("DOOR_90", Vector3::new(120.0, 0.0, 0.0));
    ins.common.layer = "A-DOOR".to_string();
    let mut attrib = AttributeEntity::new(
        "DOOR_TAG".to_string(),
        if include_hebrew {
            "דלת-01".to_string()
        } else {
            "D-01".to_string()
        },
    );
    attrib.insertion_point = Vector3::new(135.0, 15.0, 0.0);
    attrib.height = 10.0;
    ins.attributes.push(attrib);
    doc.add_entity(EntityType::Insert(ins)).unwrap();

    // Linear Dimension
    let mut dim = DimensionLinear::new(Vector3::new(0.0, 0.0, 0.0), Vector3::new(600.0, 0.0, 0.0));
    dim.definition_point = Vector3::new(300.0, -40.0, 0.0);
    dim.base.common.layer = "0".to_string();
    dim.base.actual_measurement = 600.0;
    doc.add_entity(EntityType::Dimension(Box::new(Dimension::Linear(dim))))
        .unwrap();

    // Text and MText (Hebrew + English)
    let label_str = if include_hebrew {
        "תכנית קומת קרקע — ממ״ד 9.20 מ״ר"
    } else {
        "GROUND FLOOR PLAN - PROTECTED ROOM 9.20 SQM"
    };
    let mut txt = Text::with_value(label_str, Vector3::new(50.0, 250.0, 0.0));
    txt.height = 18.0;
    txt.common.layer = if include_hebrew {
        "הערות".to_string()
    } else {
        "A-ANNO".to_string()
    };
    doc.add_entity(EntityType::Text(txt)).unwrap();

    let mut mtxt = MText::new();
    mtxt.value = if include_hebrew {
        "קיר חוץ בטון 20 ס״מ\\Pגובה תקרה 2.70 מ׳".to_string()
    } else {
        "EXTERIOR CONCRETE WALL 20 CM\\PCEILING 2.70 M".to_string()
    };
    mtxt.insertion_point = Vector3::new(50.0, 200.0, 0.0);
    mtxt.height = 12.0;
    mtxt.rectangle_width = 250.0;
    doc.add_entity(EntityType::MText(Box::new(mtxt))).unwrap();

    doc
}

#[test]
fn compact_entity_record_size_is_strictly_within_budget() {
    let size = std::mem::size_of::<CompactEntityRecord>();
    assert_eq!(
        size, 56,
        "CompactEntityRecord must be 56 bytes (<= 64B budget)"
    );

    let doc = build_synthetic_architectural_doc(DxfVersion::AC1032, true);
    let dwg_bytes = DwgWriter::write_to_vec(&doc).unwrap();
    let drawing = LosslessDrawing::from_bytes(&dwg_bytes).unwrap();
    let stats = drawing.index.memory_stats();
    assert_eq!(stats.record_struct_bytes, 56);
    assert!(stats.entity_count >= 15);
    assert!(
        stats.raw_arena_bytes > 0,
        "DWG read must populate contiguous raw_arena bytes"
    );
    assert!(
        stats.avg_index_bytes_per_entity < 80.0,
        "Per-entity index overhead ({:.1}B) must remain far below 650B",
        stats.avg_index_bytes_per_entity
    );
}

#[test]
fn roundtrip_dwg_and_dxf_across_all_versions_r14_to_2018() {
    let versions = [
        DxfVersion::AC1014, // R14
        DxfVersion::AC1015, // 2000
        DxfVersion::AC1018, // 2004
        DxfVersion::AC1021, // 2007
        DxfVersion::AC1024, // 2010
        DxfVersion::AC1027, // 2013
        DxfVersion::AC1032, // 2018
    ];

    for version in versions {
        let include_hebrew = version >= DxfVersion::AC1015;
        let doc = build_synthetic_architectural_doc(version, include_hebrew);

        // 1. DWG write -> read -> write -> read -> diff
        let dwg1 = DwgWriter::write_to_vec(&doc)
            .unwrap_or_else(|e| panic!("DWG write failed for {version:?}: {e}"));
        let loaded1 = LosslessDrawing::from_bytes(&dwg1)
            .unwrap_or_else(|e| panic!("DWG read failed for {version:?}: {e}"));
        let (dwg2, report) = loaded1
            .write_same_version_bytes()
            .unwrap_or_else(|e| panic!("DWG rewrite failed for {version:?}: {e}"));
        assert_eq!(report.counts.lost, 0);
        let loaded2 = LosslessDrawing::from_bytes(&dwg2).unwrap();
        let diff = diff_documents(&loaded1.doc, &loaded2.doc);
        assert!(
            diff.identical,
            "DWG round-trip mismatch on {version:?}: {diff:#?}"
        );

        // 2. DXF write -> read -> write -> read -> diff
        let dxf1 = DxfWriter::new(&doc)
            .with_version(version)
            .write_to_vec()
            .unwrap_or_else(|e| panic!("DXF write failed for {version:?}: {e}"));
        let dxf_loaded1 = LosslessDrawing::from_bytes(&dxf1)
            .unwrap_or_else(|e| panic!("DXF read failed for {version:?}: {e}"));
        let (dxf2, _) = dxf_loaded1.write_same_version_bytes().unwrap();
        let dxf_loaded2 = LosslessDrawing::from_bytes(&dxf2).unwrap();
        let dxf_diff = diff_documents(&dxf_loaded1.doc, &dxf_loaded2.doc);
        assert!(
            dxf_diff.identical,
            "DXF round-trip mismatch on {version:?}: {dxf_diff:#?}"
        );
    }
}

#[test]
fn bugfix_viewport_beyond_limits_and_adaptive_flags_roundtrip_all_versions() {
    let versions = [
        DxfVersion::AC1015, // 2000 (the exact version where R6 found 24 files flipping true -> false!)
        DxfVersion::AC1018, // 2004
        DxfVersion::AC1021, // 2007
        DxfVersion::AC1024, // 2010
        DxfVersion::AC1027, // 2013
        DxfVersion::AC1032, // 2018
    ];

    for version in versions {
        for bits in 1..16i16 {
            let mut doc = CadDocument::with_version(version);
            let mut vp = Viewport::new();
            vp.id = 2;
            vp.center = Vector3::new(148.5, 105.0, 0.0);
            vp.width = 250.0;
            vp.height = 180.0;
            vp.view_height = 1000.0;
            vp.status = ViewportStatusFlags::default_on();
            vp.status.locked = true;
            vp.grid_flags = GridFlags::from_bits(bits);
            doc.add_entity_to_layout(EntityType::Viewport(Box::new(vp)), "Layout1")
                .unwrap();

            // DWG round-trip (and force re-encoding by clearing raw_record!)
            let dwg_bytes = DwgWriter::write_to_vec(&doc).unwrap();
            let mut loaded = LosslessDrawing::from_bytes(&dwg_bytes).unwrap();
            for e in loaded.doc.entities_mut() {
                e.common_mut().raw_record = None;
            }
            let (rewritten_dwg, _) = loaded.write_same_version_bytes().unwrap();
            let reloaded_dwg = LosslessDrawing::from_bytes(&rewritten_dwg).unwrap();
            let vp_dwg = reloaded_dwg
                .doc
                .entities()
                .find_map(|e| match e {
                    EntityType::Viewport(v) if (v.width - 250.0).abs() < 1e-6 => Some(v),
                    _ => None,
                })
                .expect("Viewport preserved in DWG");
            assert_eq!(
                vp_dwg.grid_flags.to_bits(),
                bits,
                "DWG {version:?} lost viewport grid_flags bits={bits}"
            );
            assert_eq!(vp_dwg.grid_flags.beyond_limits, (bits & 1) != 0);
            assert_eq!(vp_dwg.grid_flags.adaptive, (bits & 2) != 0);

            // DXF round-trip
            let (dxf_bytes, _) = loaded.convert_to_bytes(CadFormat::Dxf, version).unwrap();
            let reloaded_dxf = LosslessDrawing::from_bytes(&dxf_bytes).unwrap();
            let vp_dxf = reloaded_dxf
                .doc
                .entities()
                .find_map(|e| match e {
                    EntityType::Viewport(v) if (v.width - 250.0).abs() < 1e-6 => Some(v),
                    _ => None,
                })
                .expect("Viewport preserved in DXF");
            assert_eq!(
                vp_dxf.grid_flags.to_bits(),
                bits,
                "DXF {version:?} lost viewport grid_flags bits={bits}"
            );
        }
    }
}

#[test]
fn bugfix_solid3d_wireframe_point_and_acis_payload_preserved_all_versions() {
    let versions = [
        DxfVersion::AC1015, // SAT v1
        DxfVersion::AC1018, // SAB v2 inline
        DxfVersion::AC1021, // SAB v2 inline R2007
        DxfVersion::AC1024, // SAB v2 inline R2010
        DxfVersion::AC1027, // AcDsPrototype_1b R2013
        DxfVersion::AC1032, // AcDsPrototype_1b R2018 (exact R6 failure case!)
    ];

    let sat_box = build_box([10.0, 20.0, 30.0], 50.0, 40.0, 30.0).to_sat_string();

    for version in versions {
        let mut doc = CadDocument::with_version(version);
        let mut solid = Solid3D::from_sat(&sat_box);
        let anchor = Vector3::new(10.123456789, 20.987654321, 30.555555555);
        solid.point_of_reference = anchor;
        solid.acis_data.wireframe_data_present = true;
        solid.acis_data.wireframe_point_present = true;
        solid.acis_data.wireframe_isolines = 4;
        solid.acis_data.wireframe_isoline_present = true;
        let wire = Wire {
            points: vec![
                Vector3::new(-15.0, 0.0, 15.0),
                Vector3::new(35.0, 0.0, 15.0),
            ],
            ..Default::default()
        };
        solid.wires.push(wire);
        doc.add_entity(EntityType::Solid3D(solid)).unwrap();

        // Write initial native-like DWG
        let dwg1 = DwgWriter::write_to_vec(&doc).unwrap();
        let loaded1 = LosslessDrawing::from_bytes(&dwg1).unwrap();

        // Verify initial read preserved wireframe_point_present and exact point_of_reference
        let s1 = loaded1
            .doc
            .entities()
            .find_map(|e| match e {
                EntityType::Solid3D(s) => Some(s),
                _ => None,
            })
            .unwrap();
        assert!(
            s1.acis_data.wireframe_point_present,
            "{version:?}: wireframe_point_present lost on first write/read"
        );
        assert!(
            (s1.point_of_reference.x - anchor.x).abs() < 1e-12
                && (s1.point_of_reference.y - anchor.y).abs() < 1e-12
                && (s1.point_of_reference.z - anchor.z).abs() < 1e-12,
            "{version:?}: point_of_reference drifted: {:?} vs {:?}",
            s1.point_of_reference,
            anchor
        );
        assert_eq!(s1.wires.len(), 1, "{version:?}: cached wires lost");

        // Write a second time (testing raw_record + AcDs SAB passthrough) AND a third time with raw_record cleared!
        let (dwg2, _) = loaded1.write_same_version_bytes().unwrap();
        let mut loaded2 = LosslessDrawing::from_bytes(&dwg2).unwrap();
        let diff_raw = diff_documents(&loaded1.doc, &loaded2.doc);
        assert!(
            diff_raw.identical,
            "{version:?}: untouched Solid3D differed on DWG round-trip: {diff_raw:#?}"
        );

        for e in loaded2.doc.entities_mut() {
            e.common_mut().raw_record = None;
        }
        let (dwg3, _) = loaded2.write_same_version_bytes().unwrap();
        let loaded3 = LosslessDrawing::from_bytes(&dwg3).unwrap();
        let diff_reencoded = diff_documents(&loaded1.doc, &loaded3.doc);
        assert!(
            diff_reencoded.identical,
            "{version:?}: re-encoded Solid3D differed on DWG round-trip: {diff_reencoded:#?}"
        );
    }
}

#[test]
fn bugfix_dwg_to_dxf_to_dwg_preserves_blocks_inserts_and_dimensions() {
    let doc = build_synthetic_architectural_doc(DxfVersion::AC1018, true);
    let dwg_orig = DwgWriter::write_to_vec(&doc).unwrap();
    let d1 = LosslessDrawing::from_bytes(&dwg_orig).unwrap();

    // Convert DWG -> DXF -> DWG
    let (dxf_bytes, _) = d1
        .convert_to_bytes(CadFormat::Dxf, DxfVersion::AC1018)
        .unwrap();
    let d_dxf = LosslessDrawing::from_bytes(&dxf_bytes).unwrap();
    let (dwg_back, _) = d_dxf
        .convert_to_bytes(CadFormat::Dwg, DxfVersion::AC1018)
        .unwrap();
    let d2 = LosslessDrawing::from_bytes(&dwg_back).unwrap();

    let diff = diff_documents(&d1.doc, &d2.doc);
    assert!(
        diff.identical,
        "DWG -> DXF -> DWG round-trip should preserve all entities by handle: {diff:#?}"
    );
}

#[test]
fn bugfix_encrypted_dwg_and_unsupported_formats_return_structured_errors() {
    // 1. Construct a synthetic R2018 (AC1032) DWG header with SecurityType bit 0x0001 set at 0x18
    let mut encrypted_header = vec![0u8; 128];
    encrypted_header[0..6].copy_from_slice(b"AC1032");
    encrypted_header[0x13..0x15].copy_from_slice(&30u16.to_le_bytes());
    encrypted_header[0x18..0x1C].copy_from_slice(&1u32.to_le_bytes()); // SECURITY_ENCRYPT_DATA

    let err = match LosslessDrawing::from_bytes(&encrypted_header) {
        Err(e) => e,
        Ok(_) => panic!("Expected EncryptedDrawing error"),
    };
    match err {
        CodecError::EncryptedDrawing {
            format_version,
            message_he,
            message_en,
        } => {
            assert_eq!(format_version.as_deref(), Some("AC1032"));
            assert!(message_he.contains("סיסמה"));
            assert!(message_en.contains("without a password"));
        }
        other => panic!("Expected EncryptedDrawing, got {other:?}"),
    }

    // 2. RVT / SKP hints return clear bilingual IFC instructions
    let rvt_err = match LosslessDrawing::from_bytes_with_hint(b"dummy-ole-bytes", Some("model.rvt"))
    {
        Err(e) => e,
        Ok(_) => panic!("Expected UnsupportedFormat for RVT"),
    };
    assert!(
        matches!(rvt_err, CodecError::UnsupportedFormat { ref detected, .. } if detected == "rvt")
    );

    let skp_err = match LosslessDrawing::from_bytes_with_hint(
        b"\xFF\xFE\xFF\x0ES\x00k\x00",
        Some("house.skp"),
    ) {
        Err(e) => e,
        Ok(_) => panic!("Expected UnsupportedFormat for SKP"),
    };
    assert!(
        matches!(skp_err, CodecError::UnsupportedFormat { ref detected, .. } if detected == "skp")
    );
}

#[test]
fn hebrew_windows_1255_and_utf8_roundtrip_letter_for_letter() {
    let hebrew_text = "תכנית קומת קרקע — ממ״ד 9.20 מ״ר";
    let hebrew_attr = "דלת-01";

    for version in [DxfVersion::AC1015, DxfVersion::AC1021, DxfVersion::AC1032] {
        let doc = build_synthetic_architectural_doc(version, true);
        let dwg_bytes = DwgWriter::write_to_vec(&doc).unwrap();
        let drawing = LosslessDrawing::from_bytes(&dwg_bytes).unwrap();
        let canonical = drawing.to_canonical_output();

        let found_text = canonical.document.drafting.iter().any(|e| {
            matches!(&e.geometry, CanonicalGeometry::Text { value, .. } if value == hebrew_text)
        });
        assert!(
            found_text,
            "Hebrew Text entity not preserved in {version:?}"
        );

        let found_attr = canonical.document.drafting.iter().any(|e| {
            matches!(
                &e.geometry,
                CanonicalGeometry::BlockInsert { attributes, .. }
                    if attributes.iter().any(|a| a.value == hebrew_attr)
            )
        });
        assert!(
            found_attr,
            "Hebrew BlockInsert Attribute not preserved in {version:?}"
        );
    }
}

#[test]
fn single_wall_and_batch_patch_changes_zero_other_handles() {
    let doc = build_synthetic_architectural_doc(DxfVersion::AC1032, true);
    let orig_bytes = DwgWriter::write_to_vec(&doc).unwrap();
    let orig = LosslessDrawing::from_bytes(&orig_bytes).unwrap();
    let canonical = orig.to_canonical_output();

    // Pick two wall lines: one to move (`move_wall`), one to delete (`delete_entity`), plus a text to update.
    let wall_handles: Vec<String> = canonical
        .document
        .drafting
        .iter()
        .filter(|e| e.layer_name == "A-WALL" && e.entity_type == "LINE")
        .map(|e| e.handle.clone())
        .collect();
    assert!(wall_handles.len() >= 4);
    let move_handle = wall_handles[0].clone();
    let delete_handle = wall_handles[1].clone();
    let untouched_wall_handle = wall_handles[2].clone();

    let text_handle = canonical
        .document
        .drafting
        .iter()
        .find(|e| e.entity_type == "TEXT")
        .unwrap()
        .handle
        .clone();

    let prev_max_handle = orig.index.max_handle();

    let req = PatchRequest {
        ops: vec![
            PatchOp::MoveWall {
                handle: Some(move_handle.clone()),
                handles: vec![],
                delta: Some([0.0, 20.0, 0.0]),
                start: None,
                end: None,
            },
            PatchOp::UpdateEntity {
                handle: text_handle.clone(),
                layer: None,
                color_aci: Some(2),
                linetype: None,
                start: None,
                end: None,
                center: None,
                radius: None,
                start_angle_rad: None,
                end_angle_rad: None,
                insert_point: None,
                rotation_rad: None,
                height: None,
                text: Some("תכנית מתוקנת — רוחב מסדרון 110 ס״מ".to_string()),
                closed: None,
                vertices: None,
            },
            PatchOp::DeleteEntity {
                handle: delete_handle.clone(),
            },
            PatchOp::AddEntity {
                sheet: "Model".to_string(),
                layer: "A-WALL".to_string(),
                color_aci: Some(5),
                linetype: None,
                geometry: CanonicalGeometry::Line {
                    start: [0.0, 999.0, 0.0],
                    end: [600.0, 999.0, 0.0],
                    thickness: 0.0,
                    normal: [0.0, 0.0, 1.0],
                },
            },
        ],
        save_as: None,
    };

    let (patched_bytes, outcome, diff) =
        apply_patch_and_verify(&orig_bytes, Some("plan.dwg"), &req).unwrap();
    assert!(outcome.verification_passed);
    assert!(outcome.unintended_modified_handles.is_empty());
    assert_eq!(outcome.added_handles.len(), 1);
    assert_eq!(
        u64::from_str_radix(&outcome.added_handles[0], 16).unwrap(),
        prev_max_handle + 1,
        "Added entity must receive handle max_handle + 1"
    );
    assert_eq!(outcome.deleted_handles, vec![delete_handle]);
    assert_eq!(diff.modified_entities.len(), 2);

    // Confirm untouched wall kept its XDATA intact!
    let reloaded = LosslessDrawing::from_bytes(&patched_bytes).unwrap();
    let untouched_h = Handle::new(u64::from_str_radix(&untouched_wall_handle, 16).unwrap());
    let untouched_ent = reloaded.doc.get_entity(untouched_h).unwrap();
    assert!(
        !untouched_ent.common().extended_data.records().is_empty(),
        "XDATA on untouched wall entity must survive intact"
    );
}

#[test]
fn opaque_unknown_entity_is_reported_locked_and_preserved_across_dxf_and_save_as_report() {
    let mut doc = build_synthetic_architectural_doc(DxfVersion::AC1032, false);

    // Add a synthetic unknown proxy entity with raw DXF codes AND add an R2007+ Surface
    let mut proxy = UnknownEntity::new("CUSTOM_VENDOR_PROXY");
    proxy.common.layer = "A-WALL".to_string();
    proxy.raw_dxf_codes = Some(vec![
        (100, "AcDbEntity".to_string()),
        (8, "A-WALL".to_string()),
        (100, "CustomVendorProxy".to_string()),
        (1, "OPAQUE_PAYLOAD_42".to_string()),
    ]);
    let proxy_handle = doc.add_entity(EntityType::Unknown(proxy)).unwrap();

    let mut surf = Surface::new(SurfaceKind::Plane);
    surf.common.layer = "A-WALL".to_string();
    doc.add_entity(EntityType::Surface(Box::new(surf))).unwrap();

    let dxf_bytes = DxfWriter::new(&doc).write_to_vec().unwrap();
    let mut drawing = LosslessDrawing::from_bytes(&dxf_bytes).unwrap();

    // 1. Check FileReport marks CUSTOM_VENDOR_PROXY as kept_opaque with Hebrew-first message
    let canonical = drawing.to_canonical_output();
    assert!(canonical.report.counts.kept_opaque >= 1);
    let item = canonical
        .report
        .items
        .iter()
        .find(|i| i.entity_type == "CUSTOM_VENDOR_PROXY")
        .expect("Opaque proxy item present in FileReport");
    assert_eq!(item.status, PreservationStatus::KeptOpaque);
    assert!(item.message_he.contains("נשמר"));

    // 2. Check canonical JSON marks it locked with why == "foreign"
    let draft_proxy = canonical
        .document
        .drafting
        .iter()
        .find(|e| e.entity_type == "CUSTOM_VENDOR_PROXY")
        .unwrap();
    assert_eq!(draft_proxy.lock.as_ref().unwrap().why, "foreign");

    // 3. Modifying an opaque entity in-place is refused cleanly
    let err = drawing
        .apply_ops(&[PatchOp::UpdateEntity {
            handle: format!("{:X}", proxy_handle.value()),
            layer: Some("0".to_string()),
            color_aci: None,
            linetype: None,
            start: None,
            end: None,
            center: None,
            radius: None,
            start_angle_rad: None,
            end_angle_rad: None,
            insert_point: None,
            rotation_rad: None,
            height: None,
            text: None,
            closed: None,
            vertices: None,
        }])
        .unwrap_err();
    assert!(matches!(err, CodecError::EntityLockedOpaque { .. }));

    // 4. Pre-save conversion report from AC1032 -> AC1015 reports Surface downgrade approximation
    let conv_report = drawing.preview_conversion_report(CadFormat::Dwg, DxfVersion::AC1015);
    assert!(
        conv_report.counts.approximated >= 1,
        "Downgrading AC1032 Surface/Proxy to AC1015 must report approximated count"
    );
}
