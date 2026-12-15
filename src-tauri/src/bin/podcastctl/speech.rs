//! Project speech commands. The caller has already checked the project identity.
use super::{Args, unknown_command};
use podcast_desktop_lib::live::{Error, Result, Store};
use serde_json::{Value, json};
use std::{io::Write, path::Path};

pub(super) fn run(store: &Store, args: &Args) -> Result<Value> {
    let command = args.subcommand.as_str();
    Ok(match command {
        "cues" => serde_json::to_value(store.speech_cues()?)?,
        "review-audio" => {
            let audio = store.speech_review_audio(
                args.required("--asset")?,
                args.number("--stream")? as usize,
                args.number("--start-us")?,
                args.number("--end-us")?,
            )?;
            let path = Path::new(args.required("--output")?);
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|error| Error::new("OUTPUT_IO", error.to_string()))?;
            file.write_all(&audio)
                .map_err(|error| Error::new("OUTPUT_IO", error.to_string()))?;
            json!({"path": path})
        }
        "review-detail" => serde_json::to_value(store.speech_review_detail(
            args.number("--id")? as i64,
            args.flags.get("--cue").map(String::as_str),
        )?)?,
        "resolve-review" => {
            let request = args.input()?;
            store.speech_resolve_review(request)?;
            Value::Null
        }
        "apply-start-repairs" => json!({"applied": store.speech_apply_start_repairs(
            args.required("--asset")?, args.number("--stream")? as usize,
            &Store::open(Path::new(args.required("--input")?))?,
        )?}),
        "repair-review" => serde_json::to_value(store.speech_repair_review(
            args.required("--asset")?,
            args.number("--stream")? as usize,
            args.flags.get("--stage").map(String::as_str),
        )?)?,
        "repair-start" => json!({"queued": store.speech_repair_start(
            args.required("--asset")?, args.number("--stream")? as usize,
        )?}),
        "issues" => serde_json::to_value(
            store.speech_issues(
                args.required("--asset")?,
                args.number("--stream")? as usize,
                args.required("--stage")?,
                args.required("--state")?,
                args.flags
                    .get("--offset")
                    .map(|_| args.number("--offset"))
                    .transpose()?
                    .unwrap_or(0),
                args.flags
                    .get("--limit")
                    .map(|_| args.number("--limit"))
                    .transpose()?
                    .unwrap_or(20),
            )?,
        )?,
        "models" => Store::speech_models()?,
        "status" => serde_json::to_value(store.speech_status()?)?,
        "prepare" => {
            store.speech_prepare()?;
            serde_json::to_value(store.speech_status()?)?
        }
        "run" => {
            if args.flags.contains_key("--keep-warm") {
                store.speech_run_desktop()?;
            } else {
                store.speech_run()?;
            }
            serde_json::to_value(store.speech_status()?)?
        }
        "enqueue" | "annotate" | "punctuate" | "focus" | "pause" | "resume" | "retry-failed"
        | "cancel" | "retry" => {
            let asset = args.required("--asset")?;
            let stream = args.stream("--stream")?;
            match command {
                "enqueue" => store.speech_enqueue(asset, stream)?,
                "annotate" => store.speech_annotate(asset, stream)?,
                "punctuate" => store.speech_punctuate(asset, stream)?,
                "focus" => store.speech_focus(asset, stream, args.number("--start-us")?)?,
                "pause" => store.speech_pause(asset, stream)?,
                "resume" => store.speech_resume(asset, stream)?,
                "retry-failed" => store.speech_retry_failed(asset, stream)?,
                "cancel" => store.speech_cancel(asset, stream)?,
                "retry" => match args.flags.get("--cue") {
                    Some(ids) => store.speech_retry_cues(
                        asset,
                        stream,
                        &ids.split(',').map(str::to_owned).collect::<Vec<_>>(),
                    )?,
                    None => store.speech_retry(asset, stream)?,
                },
                _ => unreachable!(),
            }
            serde_json::to_value(store.speech_status()?)?
        }
        _ => return Err(unknown_command()),
    })
}
