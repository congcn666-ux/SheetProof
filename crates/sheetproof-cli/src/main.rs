use std::process::ExitCode;

#[cfg(not(windows))]
fn main() -> ExitCode {
    eprintln!("当前只支持 Windows 本地文件探测。");
    ExitCode::from(2)
}

#[cfg(windows)]
fn main() -> ExitCode {
    windows::run().into()
}

#[cfg(windows)]
mod check;
#[cfg(windows)]
mod windows {
    use clap::{value_parser, Arg, Command};
    use serde_json::{json, Value};
    use sheetproof_core::{
        engine::{inspect, Code, FilePreview, Role, ScanControl},
        policy::{Policy, PolicyError},
        spreadsheet::{column_letter, Confidence, SheetState},
    };
    use std::{
        io::{self, Write},
        path::PathBuf,
    };

    const USAGE:&str="sheetproof inspect --source <原表.xlsx> --published <发布表.xlsx>\nsheetproof validate-policy --source <原表.xlsx> --published <发布表.xlsx> --policy <规则.json>\nsheetproof check --source <原表.xlsx> --published <发布表.xlsx> --policy <规则.json> [--report <新报告.json>]\nsheetproof scan-single --file <待查表.xlsx>\ninspect 只读探测结构，validate-policy 验证规则绑定，check 只读核验并输出 JSON 摘要，scan-single 执行单文件结构检查（不可用于双表放行）。可按 Ctrl+C 取消核验。";

    fn file_json(file: &FilePreview) -> Value {
        let sheets:Vec<_>=file.sheets.iter().map(|sheet|{
            let bounds=sheet.bounds.map(|r|format!("{}{}:{}{}",
                column_letter(r.first_col).unwrap_or_default(),r.first_row,
                column_letter(r.last_col).unwrap_or_default(),r.last_row));
            let candidates:Vec<_>=sheet.candidates.iter().map(|c|json!({
                "row":c.row,"columns":c.columns,
                "confidence":match c.confidence{Confidence::Likely=>"likely",Confidence::Review=>"review"}
            })).collect();
            json!({"order":sheet.order,"part":sheet.part,"bounds":bounds,
                "state":match sheet.state{SheetState::Visible=>"visible",SheetState::Hidden=>"hidden",SheetState::VeryHidden=>"very_hidden"},
                "cells":sheet.cell_count,"cell_issues":sheet.cell_issues,"hidden_rows":sheet.hidden_rows,
                "merged_ranges":sheet.merged_ranges,"candidates":candidates})
        }).collect();
        json!({
            "role":match file.role{Role::Source=>"source",Role::Published=>"published"},
            "part_count":file.part_count,"orphan_count":file.orphan_count,
            "flagged_parts":file.flagged_parts,"external_links":file.external_links,
            "missing_targets":file.missing_targets,"unbound_sheets":file.unbound_sheets,
            "cache_definitions":file.cache_definitions,"cache_records_parts":file.cache_records_parts,
            "sheets":sheets,"incomplete":file.incomplete
        })
    }

    fn exit(code: Code) -> u8 {
        match code {
            Code::Cancelled => 5,
            Code::ReadFailed
            | Code::InputChanged
            | Code::Timeout
            | Code::WorkLimit
            | Code::PartLimit
            | Code::ExpandedLimit
            | Code::TooManyEntries
            | Code::InputTooLarge
            | Code::IndexBudget
            | Code::XmlDepth
            | Code::TextLimit
            | Code::EventLimit
            | Code::InvalidXml
            | Code::UnreadTail => 4,
            _ => 2,
        }
    }

    pub(super) fn run() -> u8 {
        let arg = |name: &'static str| {
            Arg::new(name)
                .long(name)
                .required(true)
                .value_parser(value_parser!(PathBuf))
        };
        let args = Command::new("sheetproof")
            .subcommand_required(true)
            .disable_help_subcommand(true)
            .subcommand(
                Command::new("inspect")
                    .arg(arg("source"))
                    .arg(arg("published")),
            )
            .subcommand(
                Command::new("validate-policy")
                    .arg(arg("source"))
                    .arg(arg("published"))
                    .arg(arg("policy")),
            )
            .subcommand(
                Command::new("check")
                    .arg(arg("source"))
                    .arg(arg("published"))
                    .arg(arg("policy"))
                    .arg(arg("report").required(false)),
            )
            .subcommand(Command::new("scan-single").arg(arg("file")))
            .try_get_matches();
        let args = match args {
            Ok(args) => args,
            Err(e) if e.kind() == clap::error::ErrorKind::DisplayHelp => {
                return if writeln!(io::stdout().lock(), "{USAGE}").is_ok() {
                    0
                } else {
                    4
                };
            }
            Err(_) => {
                // clap 的原始错误可能带入路径、参数或用户内容。
                let _ = writeln!(io::stderr().lock(), "InvalidArguments\n{USAGE}");
                return 2;
            }
        };
        let Some((op, opts)) = args.subcommand() else {
            return 2;
        };
        if op == "scan-single" {
            let Some(file) = opts.get_one::<PathBuf>("file") else {
                return 2;
            };
            let report = match sheetproof_core::single_file::inspect_single_file(
                file,
                &ScanControl::default(),
            ) {
                Ok(r) => r,
                Err(d) => {
                    let _ = writeln!(io::stderr().lock(), "{d}");
                    return exit(d.code);
                }
            };
            let doc = match serde_json::to_value(&report) {
                Ok(v) => v,
                Err(_) => return 4,
            };
            if emit(&doc) != 0 {
                return 4;
            }
            return if report.incomplete { 4 } else { 0 };
        }
        let (Some(a), Some(b)) = (
            opts.get_one::<PathBuf>("source"),
            opts.get_one::<PathBuf>("published"),
        ) else {
            return 2;
        };
        if matches!(op, "validate-policy" | "check") {
            let Some(path) = opts.get_one::<PathBuf>("policy") else {
                return 2;
            };
            if op == "check" {
                return super::check::run(
                    a,
                    b,
                    path,
                    opts.get_one::<PathBuf>("report").map(PathBuf::as_path),
                );
            }
            let policy = match Policy::open(path) {
                Ok(p) => p,
                Err(e) => {
                    let _ = writeln!(io::stderr().lock(), "Policy: {e}");
                    return if e == PolicyError::Unreadable { 4 } else { 2 };
                }
            };
            if let Err(d) = policy.validate_files(a, b) {
                let _ = writeln!(io::stderr().lock(), "{d}");
                return exit(d.code);
            }
            if let Err(e) = policy.recheck(path) {
                let _ = writeln!(io::stderr().lock(), "Policy: {e}");
                return 4;
            }
            return emit(
                &json!({"operation":"validate-policy","policy_version":1,"bindings":"valid","privacy":"not_checked","statistics":"not_checked"}),
            );
        }
        let result = match inspect(a, b, &ScanControl::default()) {
            Err(d) => {
                let _ = writeln!(io::stderr().lock(), "{d}");
                return exit(d.code);
            }
            Ok(files) => files,
        };
        let incomplete = result.iter().any(|f| f.incomplete);
        let doc = json!({"operation":"inspect","privacy":"not_checked","statistics":"not_checked",
            "files":[file_json(&result[0]),file_json(&result[1])]});
        if emit(&doc) != 0 {
            return 4;
        }
        if incomplete {
            let _ = writeln!(io::stderr().lock(), "InspectionIncomplete");
            return 4;
        }
        0
    }
    fn emit(doc: &Value) -> u8 {
        let mut out = io::stdout().lock();
        if writeln!(out, "{doc}").and_then(|_| out.flush()).is_err() {
            let _ = writeln!(io::stderr().lock(), "OutputFailed");
            return 4;
        }
        0
    }
}
