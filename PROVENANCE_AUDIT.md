# Provenance Audit — `nimer-cad-codec`

**Audit Date:** 28 December 2026  
**Repository Licence:** Mozilla Public License 2.0 (`MPL-2.0`)  
**Audited Base:** [`hakanaktt/acadrust`](https://github.com/hakanaktt/acadrust) v0.7.0 at commit `a5ffa3e`

---

## 1. Purpose of This Audit

`nimer-cad-codec` provides a lossless `.dwg` (R10–2018 / `AC1006`–`AC1032`) and `.dxf` reader, writer, single-entity patcher, and differential verifier for native Rust servers, CLI pipelines, and browser WebAssembly workers.

Before adopting `acadrust` v0.7.0 as the initial stream parser/writer inside `crates/acadrust-core`, we audited its licence files, third-party notices, commit history, contributor history, compile-time assets, and transitive crate dependencies to verify licence compatibility and establish our module replacement order.

---

## 2. Upstream Licence and Attribution Verification

| Item | Verified Finding |
| --- | --- |
| Upstream repository | `https://github.com/hakanaktt/acadrust` |
| Pinned version & commit | Tag `v0.7.0` (`37cfc92`), audited head `a5ffa3e` (685 commits in audited shallow/grafted history) |
| Primary licence | `MPL-2.0` (`LICENSE` matches verbatim Mozilla Public License Version 2.0, without Exhibit B "Incompatible With Secondary Licenses" notice) |
| Attributed upstream port | [`ACadSharp`](https://github.com/DomCR/ACadSharp), Copyright (c) 2021 Albert Domenech, **MIT License** (`THIRD_PARTY_NOTICES.md` attributes `DwgStreamReaderBase`, `DwgLZ77AC21Decompressor`, `DwgFileHeaderWriterAC18`, and `DwgObjectWriter` in `src/io/dwg`) |
| Primary format reference | Publicly downloadable Open Design Alliance (ODA) DWG Format Specification (`THIRD_PARTY_NOTICES.md`) |
| Cryptographic primitives | `src/io/dwg/security.rs` implements RFC 1321 MD5 and RC4 cleanly from public specifications |

Both the MPL-2.0 text (`LICENSE`) and the ACadSharp MIT attribution (`THIRD_PARTY_NOTICES.md`) are preserved verbatim at the root of this repository in full compliance with MPL-2.0 §3.1–§3.4 and the MIT License.

---

## 3. Commit History & Source Tree Inspection

### 3.1 Commit & Contributor Review

We inspected `git log` across the 685 commits leading to `a5ffa3e` (`git shortlog -sn --all` shows 28 contributors led by Hakan Seven, newwo, Adrian Savu, ramox81, Hokkkai, schoeller, pmashford). Recent commits (`v0.7.0`..`a5ffa3e`) follow a strict red-test-first PR workflow focused on XDATA size checks, R12 APPID recovery, DXF table flags, UCS view handle ordering, and dynamic block parameters.

### 3.2 Modules Pruned Before Embedding `crates/acadrust-core`

To minimize attack surface, eliminate non-codec dependencies, and remove optional vertical-toolset modules and external binary test fixtures, the following upstream directories and Cargo features were **excluded** from `crates/acadrust-core`:

1. **`src/render/`** (`wgpu`, `fontdue`, `image`, `earcut`, `pollster`) — rendering belongs to dedicated downstream engines (`nimer-cad-text`, `nimer-render`).
2. **`src/io/import/`, `src/io/export/`, `src/io/interchange/`** (`quick-xml`) — 3D mesh importers/exporters outside `.dwg`/`.dxf` scope.
3. **`src/classes/aec/`, `src/classes/map3d/`, `src/classes/raster/`** — optional vertical toolset decoders (one of which, `src/classes/aec/record.rs`, noted cross-checking field order against external specs). With these omitted, vertical toolset records remain opaque unknown entities/objects and are preserved bit-for-bit (`kept_opaque`).
4. **All upstream binary test drawings (`tests/`, `examples/`, `assets/`)** — **zero** `.dwg`, `.dxf`, `.sat`, `.bin`, or `.ttf` fixtures from upstream or any external test suite were copied into this repository. The two unit tests inside `src/` that used `include_str!` / `include_bytes!` on external fixture files (`dwg_writer.rs` and `object_reader/objects.rs`) were rewritten to generate their inputs 100% synthetically in memory.

### 3.3 Source Comment Scan & Module Replacement Priority

A full-text scan of `crates/acadrust-core/src` confirmed:
- Zero GPL/AGPL headers or copied GPL functions.
- Zero proprietary watermarks or brand checks.
- A small number of comments in `src/io/dwg/dwg_stream_readers/object_reader/entities.rs` (`COMMON_3DSOLID` wireframe layout and 159-byte SAT substitution cipher), `object_writer/objects.rs` (`xdata_value_type` DXF group-code table), and `dxf/writer/section_writer.rs` mention that public binary field layouts match both the ODA specification and public `dwg.spec` documentation.

Following our architecture roadmap:
1. **Completed in `v0.1.0` (`crates/nimer-cad-codec`)**: Our own `CompactEntityIndex` (56-byte `CompactEntityRecord` + contiguous `raw_arena`), `LosslessDrawing` dual-store, `FileReport` & conversion-loss analyzer, canonical JSON exporter, single-entity/batch patcher, and handle-keyed `diff_documents` verifier sit cleanly above `acadrust-core`.
2. **Completed Round-Trip Fixes in `v0.1.0`**:
   - Paper-space `VIEWPORT` grid behavior bits (`beyond_limits`, `adaptive`, `subdivision`, `follow_dynamic`, bits 18..21 of group 90) preserved across all R2000+ (`AC1015`–`AC1032`) DWG and DXF writers.
   - `3DSOLID` / `REGION` / `BODY` / `SURFACE` preservation in R2013+ (`AC1027` / `AC1032`): verbatim `raw_record` passthrough paired with `AcDsPrototype_1b` SAB queuing for untouched solids, plus full preservation of `wireframe_point_present`, `point_of_reference`, `wires`, and `silhouettes` on re-encoded AcDs records.
   - Structured `EncryptedDrawing` pre-detection for password-protected `.dwg` headers (`SecurityType` bit `0x0001`, encrypted section descriptors, and `AcDb:Security` sections).
   - Case-insensitive `ByLayer` linetype normalization and handle-matched DXF <-> DWG differential verification.
3. **Priority Order for Future Stream-Layer Replacement**:
   - **Priority 1**: `COMMON_3DSOLID` inline wireframe stream reader/writer (`object_reader/entities.rs` / `object_writer/entities.rs`) — to be unified with `nimer-cad-solids`.
   - **Priority 2**: Full stream-level lazy entity decoding directly from `CompactEntityIndex::raw_arena` so `CadDocument` materializes parsed `EntityType` structs only for inspected or mutated handles.
   - **Priority 3**: Clean-room container writers per DWG generation (`AC1015`, `AC1018`, `AC1021`, `AC1024`/`AC1027`/`AC1032`).

---

## 4. Transitive Dependency Licence Table

Every direct dependency of `acadrust-core` and `nimer-cad-codec` uses a permissive OSI-approved licence compatible with `MPL-2.0` and browser WebAssembly distribution:

| Crate | Licence | Role |
| --- | --- | --- |
| `thiserror` | `MIT OR Apache-2.0` | Structured error derivation |
| `serde`, `serde_json` | `MIT OR Apache-2.0` | Canonical JSON & `FileReport` serialization |
| `base64` | `MIT OR Apache-2.0` | Lossless SAT/SAB binary payload encoding in JSON |
| `byteorder`, `memchr` | `Unlicense OR MIT` | Binary stream reading/writing |
| `flate2` | `MIT OR Apache-2.0` | DWG zlib/deflate section compression |
| `encoding_rs` | `(Apache-2.0 OR MIT) AND BSD-3-Clause` | Legacy CAD code-page transcoding (including Windows-1255 Hebrew) |
| `oem_cp` | `MIT` | DOS/OEM code-page tables for R10–R14 drawings |
| `indexmap`, `foldhash` | `Apache-2.0 OR MIT` | Deterministic ordered maps and fast hashing |
| `bitflags`, `once_cell` | `MIT OR Apache-2.0` | Bitflags and lazy statics |
| `itoa`, `ryu` | `MIT OR Apache-2.0` | Fast DXF numeric formatting |
| `web-time` | `MIT OR Apache-2.0` | Cross-platform time support on `wasm32-unknown-unknown` |
| `whichever` | `MIT OR Apache-2.0` | Zero-cost enum trait dispatch |
| `memmap2` *(native only)* | `MIT OR Apache-2.0` | Memory-mapped file reading on native targets |
| `rayon` *(native optional)* | `MIT OR Apache-2.0` | Optional multi-core DWG decompression/encoding |
| `wasm-bindgen` *(wasm optional)* | `MIT OR Apache-2.0` | Coarse JS <-> WebAssembly boundary bindings |
