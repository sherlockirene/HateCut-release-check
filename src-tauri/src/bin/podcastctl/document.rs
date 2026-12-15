//! Manuscript commands and their shorthand operations. The project-free
//! mark dictionary and the raw timeline document response stay in the CLI entry.
use super::{Args, summary, unknown_command};
use podcast_desktop_lib::live::{self, Error, Result, Store};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrganizeInput {
    base_revision: u64,
    base_change: u64,
    operations: Vec<podcast_desktop_lib::manuscript::Organize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrganizeOne {
    base_revision: u64,
    base_change: u64,
    #[serde(flatten)]
    operation: podcast_desktop_lib::manuscript::Organize,
}

fn organize_operation(group: &str, command: &str) -> &'static str {
    match (group, command) {
        ("outline", "add") => "add_heading",
        ("outline", "update") => "update_heading",
        ("outline", "remove") => "remove_heading",
        ("paragraph", "split") => "split_paragraph",
        ("paragraph", "join") => "join_paragraph",
        ("mark", "add") => "add_mark",
        ("mark", "update") => "update_mark",
        ("mark", "remove") => "remove_mark",
        ("document", "correct") => "correct_text",
        _ => unreachable!(),
    }
}

// Keep the full compatibility response unless the caller opts into smaller receipts.
fn brief_patch(result: &mut Value, receipt: bool) {
    if receipt {
        if let Some(object) = result.as_object_mut() {
            object.remove("changes");
        }
    } else if let Some(changes) = result["changes"].as_array_mut() {
        for change in changes {
            if let Some(fields) = change.as_object_mut() {
                fields.retain(|name, _| {
                    matches!(
                        name.as_str(),
                        "op" | "index" | "removedMs" | "joins" | "audio" | "reason"
                    )
                });
            }
        }
    }
}

pub(super) fn run(store: &Store, args: &Args) -> Result<Value> {
    let action = (args.command.as_str(), args.subcommand.as_str());
    Ok(match action {
        ("document", "info") => store.manuscript_info()?,
        ("document", "align") => {
            let selection: podcast_desktop_lib::manuscript::Quote = args.input()?;
            store.align_selection(&selection)?;
            store.manuscript_info()?
        }
        ("outline", "read") => store.manuscript()?.outline(),
        ("document", "find") => store.manuscript()?.find(
            args.required("--text")?,
            args.flags.get("--section").map(String::as_str),
            args.optional_count("--limit")?.unwrap_or(30),
        )?,
        ("document", "delete-text") => {
            let quote: Value = args.input()?;
            if let Some(id) = args.flags.get("--operation-id") {
                if !args.flags.contains_key("--apply") {
                    return Err(Error::new(
                        "INVALID_ARGUMENT",
                        "--operation-id 须与 --apply 一起使用。",
                    ));
                }
                let identity = format!("cli:{}", serde_json::to_string(&quote)?);
                if let Some(receipt) = store.manuscript_operation(id, Some(&identity))? {
                    receipt
                } else {
                    match store.prepare_quoted_deletions(serde_json::from_value(quote)?) {
                        Ok(plan) => store.apply_text_delete_once(plan, false, id, &identity)?,
                        Err(failure) => store
                            .manuscript_operation(id, Some(&identity))?
                            .ok_or(failure)?,
                    }
                }
            } else {
                let plan = store.prepare_quoted_deletions(serde_json::from_value(quote)?)?;
                if args.flags.contains_key("--apply") {
                    serde_json::to_value(store.apply_text_delete(plan, false)?)?
                } else {
                    json!({"text": plan.text, "applied": false})
                }
            }
        }
        ("document", "traces") => {
            store.manuscript_traces(args.flags.get("--id").map(String::as_str))?
        }
        ("document", "patch") => {
            let check = args.flags.contains_key("--check");
            let plan = args.flags.get("--apply-plan").map(String::as_str);
            let mut result = store.patch_manuscript(
                args.input()?,
                check,
                plan,
                args.flags.get("--output").map(Path::new),
            )?;
            if args.flags.contains_key("--brief") {
                brief_patch(&mut result, check || plan.is_some());
            }
            result
        }
        ("document", "export") => {
            let path = Path::new(args.required("--output")?);
            let sample_count = store.export_manuscript_selection(args.input()?, path)?;
            json!({"path":path,"sampleRate":podcast_desktop_lib::wave::RATE,"sampleCount":sample_count})
        }
        ("document", "organize") => {
            if let Some(id) = args.flags.get("--operation-id") {
                let payload: Value = args.input()?;
                let identity = format!("organize:{payload}");
                let input: OrganizeInput = serde_json::from_value(payload)?;
                store.organize_manuscript_once(
                    input.base_revision,
                    input.base_change,
                    input.operations,
                    id,
                    &identity,
                )?
            } else {
                let input: OrganizeInput = args.input()?;
                summary(&store.organize_manuscript(
                    input.base_revision,
                    input.base_change,
                    input.operations,
                )?)
            }
        }
        ("outline" | "mark", "add" | "update" | "remove")
        | ("paragraph", "split" | "join")
        | ("document", "correct") => {
            let mut input: Value = args.input()?;
            let fields = input
                .as_object_mut()
                .ok_or_else(|| Error::new("INVALID_ARGUMENT", "整理操作需要一个 JSON 对象。"))?;
            fields.insert(
                "op".to_owned(),
                json!(organize_operation(action.0, action.1)),
            );
            let input: OrganizeOne = serde_json::from_value(input)?;
            summary(&store.organize_manuscript(
                input.base_revision,
                input.base_change,
                vec![input.operation],
            )?)
        }
        ("document", "read")
            if [
                "--max-chars",
                "--cursor",
                "--section",
                "--mark",
                "--emotion",
            ]
            .iter()
            .any(|flag| args.flags.contains_key(*flag))
                || !["--source", "--limit", "--offset"]
                    .iter()
                    .any(|flag| args.flags.contains_key(*flag))
                    && !store.snapshot()?.assets.is_empty() =>
        {
            store.manuscript()?.read(
                args.optional_count("--max-chars")?,
                args.flags.get("--cursor").map(String::as_str),
                args.flags.get("--section").map(String::as_str),
                args.flags.get("--mark").map(String::as_str),
                args.flags.get("--emotion").map(String::as_str),
            )?
        }
        ("document", "read") => {
            let snapshot = store.snapshot()?;
            let sources = live::document(&snapshot, args.flags.contains_key("--source"))?;
            let total = sources.len();
            let offset = if args.flags.contains_key("--offset") {
                args.number("--offset")? as usize
            } else {
                0
            };
            let limit = if args.flags.contains_key("--limit") {
                args.number("--limit")? as usize
            } else {
                total
            };
            let ranges: Vec<_> = sources.into_iter().skip(offset).take(limit).collect();
            let next_offset = offset.saturating_add(ranges.len());
            json!({ "revision": snapshot.revision, "ranges": ranges, "total": total,
                "nextOffset": (next_offset < total && !ranges.is_empty()).then_some(next_offset) })
        }
        ("mark", "find")
            if ["--type", "--origin", "--section"]
                .iter()
                .any(|flag| args.flags.contains_key(*flag))
                || !store.snapshot()?.assets.is_empty() =>
        {
            store.manuscript()?.find_marks(
                args.flags.get("--type").map(String::as_str),
                args.flags.get("--origin").map(String::as_str),
                args.flags.get("--section").map(String::as_str),
                args.flags.get("--preset").map(String::as_str),
            )?
        }
        ("mark", "find") => {
            let snapshot = store.snapshot()?;
            json!({"revision":snapshot.revision, "matches":live::find_marks(&snapshot,args.flags.get("--preset").map(String::as_str))?})
        }
        _ => return Err(unknown_command()),
    })
}
