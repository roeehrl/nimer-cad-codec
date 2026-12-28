//! Compact entity index and raw-byte arena (`CompactEntityIndex`).
//!
//! Keeps per-entity index metadata to **56 bytes** (`CompactEntityRecord`, `<= 64` bytes)
//! while packing untouched raw DWG record bytes into a single contiguous `Vec<u8>` arena
//! instead of scattered per-entity heap allocations.

use std::collections::BTreeMap;

use acadrust::entities::{Entity, EntityType};
use acadrust::CadDocument;
use serde::{Deserialize, Serialize};

/// Compact 2-byte entity kind discriminant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u16)]
pub enum EntityKindTag {
    Point = 1,
    Line = 2,
    Circle = 3,
    Arc = 4,
    Ellipse = 5,
    Spline = 6,
    Helix = 7,
    LwPolyline = 8,
    Polyline2D = 9,
    Polyline3D = 10,
    Polyline = 11,
    Text = 12,
    MText = 13,
    Dimension = 14,
    Leader = 15,
    MultiLeader = 16,
    Hatch = 17,
    Insert = 18,
    AttributeDefinition = 19,
    AttributeEntity = 20,
    Viewport = 21,
    Solid3D = 22,
    Region = 23,
    Body = 24,
    Surface = 25,
    Mesh = 26,
    PolyfaceMesh = 27,
    PolygonMesh = 28,
    Table = 29,
    Wipeout = 30,
    Solid2D = 31,
    Face3D = 32,
    Ray = 33,
    XLine = 34,
    MLine = 35,
    Tolerance = 36,
    Shape = 37,
    RasterImage = 38,
    Underlay = 39,
    Ole2Frame = 40,
    Light = 41,
    SectionSymbol = 42,
    ViewBorder = 43,
    Extended = 44,
    UnknownOpaque = 45,
    Other = 46,
}

impl EntityKindTag {
    pub fn from_entity(entity: &EntityType) -> Self {
        match entity {
            EntityType::Point(_) => Self::Point,
            EntityType::Line(_) => Self::Line,
            EntityType::Circle(_) => Self::Circle,
            EntityType::Arc(_) => Self::Arc,
            EntityType::Ellipse(_) => Self::Ellipse,
            EntityType::Spline(_) => Self::Spline,
            EntityType::Helix(_) => Self::Helix,
            EntityType::LwPolyline(_) => Self::LwPolyline,
            EntityType::Polyline2D(_) => Self::Polyline2D,
            EntityType::Polyline3D(_) => Self::Polyline3D,
            EntityType::Polyline(_) => Self::Polyline,
            EntityType::Text(_) => Self::Text,
            EntityType::MText(_) => Self::MText,
            EntityType::Dimension(_) => Self::Dimension,
            EntityType::Leader(_) => Self::Leader,
            EntityType::MultiLeader(_) => Self::MultiLeader,
            EntityType::Hatch(_) => Self::Hatch,
            EntityType::Insert(_) => Self::Insert,
            EntityType::AttributeDefinition(_) => Self::AttributeDefinition,
            EntityType::AttributeEntity(_) => Self::AttributeEntity,
            EntityType::Viewport(_) => Self::Viewport,
            EntityType::Solid3D(_) => Self::Solid3D,
            EntityType::Region(_) => Self::Region,
            EntityType::Body(_) => Self::Body,
            EntityType::Surface(_) => Self::Surface,
            EntityType::Mesh(_) => Self::Mesh,
            EntityType::PolyfaceMesh(_) => Self::PolyfaceMesh,
            EntityType::PolygonMesh(_) => Self::PolygonMesh,
            EntityType::Table(_) => Self::Table,
            EntityType::Wipeout(_) => Self::Wipeout,
            EntityType::Solid(_) => Self::Solid2D,
            EntityType::Face3D(_) => Self::Face3D,
            EntityType::Ray(_) => Self::Ray,
            EntityType::XLine(_) => Self::XLine,
            EntityType::MLine(_) => Self::MLine,
            EntityType::Tolerance(_) => Self::Tolerance,
            EntityType::Shape(_) => Self::Shape,
            EntityType::RasterImage(_) => Self::RasterImage,
            EntityType::Underlay(_) => Self::Underlay,
            EntityType::Ole2Frame(_) => Self::Ole2Frame,
            EntityType::Light(_) => Self::Light,
            EntityType::SectionSymbol(_) => Self::SectionSymbol,
            EntityType::ViewBorder(_) => Self::ViewBorder,
            EntityType::Extended(_) => Self::Extended,
            EntityType::Unknown(_) => Self::UnknownOpaque,
            _ => Self::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Point => "POINT",
            Self::Line => "LINE",
            Self::Circle => "CIRCLE",
            Self::Arc => "ARC",
            Self::Ellipse => "ELLIPSE",
            Self::Spline => "SPLINE",
            Self::Helix => "HELIX",
            Self::LwPolyline => "LWPOLYLINE",
            Self::Polyline2D => "POLYLINE2D",
            Self::Polyline3D => "POLYLINE3D",
            Self::Polyline => "POLYLINE",
            Self::Text => "TEXT",
            Self::MText => "MTEXT",
            Self::Dimension => "DIMENSION",
            Self::Leader => "LEADER",
            Self::MultiLeader => "MULTILEADER",
            Self::Hatch => "HATCH",
            Self::Insert => "INSERT",
            Self::AttributeDefinition => "ATTDEF",
            Self::AttributeEntity => "ATTRIB",
            Self::Viewport => "VIEWPORT",
            Self::Solid3D => "3DSOLID",
            Self::Region => "REGION",
            Self::Body => "BODY",
            Self::Surface => "SURFACE",
            Self::Mesh => "MESH",
            Self::PolyfaceMesh => "POLYFACEMESH",
            Self::PolygonMesh => "POLYGONMESH",
            Self::Table => "ACAD_TABLE",
            Self::Wipeout => "WIPEOUT",
            Self::Solid2D => "SOLID",
            Self::Face3D => "3DFACE",
            Self::Ray => "RAY",
            Self::XLine => "XLINE",
            Self::MLine => "MLINE",
            Self::Tolerance => "TOLERANCE",
            Self::Shape => "SHAPE",
            Self::RasterImage => "IMAGE",
            Self::Underlay => "UNDERLAY",
            Self::Ole2Frame => "OLE2FRAME",
            Self::Light => "LIGHT",
            Self::SectionSymbol => "SECTIONOBJECT",
            Self::ViewBorder => "VIEWBORDER",
            Self::Extended => "ACAD_PROXY_ENTITY",
            Self::UnknownOpaque => "UNKNOWN_ENTITY",
            Self::Other => "OTHER",
        }
    }
}

/// Bitflags packed into 2 bytes on each `CompactEntityRecord`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[repr(transparent)]
pub struct CompactRecordFlags(pub u16);

impl CompactRecordFlags {
    pub const DIRTY: u16 = 1 << 0;
    pub const ADDED: u16 = 1 << 1;
    pub const DELETED: u16 = 1 << 2;
    pub const OPAQUE: u16 = 1 << 3;
    pub const PAPER_SPACE: u16 = 1 << 4;
    pub const IN_BLOCK: u16 = 1 << 5;
    pub const HAS_RAW_BYTES: u16 = 1 << 6;
    pub const HAS_XDATA: u16 = 1 << 7;
    pub const ORPHAN: u16 = 1 << 8;

    #[inline]
    pub fn contains(self, bit: u16) -> bool {
        (self.0 & bit) != 0
    }

    #[inline]
    pub fn insert(&mut self, bit: u16) {
        self.0 |= bit;
    }

    #[inline]
    pub fn remove(&mut self, bit: u16) {
        self.0 &= !bit;
    }
}

/// Fixed 56-byte compact index entry for a single CAD entity.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct CompactEntityRecord {
    /// Stable DWG/DXF entity handle (8 bytes).
    pub handle: u64,
    /// Owning block record handle (8 bytes).
    pub owner_handle: u64,
    /// Byte offset into `CompactEntityIndex::raw_arena` (4 bytes).
    pub raw_offset: u32,
    /// Byte length inside `CompactEntityIndex::raw_arena` (4 bytes).
    pub raw_len: u32,
    /// Compact 3D axis-aligned bounding box `[min_x, min_y, min_z, max_x, max_y, max_z]` (24 bytes).
    pub bbox: [f32; 6],
    /// Interned layer ID in `CompactEntityIndex::layers` (4 bytes).
    pub layer_id: u32,
    /// Entity kind tag (2 bytes).
    pub kind: EntityKindTag,
    /// Dirty/opaque/space flags (2 bytes).
    pub flags: CompactRecordFlags,
}

// Compile-time guarantee: CompactEntityRecord is strictly 56 bytes (well within 48-64 byte budget).
const _: () = assert!(std::mem::size_of::<CompactEntityRecord>() == 56);

/// Memory footprint summary of the compact entity index.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactMemoryStats {
    pub entity_count: usize,
    pub record_struct_bytes: usize,
    pub index_records_bytes: usize,
    pub raw_arena_bytes: usize,
    pub layer_table_bytes: usize,
    pub avg_index_bytes_per_entity: f64,
    pub avg_total_bytes_per_entity_with_raw_arena: f64,
}

/// Contiguous arena and compact index over all entities in a drawing.
#[derive(Debug, Clone)]
pub struct CompactEntityIndex {
    records: Vec<CompactEntityRecord>,
    raw_arena: Vec<u8>,
    handle_to_slot: BTreeMap<u64, u32>,
    layers: Vec<String>,
    layer_lookup: BTreeMap<String, u32>,
    max_handle: u64,
}

impl CompactEntityIndex {
    /// Build a compact index and contiguous raw-byte arena from a loaded `CadDocument`.
    pub fn from_document(doc: &CadDocument) -> Self {
        let entity_cap = doc.entity_count();
        let mut index = Self {
            records: Vec::with_capacity(entity_cap),
            raw_arena: Vec::new(),
            handle_to_slot: BTreeMap::new(),
            layers: Vec::new(),
            layer_lookup: BTreeMap::new(),
            max_handle: doc.header.handle_seed,
        };

        // Pre-intern declared layers in table order.
        for layer in doc.layers.iter() {
            index.intern_layer(&layer.name);
            index.observe_handle(layer.handle.value());
        }

        // Classify owning block records (Model, Paper, Named block).
        let mut block_space_kind: BTreeMap<u64, u16> = BTreeMap::new();
        for br in doc.block_records.iter() {
            index.observe_handle(br.handle.value());
            index.observe_handle(br.block_entity_handle.value());
            index.observe_handle(br.block_end_handle.value());
            let flag = if br.is_model_space() {
                0
            } else if br.is_paper_space() {
                CompactRecordFlags::PAPER_SPACE
            } else {
                CompactRecordFlags::IN_BLOCK
            };
            block_space_kind.insert(br.handle.value(), flag);
        }

        for obj_handle in doc.objects.keys() {
            index.observe_handle(obj_handle.value());
        }

        for entity in doc.entities() {
            let common = entity.common();
            let handle = common.handle.value();
            index.observe_handle(handle);
            let owner = common.owner_handle.value();
            let layer_id = index.intern_layer(&common.layer);
            let kind = EntityKindTag::from_entity(entity);

            let mut flags = CompactRecordFlags::default();
            if let Some(&space_bits) = block_space_kind.get(&owner) {
                flags.insert(space_bits);
            } else {
                flags.insert(CompactRecordFlags::ORPHAN);
            }
            if is_entity_opaque(entity) {
                flags.insert(CompactRecordFlags::OPAQUE);
            }
            if !common.extended_data.records().is_empty()
                || !common.extended_data.raw_dwg_eed.is_empty()
            {
                flags.insert(CompactRecordFlags::HAS_XDATA);
            }

            let (raw_offset, raw_len) = if let Some(raw) = &common.raw_record {
                let offset = u32::try_from(index.raw_arena.len()).unwrap_or(u32::MAX);
                let len = u32::try_from(raw.data.len()).unwrap_or(0);
                if offset < u32::MAX && len > 0 {
                    index.raw_arena.extend_from_slice(&raw.data);
                    flags.insert(CompactRecordFlags::HAS_RAW_BYTES);
                    (offset, len)
                } else {
                    (0, 0)
                }
            } else {
                (0, 0)
            };

            let bbox = compute_compact_bbox(entity);
            let slot = u32::try_from(index.records.len()).unwrap_or(u32::MAX);
            index.records.push(CompactEntityRecord {
                handle,
                owner_handle: owner,
                raw_offset,
                raw_len,
                bbox,
                layer_id,
                kind,
                flags,
            });
            if handle != 0 && slot < u32::MAX {
                index.handle_to_slot.insert(handle, slot);
            }
        }

        index
    }

    #[inline]
    fn observe_handle(&mut self, h: u64) {
        if h > self.max_handle {
            self.max_handle = h;
        }
    }

    pub fn intern_layer(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.layer_lookup.get(name) {
            return id;
        }
        let id = self.layers.len() as u32;
        self.layers.push(name.to_string());
        self.layer_lookup.insert(name.to_string(), id);
        id
    }

    pub fn layer_name(&self, id: u32) -> &str {
        self.layers
            .get(id as usize)
            .map(String::as_str)
            .unwrap_or("0")
    }

    pub fn records(&self) -> &[CompactEntityRecord] {
        &self.records
    }

    pub fn get_by_handle(&self, handle: u64) -> Option<&CompactEntityRecord> {
        let &slot = self.handle_to_slot.get(&handle)?;
        self.records.get(slot as usize)
    }

    pub fn raw_bytes_for(&self, handle: u64) -> Option<&[u8]> {
        let rec = self.get_by_handle(handle)?;
        if !rec.flags.contains(CompactRecordFlags::HAS_RAW_BYTES) || rec.raw_len == 0 {
            return None;
        }
        let start = rec.raw_offset as usize;
        let end = start.checked_add(rec.raw_len as usize)?;
        self.raw_arena.get(start..end)
    }

    pub fn max_handle(&self) -> u64 {
        self.max_handle
    }

    /// Allocate the next free handle strictly above `max_handle`.
    pub fn allocate_next_handle(&mut self) -> u64 {
        self.max_handle = self.max_handle.saturating_add(1);
        self.max_handle
    }

    /// Mark an existing entity dirty, clearing its verbatim raw-bytes flag and refreshing its bbox/layer.
    pub fn mark_modified(&mut self, handle: u64, entity: &EntityType) {
        let layer_id = self.intern_layer(&entity.common().layer);
        let bbox = compute_compact_bbox(entity);
        if let Some(&slot) = self.handle_to_slot.get(&handle) {
            if let Some(rec) = self.records.get_mut(slot as usize) {
                rec.flags.insert(CompactRecordFlags::DIRTY);
                rec.flags.remove(CompactRecordFlags::HAS_RAW_BYTES);
                rec.raw_len = 0;
                rec.layer_id = layer_id;
                rec.bbox = bbox;
            }
        }
    }

    /// Register a newly added entity into the compact index.
    pub fn register_added(&mut self, entity: &EntityType, is_paper_space: bool) {
        let common = entity.common();
        let handle = common.handle.value();
        self.observe_handle(handle);
        let layer_id = self.intern_layer(&common.layer);
        let mut flags = CompactRecordFlags(CompactRecordFlags::DIRTY | CompactRecordFlags::ADDED);
        if is_paper_space {
            flags.insert(CompactRecordFlags::PAPER_SPACE);
        }
        let slot = self.records.len() as u32;
        self.records.push(CompactEntityRecord {
            handle,
            owner_handle: common.owner_handle.value(),
            raw_offset: 0,
            raw_len: 0,
            bbox: compute_compact_bbox(entity),
            layer_id,
            kind: EntityKindTag::from_entity(entity),
            flags,
        });
        self.handle_to_slot.insert(handle, slot);
    }

    /// Mark an entity handle as deleted in the compact index.
    pub fn mark_deleted(&mut self, handle: u64) {
        if let Some(&slot) = self.handle_to_slot.get(&handle) {
            if let Some(rec) = self.records.get_mut(slot as usize) {
                rec.flags
                    .insert(CompactRecordFlags::DIRTY | CompactRecordFlags::DELETED);
                rec.flags.remove(CompactRecordFlags::HAS_RAW_BYTES);
                rec.raw_len = 0;
            }
        }
    }

    /// Compute per-entity memory metrics for diagnostics and Stage 0 benchmarks.
    pub fn memory_stats(&self) -> CompactMemoryStats {
        let entity_count = self.records.len();
        let record_struct_bytes = std::mem::size_of::<CompactEntityRecord>();
        let index_records_bytes = entity_count * record_struct_bytes;
        let raw_arena_bytes = self.raw_arena.len();
        let layer_table_bytes: usize = self
            .layers
            .iter()
            .map(|s| std::mem::size_of::<String>() + s.len())
            .sum();

        let denom = entity_count.max(1) as f64;
        CompactMemoryStats {
            entity_count,
            record_struct_bytes,
            index_records_bytes,
            raw_arena_bytes,
            layer_table_bytes,
            avg_index_bytes_per_entity: (index_records_bytes + layer_table_bytes) as f64 / denom,
            avg_total_bytes_per_entity_with_raw_arena: (index_records_bytes
                + layer_table_bytes
                + raw_arena_bytes) as f64
                / denom,
        }
    }
}

/// True when an entity is an opaque/unknown proxy record rather than a natively understood entity.
pub fn is_entity_opaque(entity: &EntityType) -> bool {
    matches!(entity, EntityType::Unknown(_) | EntityType::Extended(_))
}

/// Compute a compact `[min_x, min_y, min_z, max_x, max_y, max_z]` bounding box in `f32`.
pub fn compute_compact_bbox(entity: &EntityType) -> [f32; 6] {
    let bb = entity.bounding_box();
    if bb.min.x.is_finite()
        && bb.min.y.is_finite()
        && bb.min.z.is_finite()
        && bb.max.x.is_finite()
        && bb.max.y.is_finite()
        && bb.max.z.is_finite()
    {
        return [
            bb.min.x as f32,
            bb.min.y as f32,
            bb.min.z as f32,
            bb.max.x as f32,
            bb.max.y as f32,
            bb.max.z as f32,
        ];
    }
    [0.0; 6]
}
