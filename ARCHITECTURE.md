# Architecture of `nimer-cad-codec`

`nimer-cad-codec` is a lossless `.dwg` (`AC1006`–`AC1032` / R10–2018) and `.dxf` (ASCII & binary) codec engine written in Rust for native server workers, CLI tools, and browser WebAssembly (`wasm32-unknown-unknown`).

---

## 1. Core Design Principles

1. **Never Rebuild Untouched Customer Entities from Scratch**:
   Every entity read from a `.dwg` file retains its original binary record (`RawRecord`) alongside a compact 56-byte index entry (`CompactEntityRecord`). When a drawing is patched and saved back in its own version, untouched entities emit their original binary records and extended entity data (`XDATA`), while only mutated or newly added entities are encoded from their parsed representation.
2. **Unknown Data Is Legal and Preserved**:
   Unrecognized classes, vertical-toolset objects, and third-party proxy entities (`ACAD_PROXY_ENTITY`, `UnknownEntity`, `UnknownObject`) are retained bit-for-bit, marked `kept_opaque` in `FileReport`, and exported with a `"foreign"` lock and bounding box in canonical JSON so callers can display and protect them without risking silent corruption.
3. **Every Operation Produces a `FileReport`**:
   Every `read`, `write`, `patch`, and `"save_as"` (`convert`) call returns a structured `FileReport` counting `understood`, `kept_opaque`, `approximated`, and `lost` records, font substitution notices for SHX/BigFont styles, and bilingual (`message_he`, `message_en`) diagnostics.
4. **Built-In Differential Self-Verification**:
   Every same-version `patch` operation re-reads the serialized output bytes and runs the handle-keyed differential comparison machine (`diff_documents`) against the input document, proving that **only** the targeted handles changed and **zero** unrelated entities drifted.

---

## 2. Workspace Structure

```text
nimer-cad-codec/
├── crates/
│   ├── acadrust-core/        # Audited MPL-2.0 stream parser/writer fork (DWG R10–2018 & DXF)
│   └── nimer-cad-codec/     # Compact index, lossless dual-store, canonical JSON, patcher, diff, WASM & CLI
│       ├── src/
│       │   ├── compact_index.rs  # 56-byte CompactEntityRecord + contiguous raw_arena
│       │   ├── dual_store.rs     # LosslessDrawing container & conversion pipeline
│       │   ├── canonical.rs      # Exact-curve Canonical Drafting JSON exporter
│       │   ├── patch.rs          # move_wall, update_entity, add_entity, delete_entity + verifier
│       │   ├── diff.rs           # Handle-keyed object-by-object comparison machine
│       │   ├── report.rs         # FileReport & pre-save version-downgrade loss analyzer
│       │   ├── error.rs          # EncryptedDrawing & format pre-detection
│       │   ├── wasm.rs           # Coarse wasm-bindgen entry points (--features wasm)
│       │   └── bin/
│       │       └── nimer-cad-codec.rs
│       └── tests/
│           └── synthetic_roundtrip_and_patch.rs
```

---

## 3. Compact Entity Index & Raw Arena (`compact_index.rs`)

Large architectural sets routinely contain 30,000–300,000 entities. Eagerly materializing deep pointer-heavy object graphs alone consumes ~650 bytes per entity, straining mobile WebViews.

`CompactEntityIndex` stores a flat `Vec<CompactEntityRecord>` where each record is strictly **56 bytes** (`#[repr(C)]`, enforced at compile time):

| Field | Type | Bytes | Purpose |
| --- | --- | --- | --- |
| `handle` | `u64` | 8 | Permanent DWG/DXF object handle |
| `owner_handle` | `u64` | 8 | Owning `BLOCK_RECORD` handle (`*Model_Space`, layout, or block) |
| `raw_offset` | `u32` | 4 | Offset into `CompactEntityIndex::raw_arena` |
| `raw_len` | `u32` | 4 | Byte length inside `raw_arena` |
| `bbox` | `[f32; 6]` | 24 | Spatial bounds `[min_x, min_y, min_z, max_x, max_y, max_z]` |
| `layer_id` | `u32` | 4 | Interned layer index |
| `kind` | `EntityKindTag` (`u16`) | 2 | Compact entity type discriminant |
| `flags` | `CompactRecordFlags` (`u16`) | 2 | `DIRTY`, `ADDED`, `DELETED`, `OPAQUE`, `PAPER_SPACE`, `IN_BLOCK`, `HAS_RAW_BYTES`, `HAS_XDATA`, `ORPHAN` |
| **Total** | | **56** | Fits inside a single 64-byte CPU cache line |

All raw DWG entity record slices are packed sequentially into a single `raw_arena: Vec<u8>`, eliminating per-entity heap allocator overhead for raw slices and preparing the ground for Stage 1–2 lazy zero-copy decoding.

---

## 4. Lossless Dual-Store & Mutation Semantics (`dual_store.rs`, `patch.rs`)

`LosslessDrawing` maintains invariant rules for each entity lifecycle state:

- **Unchanged Entities**: Keep `EntityCommon::raw_record` (`Some(Arc<RawRecord>)`). On same-version DWG writes (`AC1018`–`AC1032`), `DwgObjectWriter` emits the exact captured record bits directly into `AcDb:AcDbObjects` (and queues the raw SAB body into `AcDsPrototype_1b` for `AC1027`+ 3D solids) while recomputing section maps and CRC checksums.
- **Modified Entities (`move_wall`, `update_entity`)**: Clear `raw_record = None` **only** on the mutated handle, mark `CompactRecordFlags::DIRTY`, update the requested geometry/properties, recompute `bbox`, and preserve `handle`, `owner_handle`, `layer`, `extended_data` (`XDATA`), `reactors`, `xdictionary_handle`, and all unedited entity fields.
- **Added Entities (`add_entity`)**: Allocate `handle = index.max_handle() + 1` and advance `$HANDSEED` (`doc.header.handle_seed`), guaranteeing zero collisions with any existing entity, table entry, or non-graphical object.
- **Deleted Entities (`delete_entity`)**: Remove the entity from the document, prune its handle from the owning `BLOCK_RECORD`, and scan surviving entities for reactor pointers to the deleted handle—clearing `raw_record` only on entities whose reactor list actually referenced the deleted handle.

---

## 5. Stage 0 Round-Trip Fixes in `acadrust-core`

During large-scale Stage 0 empirical testing across 1,707 `.dwg` drawings (~2.1 million entities), four concrete issues were isolated and resolved:

1. **Paper-Space Viewport Grid Flags (`beyond_limits`, `adaptive`)**:
   Bits 18..21 of `VIEWPORT` status flags (group 90 / `BL` 90) were decoded across all versions on read, but masked to `0` on write for pre-2007 (`AC1015`, `AC1018`) files. Both `DwgObjectWriter` and `DxfWriter` now preserve bits 18..21 across all R2000+ versions.
2. **R2013+ (`AC1027` / `AC1032`) `3DSOLID` Preservation**:
   In `AC1027`+, ACIS/ASM SAB payloads reside in `AcDsPrototype_1b` while `COMMON_3DSOLID` in `AcDb:AcDbObjects` retains the inline wireframe cache (`wireframe_data_present`, `wireframe_point_present`, 3BD `point_of_reference`, `wires`, `silhouettes`). Untouched `AC1027`+ ACIS entities now use verbatim `raw_record` replay coupled with `queue_raw_entity_sab`, and re-encoded `AC1027`+ ACIS entities serialize their full stored wireframe cache instead of dropping `wireframe_point_present` and cached wires.
3. **Handle-Keyed DXF <-> DWG Comparison (`diff.rs`)**:
   DWG stores entities in `AcDb:AcDbObjects` handle stream order (including unreferenced remnants of erased anonymous blocks), whereas DXF groups live entities into `BLOCKS` followed by `ENTITIES`. Matching entities by `u64` handle and separating retained DWG erased-block orphans from live block-owned entities eliminates false positional diffs and accurately verifies `DWG -> DXF -> DWG` fidelity.
4. **Password-Protected DWG Detection (`error.rs`, `dwg_reader.rs`)**:
   Pre-scans `SecurityType` at header offset `0x18` (`bit 0x0001`), section encryption flags (`encrypted == 1`), and `AcDb:Security` sections before section decompression, returning structured `CodecError::EncryptedDrawing` with Hebrew and English user guidance.

---

## 6. Coarse WebAssembly Interface (`wasm.rs`)

Crossing frequently between JavaScript and WebAssembly dominates frame time on large plans. With `--features wasm`, `nimer-cad-codec` exposes six coarse entry points (`wasm_inspect`, `wasm_read_canonical`, `wasm_preview_convert_report`, `wasm_patch`, `wasm_convert`, `wasm_diff`) that accept a `Uint8Array` drawing buffer and return either a serialized JSON string or a patched `Uint8Array` in a single boundary crossing inside a dedicated Web Worker.
