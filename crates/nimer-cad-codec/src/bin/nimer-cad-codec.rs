//! CLI binary for `nimer-cad-codec`.
//!
//! Subcommands:
//! - `inspect <file> [--json]`
//! - `read <file> [--out <doc.json>]`
//! - `patch <input> --ops <ops.json> --out <output> [--report <report.json>]`
//! - `convert <input> --to <dxf|dwg> [--version <AC1014..AC1032>] --out <output> [--report <report.json>]`
//! - `diff <file_a> <file_b> [--json]`
//! - `verify-roundtrip <file> [--json]`

use std::env;
use std::fs;
use std::path::Path;
use std::process;

use nimer_cad_codec::{
    apply_patch_and_verify, diff_documents, parse_dxf_version, CadFormat, CodecError,
    LosslessDrawing, PatchOp, PatchRequest,
};

fn print_usage() {
    eprintln!(
        "nimer-cad-codec {} — Lossless .dwg & .dxf CAD codec and differential verifier (MPL-2.0)

USAGE:
  nimer-cad-codec inspect <file> [--json]
  nimer-cad-codec read <file> [--out <doc.json>]
  nimer-cad-codec patch <input> --ops <ops.json> --out <output> [--report <report.json>]
  nimer-cad-codec convert <input> --to <dxf|dwg> [--version <AC1014|AC1015|AC1018|AC1021|AC1024|AC1027|AC1032>] --out <output> [--report <report.json>]
  nimer-cad-codec diff <file_a> <file_b> [--json]
  nimer-cad-codec verify-roundtrip <file> [--json]
",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        print_usage();
        process::exit(if args.is_empty() { 1 } else { 0 });
    }
    if args[0] == "--version" || args[0] == "-V" {
        println!("nimer-cad-codec {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let json_flag = args.iter().any(|a| a == "--json");
    if let Err(err) = run(&args) {
        if json_flag {
            println!(
                "{}",
                serde_json::to_string_pretty(&err.to_json_value()).unwrap_or_default()
            );
        } else {
            eprintln!("Error [{}]: {}", err.error_code(), err);
        }
        process::exit(1);
    }
}

fn run(args: &[String]) -> nimer_cad_codec::Result<()> {
    match args[0].as_str() {
        "inspect" => cmd_inspect(&args[1..]),
        "read" => cmd_read(&args[1..]),
        "patch" => cmd_patch(&args[1..]),
        "convert" => cmd_convert(&args[1..]),
        "diff" => cmd_diff(&args[1..]),
        "verify-roundtrip" => cmd_verify_roundtrip(&args[1..]),
        other => Err(CodecError::InvalidOperation {
            message: format!("Unknown subcommand '{other}'. Run with --help for usage."),
        }),
    }
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].as_str())
}

fn positional_args(args: &[String], flags_with_values: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if flags_with_values.contains(&arg.as_str()) {
            i += 2;
            continue;
        }
        if arg.starts_with("--") {
            i += 1;
            continue;
        }
        out.push(arg.clone());
        i += 1;
    }
    out
}

fn cmd_inspect(args: &[String]) -> nimer_cad_codec::Result<()> {
    let json = args.iter().any(|a| a == "--json");
    let pos = positional_args(args, &[]);
    let Some(file) = pos.first() else {
        return Err(CodecError::InvalidOperation {
            message: "inspect requires <file>".to_string(),
        });
    };

    let drawing = LosslessDrawing::from_file(file)?;
    let summary = drawing.inspect();

    if json {
        println!("{}", serde_json::to_string_pretty(&summary)?);
    } else {
        println!("File:          {file}");
        println!(
            "Format:        {} ({})",
            summary.format.to_uppercase(),
            summary.format_version
        );
        println!("Code Page:     {}", summary.code_page);
        println!(
            "Entities:      {} total ({} live)",
            summary.total_entities, summary.live_entities
        );
        println!(
            "Tables:        {} layers, {} blocks, {} layouts",
            summary.layer_count, summary.block_count, summary.layout_count
        );
        println!(
            "Preservation:  understood={}, kept_opaque={}, approximated={}, lost={}",
            summary.report.counts.understood,
            summary.report.counts.kept_opaque,
            summary.report.counts.approximated,
            summary.report.counts.lost
        );
        println!(
            "Compact Index: {} B/record ({:.1} B/entity index, {:.1} B/entity incl. raw arena)",
            summary.memory_stats.record_struct_bytes,
            summary.memory_stats.avg_index_bytes_per_entity,
            summary
                .memory_stats
                .avg_total_bytes_per_entity_with_raw_arena
        );
    }
    Ok(())
}

fn cmd_read(args: &[String]) -> nimer_cad_codec::Result<()> {
    let out_path = flag_value(args, "--out");
    let pos = positional_args(args, &["--out"]);
    let Some(file) = pos.first() else {
        return Err(CodecError::InvalidOperation {
            message: "read requires <file> [--out <doc.json>]".to_string(),
        });
    };

    let drawing = LosslessDrawing::from_file(file)?;
    let canonical = drawing.to_canonical_output();
    let json_bytes = serde_json::to_vec_pretty(&canonical)?;

    if let Some(out) = out_path {
        fs::write(out, json_bytes)?;
    } else {
        println!("{}", String::from_utf8_lossy(&json_bytes));
    }
    Ok(())
}

fn cmd_patch(args: &[String]) -> nimer_cad_codec::Result<()> {
    let ops_path = flag_value(args, "--ops").ok_or_else(|| CodecError::InvalidOperation {
        message: "patch requires --ops <ops.json>".to_string(),
    })?;
    let out_path = flag_value(args, "--out").ok_or_else(|| CodecError::InvalidOperation {
        message: "patch requires --out <output.dwg|dxf>".to_string(),
    })?;
    let report_path = flag_value(args, "--report");
    let json_stdout = args.iter().any(|a| a == "--json");
    let pos = positional_args(args, &["--ops", "--out", "--report"]);
    let Some(input_file) = pos.first() else {
        return Err(CodecError::InvalidOperation {
            message: "patch requires <input.dwg|dxf>".to_string(),
        });
    };

    let ops_text = fs::read_to_string(ops_path)?;
    // Accept either `{ "ops": [...] }` (`PatchRequest`) or a bare `[...]` JSON array of `PatchOp`.
    let request: PatchRequest = match serde_json::from_str::<PatchRequest>(&ops_text) {
        Ok(req) => req,
        Err(_) => {
            let ops: Vec<PatchOp> = serde_json::from_str(&ops_text)?;
            PatchRequest { ops, save_as: None }
        }
    };

    let input_bytes = fs::read(input_file)?;
    let (patched_bytes, outcome, _diff) =
        apply_patch_and_verify(&input_bytes, Some(input_file), &request)?;

    fs::write(out_path, &patched_bytes)?;
    if let Some(rep_file) = report_path {
        fs::write(rep_file, serde_json::to_vec_pretty(&outcome)?)?;
    }

    if json_stdout {
        println!("{}", serde_json::to_string_pretty(&outcome)?);
    } else {
        println!(
            "Patched {} -> {} ({} bytes): modified={:?}, added={:?}, deleted={:?}, untouched_live={}, verified={}",
            input_file,
            out_path,
            patched_bytes.len(),
            outcome.modified_handles,
            outcome.added_handles,
            outcome.deleted_handles,
            outcome.untouched_live_entities,
            outcome.verification_passed
        );
    }
    Ok(())
}

fn cmd_convert(args: &[String]) -> nimer_cad_codec::Result<()> {
    let to_fmt_str = flag_value(args, "--to").ok_or_else(|| CodecError::InvalidOperation {
        message: "convert requires --to <dwg|dxf>".to_string(),
    })?;
    let out_path = flag_value(args, "--out").ok_or_else(|| CodecError::InvalidOperation {
        message: "convert requires --out <output>".to_string(),
    })?;
    let version_opt = flag_value(args, "--version");
    let report_path = flag_value(args, "--report");
    let json_stdout = args.iter().any(|a| a == "--json");
    let pos = positional_args(args, &["--to", "--version", "--out", "--report"]);
    let Some(input_file) = pos.first() else {
        return Err(CodecError::InvalidOperation {
            message: "convert requires <input>".to_string(),
        });
    };

    let drawing = LosslessDrawing::from_file(input_file)?;
    let target_format = CadFormat::parse_str(to_fmt_str)?;
    let target_version = match version_opt {
        Some(v) => parse_dxf_version(v)?,
        None => drawing.source_version,
    };

    let (out_bytes, report) = drawing.convert_to_bytes(target_format, target_version)?;
    fs::write(out_path, &out_bytes)?;
    if let Some(rep_file) = report_path {
        fs::write(rep_file, serde_json::to_vec_pretty(&report)?)?;
    }

    if json_stdout {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Converted {} -> {} ({} {}, {} bytes): understood={}, kept_opaque={}, approximated={}, lost={}",
            input_file,
            out_path,
            report.format.to_uppercase(),
            report.format_version,
            out_bytes.len(),
            report.counts.understood,
            report.counts.kept_opaque,
            report.counts.approximated,
            report.counts.lost
        );
    }
    Ok(())
}

fn cmd_diff(args: &[String]) -> nimer_cad_codec::Result<()> {
    let json = args.iter().any(|a| a == "--json");
    let pos = positional_args(args, &[]);
    if pos.len() < 2 {
        return Err(CodecError::InvalidOperation {
            message: "diff requires <file_a> <file_b> [--json]".to_string(),
        });
    }
    let file_a = &pos[0];
    let file_b = &pos[1];

    let doc_a = LosslessDrawing::from_file(file_a)?;
    let doc_b = LosslessDrawing::from_file(file_b)?;
    let diff = diff_documents(&doc_a.doc, &doc_b.doc);

    if json {
        println!("{}", serde_json::to_string_pretty(&diff)?);
    } else {
        println!(
            "Diff {} ({}) vs {} ({}): identical={}, total_differences={}",
            Path::new(file_a)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy(),
            diff.version_a,
            Path::new(file_b)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy(),
            diff.version_b,
            diff.identical,
            diff.total_differences
        );
        println!(
            "  Live entities: {} -> {} ({} unchanged, {} modified, {} added, {} removed)",
            diff.live_entities_a,
            diff.live_entities_b,
            diff.unchanged_live_entities,
            diff.modified_entities.len(),
            diff.added_handles.len(),
            diff.removed_handles.len()
        );
        for m in diff.modified_entities.iter().take(20) {
            println!(
                "  * Handle {} ({}, layer '{}', sheet '{}'): {}",
                m.handle,
                m.entity_type,
                m.layer,
                m.sheet,
                m.field_diffs.join("; ")
            );
        }
    }
    Ok(())
}

fn cmd_verify_roundtrip(args: &[String]) -> nimer_cad_codec::Result<()> {
    let json = args.iter().any(|a| a == "--json");
    let pos = positional_args(args, &[]);
    let Some(file) = pos.first() else {
        return Err(CodecError::InvalidOperation {
            message: "verify-roundtrip requires <file> [--json]".to_string(),
        });
    };

    let original = LosslessDrawing::from_file(file)?;
    let (rt_bytes, write_report) = original.write_same_version_bytes()?;
    let roundtripped = LosslessDrawing::from_bytes(&rt_bytes)?;
    let diff = diff_documents(&original.doc, &roundtripped.doc);

    let payload = serde_json::json!({
        "file": file,
        "format": original.source_format.as_str(),
        "format_version": nimer_cad_codec::format_version_code(original.source_version),
        "written_bytes": rt_bytes.len(),
        "identical": diff.identical,
        "total_differences": diff.total_differences,
        "live_entities": diff.live_entities_a,
        "unchanged_live_entities": diff.unchanged_live_entities,
        "memory_stats": original.index.memory_stats(),
        "write_report_counts": write_report.counts,
        "diff": diff,
    });

    if json {
        println!("{}", serde_json::to_string_pretty(&payload)?);
    } else {
        println!(
            "{}: {} {} | live_entities={} | identical={} | diffs={}",
            file,
            original.source_format.as_str().to_uppercase(),
            nimer_cad_codec::format_version_code(original.source_version),
            diff.live_entities_a,
            diff.identical,
            diff.total_differences
        );
    }
    Ok(())
}
