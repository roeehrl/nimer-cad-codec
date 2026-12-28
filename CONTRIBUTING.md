# Contributing to `nimer-cad-codec`

Thank you for your interest in contributing to `nimer-cad-codec`! Because this library serves as an open-source **MPL-2.0** CAD codec used in both server pipelines and browser WebAssembly bundles, every contribution must follow our strict clean-room, privacy, and testing rules.

---

## 1. Clean-Room Contributor Agreement

By submitting a pull request or patch to this repository, you confirm and agree that:

1. **No Copyleft (GPL / AGPL) Code Inspection or Copying**:
   - You (and any AI coding assistant used during your work) have **not** copied from, translated from, or opened the source code, internal documentation, or test expectations of GPL or AGPL CAD libraries (including `LibreDWG`, `libdxfrw`, `SolveSpace`, `PyMuPDF`, `Chili3D`, `xeokit`, or GPL modules of CGAL) while preparing your contribution.
   - Running an external binary tool on your local machine as a black-box check on output files is permitted; reading or copying its source code is strictly prohibited.
2. **Permissive & Public Evidence Only**:
   - Every binary layout or group-code rule you implement must rest on the public DWG/DXF specifications, permissive (MIT / BSD / Apache-2.0 / MPL-2.0) code with preserved attribution in `THIRD_PARTY_NOTICES.md`, or synthetic test evidence documented in comments.
   - Formats must **never** be reverse-engineered by using proprietary CAD software in violation of its licence terms.
3. **Zero Proprietary Watermarks or Third-Party Product Branding**:
   - Never write proprietary watermarks into saved files.
   - Describe capabilities factually (e.g., *"reads and writes `.dwg` and `.dxf` files"*, *"preserves SAT/SAB solid records"*). Do not use third-party trademarks as crate names, module titles, or logos.
4. **100% Synthetic Test Fixtures (Zero External Drawing Files)**:
   - **Never commit customer drawings, private architectural plans, or third-party `.dwg`/`.dxf` files** into this repository.
   - CI rejects any pull request containing `*.dwg` or `*.dxf` files. Every test drawing must be constructed synthetically in memory in Rust test code (see `crates/nimer-cad-codec/tests/synthetic_roundtrip_and_patch.rs`).
5. **Licensing**:
   - Your contribution is your original work and is licensed under the **Mozilla Public License Version 2.0 (`MPL-2.0`)** governing this repository.

---

## 2. Engineering & Language Standards

- **Lossless Preservation First**: Unmodified entities and unknown/foreign proxy objects must survive round-trip writes bit-for-bit. Never silently drop unknown records; surface any format limitation in `FileReport` (`kept_opaque`, `approximated`, or `lost`).
- **Hebrew-First Bilingual Diagnostics**: Every user-facing `FileReport` item, warning, and structured error carries `message_he` (natural Hebrew written first as the primary message) alongside `message_en` (English).
- **WebAssembly Compatibility**: Keep `crates/nimer-cad-codec` free of OS-only assumptions so `wasm32-unknown-unknown` builds cleanly. Crossings between JavaScript and WebAssembly must remain coarse (flat byte buffers or single JSON envelopes).

---

## 3. Pre-PR Verification Checklist

Before opening a pull request, run all checks locally:

```bash
cargo fmt -p nimer-cad-codec -- --check
cargo clippy -p nimer-cad-codec --all-targets -- -D warnings
cargo test --workspace
cargo check -p nimer-cad-codec --target wasm32-unknown-unknown --no-default-features --features wasm
```
