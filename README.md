# `nimer-cad-codec`

**Lossless `.dwg` (R10–2018) and `.dxf` CAD codec in Rust and WebAssembly with raw-record preservation, compact entity indexing, and differential verification.**

[![License: MPL-2.0](https://img.shields.io/badge/License-MPL_2.0-brightgreen.svg)](https://opensource.org/licenses/MPL-2.0)

---

## Overview

`nimer-cad-codec` opens, inspects, patches, converts, and differentially verifies `.dwg` (`AC1006`–`AC1032`) and `.dxf` (ASCII & binary) drawings without rebuilding untouched entities from an intermediate model:

- **Lossless Dual-Store (`LosslessDrawing`)**: Unmodified entities keep their original binary DWG records, handles, owners, `XDATA`, reactors, and unknown proxy payloads bit-for-bit. Editing one wall line re-encodes only that handle while leaving every other entity untouched.
- **Compact 56-Byte Entity Index (`CompactEntityIndex`)**: Packs per-entity metadata (`handle`, `owner_handle`, `layer_id`, 3D `[f32; 6]` bounding box, entity kind, flags, and raw-arena slice) into a fixed 56-byte `#[repr(C)]` struct plus a single contiguous `Vec<u8>` raw-record arena.
- **Exact-Curve Canonical JSON**: Exports lines, arcs, circles, ellipses, NURBS splines, polylines with bulge arcs, texts & rich `MTEXT` (including legacy Windows-1255 Hebrew and UTF-8/UTF-16), dimensions, leaders, hatches, blocks/inserts with attributes, layouts/viewports, raw SAT/SAB 3D solid payloads, and locked foreign proxy entities.
- **Transparent `FileReport` & `"Save As"` Loss Preview**: Every read, write, patch, and version conversion reports `understood`, `kept_opaque`, `approximated`, and `lost` counts and items with Hebrew-first bilingual diagnostics (`message_he`, `message_en`).
- **Handle-Keyed Differential Verifier (`diff`)**: Compares two drawings object-by-object by handle (`u64`) and automatically verifies every same-version `patch` before returning output bytes.
- **Native Rust, CLI Subprocess, and WebAssembly**: Runs natively on servers/CLI (with optional Rayon parallelism) and compiles cleanly to `wasm32-unknown-unknown` with coarse `wasm-bindgen` buffers for isolated browser Web Workers.

---

## Architecture

```mermaid
flowchart LR
    In[".dwg / .dxf Bytes"] --> Detect["Format & Encryption Pre-Check"]
    Detect --> Core["acadrust-core Stream Parser"]
    Core --> Dual["LosslessDrawing Dual-Store"]
    Dual --> Index["CompactEntityIndex (56 B/entity + Raw Arena)"]
    Dual --> Canon["Canonical Drafting JSON + FileReport"]
    Ops["Patch Ops (move_wall / update / add / delete)"] --> Dual
    Dual --> Writer["Same-Version Raw Replay + Dirty Re-Encode"]
    Writer --> Out[".dwg / .dxf Output Bytes"]
    Out --> Diff["Handle-Keyed Differential Verifier"]
```

See [`ARCHITECTURE.md`](ARCHITECTURE.md) for deep technical details and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) for upstream MPL-2.0 / MIT notices.

---

## Installation & Building

### CLI & Rust Library

```bash
cargo build --release
# Binary available at: target/release/nimer-cad-codec
```

### WebAssembly (`wasm32-unknown-unknown`)

```bash
cargo build --release -p nimer-cad-codec \
  --target wasm32-unknown-unknown \
  --no-default-features \
  --features wasm
```

---

## CLI Usage

```bash
# 1. Fast inspection: format, version, entity counts, memory stats & FileReport
nimer-cad-codec inspect plan.dwg --json

# 2. Export exact-curve Canonical Drafting JSON + FileReport
nimer-cad-codec read plan.dwg --out plan.canonical.json

# 3. Apply lossless patch operations and verify zero unintended handle changes
cat > ops.json << 'EOF'
{
  "ops": [
    { "op": "move_wall", "handle": "1A4", "delta": [0.0, 20.0, 0.0] }
  ]
}
EOF
nimer-cad-codec patch plan.dwg --ops ops.json --out plan_patched.dwg --report patch_report.json

# 4. Convert ("save as") between formats or versions with a conversion FileReport
nimer-cad-codec convert plan.dwg --to dxf --version AC1032 --out plan.dxf --report convert_report.json

# 5. Object-by-object differential comparison by handle
nimer-cad-codec diff plan.dwg plan_patched.dwg --json
```

---

## Rust Library Usage

```rust
use nimer_cad_codec::{apply_patch_and_verify, LosslessDrawing, PatchOp, PatchRequest};

fn patch_wall(dwg_bytes: &[u8]) -> nimer_cad_codec::Result<Vec<u8>> {
    let drawing = LosslessDrawing::from_bytes(dwg_bytes)?;
    let summary = drawing.inspect();
    println!(
        "Loaded {} {} with {} live entities ({} B/record)",
        summary.format,
        summary.format_version,
        summary.live_entities,
        summary.memory_stats.record_struct_bytes
    );

    let req = PatchRequest {
        ops: vec![PatchOp::MoveWall {
            handle: Some("1A4".to_string()),
            handles: vec![],
            delta: Some([0.0, 15.0, 0.0]),
            start: None,
            end: None,
        }],
        save_as: None,
    };

    let (patched_bytes, outcome, _diff) = apply_patch_and_verify(dwg_bytes, None, &req)?;
    assert!(outcome.verification_passed);
    assert!(outcome.unintended_modified_handles.is_empty());
    Ok(patched_bytes)
}
```

---

## WebAssembly Entry Points (`--features wasm`)

When compiled with `--features wasm`, the crate exports six coarse functions over `wasm-bindgen`:

- `wasm_inspect(bytes: Uint8Array) -> string` (JSON `InspectSummary`)
- `wasm_read_canonical(bytes: Uint8Array) -> string` (JSON `CanonicalCodecOutput`)
- `wasm_preview_convert_report(bytes: Uint8Array, target_format: string, target_version: string) -> string` (JSON `FileReport`)
- `wasm_patch(bytes: Uint8Array, ops_json: string) -> Uint8Array`
- `wasm_convert(bytes: Uint8Array, target_format: string, target_version: string) -> Uint8Array`
- `wasm_diff(bytes_a: Uint8Array, bytes_b: Uint8Array) -> string` (JSON `DiffReport`)

---

## Safety & Warranty Notice

This software is provided **"AS IS"** without warranty of any kind. It is not licensed architectural, structural, fire-safety, shelter, or building-code compliance software, and outputs must be independently verified by a qualified, licensed professional before use in construction, permitting, or life-safety decisions. Always retain backups of original `.dwg`/`.dxf` files and verify exported outputs in your target CAD software. See [`DISCLAIMER.md`](DISCLAIMER.md) and [`NOTICE`](NOTICE).

## Clean-Room & Trademark Notice

- **Clean-Room Policy**: Developed under strict clean-room rules ([`CONTRIBUTING.md`](CONTRIBUTING.md)). No GPL or AGPL source code is inspected or copied, and **zero** external or customer `.dwg`/`.dxf` files are stored in this repository—every automated test generates its drawings synthetically in memory.
- **No Watermarks or Third-Party Affiliation**: This library never writes proprietary watermarks and is an independent open-source project, not affiliated with or endorsed by any commercial CAD vendor.
- **Licence**: Distributed under the [Mozilla Public License Version 2.0 (`MPL-2.0`)](LICENSE). Includes code adapted from `acadrust` (`MPL-2.0`) and `ACadSharp` (`MIT`); see [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
