use podcast_desktop_lib::live::{self, Error, Operation, Result, Snapshot, Store};
use podcast_desktop_lib::{agent, media};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, io::Write, path::Path};

#[path = "podcastctl/document.rs"]
mod document;
#[path = "podcastctl/help.rs"]
mod help;
#[path = "podcastctl/speech.rs"]
mod speech;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IntentInput {
    base_revision: u64,
    title: String,
    operations: Vec<Operation>,
}

struct Args {
    command: String,
    subcommand: String,
    flags: HashMap<String, String>,
}

impl Args {
    fn parse(raw: Vec<String>) -> Result<Self> {
        let mut flags = HashMap::new();
        let mut words = Vec::new();
        let perf = raw.iter().any(|arg| PERF_FLAGS.contains(&arg.as_str()))
            || raw.first().is_some_and(|arg| arg == "perf");
        let mut items = raw.into_iter();
        while let Some(item) = items.next() {
            if perf && flags.contains_key(&item) {
                return Err(Error::new("INVALID_ARGUMENT", "不能重复指定性能测试参数。"));
            }
            match item.as_str() {
                "--json" => {}
                "--quick"
                | "--matrix"
                | "--timeline"
                | "--compare-pipeline"
                | "--compare-pipeline-seek"
                | "--profile-ort"
                | "--compare-asr-threads"
                | "--compare-prefetch"
                | "--live"
                | "--brief"
                | "--check"
                | "--source"
                | "--follow-latest"
                | "--apply"
                | "--keep-warm" => {
                    flags.insert(item, "true".into());
                }
                "--pipeline-matrix" | "--backend" | "--pairs" | "--project-id" | "--project"
                | "--input" | "--preset" | "--intent" | "--base-revision" | "--offset"
                | "--limit" | "--max-chars" | "--primary-stream" | "--asset" | "--stream"
                | "--start-us" | "--end-us" | "--before-us" | "--output" | "--keep-streams"
                | "--word" | "--cursor" | "--section" | "--mark" | "--emotion" | "--type"
                | "--origin" | "--text" | "--apply-plan" | "--operation-id" | "--after"
                | "--id" | "--cue" | "--stage" | "--state" | "--thread" | "--name" => {
                    let value = items
                        .next()
                        .filter(|value| !value.starts_with("--"))
                        .ok_or_else(|| {
                            Error::new("ARGUMENT_REQUIRED", format!("{item} 缺少值。"))
                        })?;
                    flags.insert(item, value);
                }
                _ if perf && item.starts_with("--") => {
                    return Err(Error::new("UNKNOWN_FLAG", "未知性能测试参数。"));
                }
                _ if item.starts_with("--") => {
                    return Err(Error::new("UNKNOWN_FLAG", format!("未知选项 {item}。")));
                }
                _ => words.push(item),
            }
        }
        let [command, subcommand]: [String; 2] = words
            .try_into()
            .map_err(|_| Error::new("COMMAND_REQUIRED", "请输入命令组和操作。"))?;
        Ok(Self {
            command,
            subcommand,
            flags,
        })
    }

    fn required(&self, flag: &str) -> Result<&str> {
        self.flags
            .get(flag)
            .map(String::as_str)
            .ok_or_else(|| Error::new("ARGUMENT_REQUIRED", format!("缺少 {flag}。")))
    }

    fn number(&self, flag: &str) -> Result<u64> {
        self.required(flag)?
            .parse()
            .map_err(|_| Error::new("INVALID_ARGUMENT", format!("{flag} 需要非负整数。")))
    }

    fn optional_count(&self, flag: &str) -> Result<Option<usize>> {
        self.flags
            .get(flag)
            .map(|_| {
                self.number(flag).and_then(|value| {
                    usize::try_from(value)
                        .map_err(|_| Error::new("INVALID_ARGUMENT", "数量超出范围。"))
                })
            })
            .transpose()
    }

    fn stream(&self, flag: &str) -> Result<usize> {
        usize::try_from(self.number(flag)?)
            .map_err(|_| Error::new("INVALID_ARGUMENT", "音轨编号超出范围。"))
    }

    fn input<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        let file = std::fs::read(self.required("--input")?)
            .map_err(|error| Error::new("INPUT_IO", error.to_string()))?;
        Ok(serde_json::from_slice(&file)?)
    }
}

fn summary(snapshot: &Snapshot) -> Value {
    json!({"revision": snapshot.revision, "change": snapshot.change, "intents": snapshot.intents})
}

fn unknown_command() -> Error {
    Error::new("UNKNOWN_COMMAND", "命令不存在。请查看 --help。")
}

fn run(args: Args) -> Result<Value> {
    let action = (args.command.as_str(), args.subcommand.as_str());
    if action.0 == "storage" {
        if args.flags.keys().any(|key| key != "--apply") {
            return Err(Error::new("STORAGE_ARGUMENT", "仅支持 --apply。"));
        }
        return podcast_desktop_lib::storage::run(action.1, args.flags.contains_key("--apply"));
    }
    if action == ("update", "verify") {
        return podcast_desktop_lib::updates::verify_directory(args.required("--input")?);
    }
    if matches!(action, ("update", "check" | "download")) {
        let output = if args.subcommand == "download" {
            Some(args.required("--output")?)
        } else {
            None
        };
        return podcast_desktop_lib::updates::cli(
            args.flags.get("--input").map(String::as_str),
            output,
        );
    }
    if args.command == "components" {
        if matches!(args.subcommand.as_str(), "profiles" | "select")
            && args.flags.keys().any(|key| key != "--id")
        {
            return Err(Error::new(
                "PROFILE_ARGUMENT",
                "推理后端仅接受本机方案标识、python 或 auto。",
            ));
        }
        return podcast_desktop_lib::components::action(
            &args.subcommand,
            args.flags.get("--id").map_or("", String::as_str),
            args.flags.get("--input").map(String::as_str),
        );
    }
    if action == ("project", "current") {
        return agent::current();
    }
    if args.command == "agent" {
        if cfg!(hatecut_manual_preview) {
            return Err(Error::new(
                "PREVIEW_AGENT_DISABLED",
                "手测预览不连接 Codex。",
            ));
        }
        return Ok(match args.subcommand.as_str() {
            "progress" => agent::progress(
                Path::new(args.required("--project")?),
                args.flags
                    .get("--input")
                    .map(|_| args.input())
                    .transpose()?,
            )?,
            "bind-session" => json!({ "threadId": agent::debug::bind_session(
                Path::new(args.required("--project")?),
                args.flags.get("--thread").map(String::as_str),
            )? }),
            "status" => serde_json::to_value(agent::status()?)?,
            "install" => serde_json::to_value(agent::install(&agent::bundled_cli()?)?)?,
            "handoff" => {
                serde_json::to_value(agent::handoff(Path::new(args.required("--project")?))?)?
            }
            _ => {
                return Err(Error::new(
                    "UNKNOWN_COMMAND",
                    "命令不存在。请查看 podcastctl agent --help。",
                ));
            }
        });
    }
    if action == ("mark", "types") {
        return live::dictionary();
    }
    if action == ("media", "probe") {
        return Ok(serde_json::to_value(media::probe(Path::new(
            args.required("--input")?,
        ))?)?);
    }
    if action == ("project", "create")
        && (args.flags.contains_key("--output") || args.flags.contains_key("--name"))
    {
        if args.flags.contains_key("--project") {
            return Err(Error::new(
                "INVALID_ARGUMENT",
                "请选择 --project 文件路径，或使用 --output 和 --name 创建项目文件夹。",
            ));
        }
        let path = Store::create_project_in(
            Path::new(args.required("--output")?),
            args.required("--name")?,
            vec![],
            false,
        )?;
        let mut result = summary(&Store::open(&path)?.snapshot()?);
        result["path"] = json!(path);
        return Ok(result);
    }
    let project = Path::new(args.required("--project")?);
    if action == ("project", "delete") {
        if args.flags.contains_key("--apply") {
            let token = args.flags.get("--id").ok_or_else(|| {
                Error::new(
                    "CONFIRM_REQUIRED",
                    "请先执行 project delete 预览，再用 --apply --id TOKEN 确认。",
                )
            })?;
            Store::delete_confirmed(project, token)?;
            return Ok(json!({"trashed":true}));
        }
        return Ok(serde_json::to_value(Store::preview_delete(project)?)?);
    }
    if action == ("project", "create") {
        return Ok(summary(&Store::create_empty(project)?.snapshot()?));
    }
    if action == ("project", "init") {
        let store = Store::create(project, args.input()?)?;
        return Ok(summary(&store.snapshot()?));
    }
    let store = Store::open(project)?;
    Ok(match action {
        ("snapshot", "list") => serde_json::to_value(store.snapshot_list()?)?,
        ("snapshot", "create") => {
            serde_json::to_value(store.snapshot_create(args.required("--text")?)?)?
        }
        ("snapshot", "restore") => serde_json::to_value(
            store.snapshot_restore(args.number("--id")? as i64, args.number("--base-revision")?)?,
        )?,
        ("snapshot", "rename") => {
            let id = args.number("--id")? as i64;
            store.snapshot_rename(id, args.required("--text")?)?;
            json!({"id":id})
        }
        ("snapshot", "delete") if args.flags.contains_key("--apply") => {
            json!({"releasedBytes":store.snapshot_delete(args.number("--id")? as i64)?})
        }
        ("snapshot", "delete") => {
            return Err(Error::new("ARGUMENT_REQUIRED", "删除快照需要 --apply。"));
        }
        ("speech", _) => speech::run(&store, &args)?,
        ("project", "rename") => {
            store.rename_project(args.required("--text")?)?;
            serde_json::to_value(store.project_files()?)?
        }
        ("project", "files") => serde_json::to_value(store.project_files()?)?,
        ("project", "save-as") => {
            let output = args.required("--output")?;
            store.save_project_as(Path::new(output))?;
            json!({"path":output})
        }
        ("project", "package") => {
            json!({"path":store.package_project(Path::new(args.required("--output")?))?})
        }
        ("project", "delete-file") => {
            if !args.flags.contains_key("--apply") {
                return Err(Error::new("CONFIRM_REQUIRED", "删除项目需要 --apply。"));
            }
            store.delete_project_file()?;
            json!({"deleted":true})
        }
        ("project", "relink") => {
            json!({"relinked":store.relink_project_media(Path::new(args.required("--input")?))?})
        }
        ("project", "ingest") => {
            store.ingest_media(args.input()?, args.flags.contains_key("--apply"))?;
            summary(&store.snapshot()?)
        }
        ("project", "status") => summary(&store.snapshot()?),
        ("project", "import") => json!({
            "assetIds": store.import_assets(&Store::open(Path::new(args.required("--input")?))?)?
        }),
        ("asset", "set-primary") => serde_json::to_value(
            store.set_asset_primary(
                args.required("--asset")?,
                args.stream("--primary-stream")?,
                args.flags
                    .contains_key("--base-revision")
                    .then(|| args.number("--base-revision"))
                    .transpose()?,
            )?,
        )?,
        ("asset", "list") => json!({"assets":store.snapshot()?.assets}),
        ("asset", "add") => {
            let stream = if args.flags.contains_key("--primary-stream") {
                Some(args.stream("--primary-stream")?)
            } else {
                None
            };
            serde_json::to_value(store.add_asset(Path::new(args.required("--input")?), stream)?)?
        }
        ("track", "import-srt") => serde_json::to_value(store.import_track_srt(
            args.required("--asset")?,
            args.stream("--stream")?,
            Path::new(args.required("--input")?),
        )?)?,
        ("track", "put-document") => serde_json::to_value(store.put_track_document(
            args.required("--asset")?,
            args.stream("--stream")?,
            args.input()?,
        )?)?,
        ("track", "delete-words") => serde_json::to_value(store.delete_words(
            args.required("--asset")?,
            args.stream("--stream")?,
            args.number("--base-revision")?,
            args.input()?,
        )?)?,
        ("track", "read-document") => {
            let asset = args.required("--asset")?;
            let stream = args.stream("--stream")?;
            json!({"assetId":asset, "streamIndex":stream, "document":store.track_document(asset,stream)?})
        }
        ("track", "read-page") => store.track_page(
            args.required("--asset")?,
            args.stream("--stream")?,
            args.flags
                .get("--offset")
                .map(|_| args.number("--offset"))
                .transpose()?
                .unwrap_or(0) as usize,
            args.number("--max-chars")? as usize,
            args.flags
                .get("--base-revision")
                .map(|_| args.number("--base-revision"))
                .transpose()?,
        )?,
        ("track", "add-mark") => serde_json::to_value(store.add_track_mark(
            args.required("--asset")?,
            args.stream("--stream")?,
            args.number("--base-revision")?,
            args.input()?,
        )?)?,
        ("track", "set-structure") => serde_json::to_value(store.set_track_structure(
            args.required("--asset")?,
            args.stream("--stream")?,
            args.number("--base-revision")?,
            args.input()?,
        )?)?,
        ("wave", "read") => serde_json::to_value(store.wave_info(args.required("--asset")?)?)?,
        ("wave", "move") => serde_json::to_value(store.move_wave(
            args.required("--asset")?,
            args.number("--base-revision")?,
            args.number("--start-us")?,
            args.number("--end-us")?,
            args.number("--before-us")?,
        )?)?,
        ("wave", "prepare") => {
            let stream = args
                .flags
                .contains_key("--stream")
                .then(|| args.stream("--stream"))
                .transpose()?;
            serde_json::to_value(store.wave_prepare(args.required("--asset")?, stream)?)?
        }
        ("wave", "clear-cache") => json!({"removedBytes": store.wave_clear_cache()?}),
        ("wave", "cache-read") => {
            let stream = args
                .flags
                .contains_key("--stream")
                .then(|| args.stream("--stream"))
                .transpose()?;
            serde_json::to_value(store.wave_cache_view(
                args.required("--asset")?,
                args.number("--base-revision")?,
                stream,
                args.flags.contains_key("--source"),
            )?)?
        }
        ("wave", "delete" | "mute") => {
            let stream = if action.1 == "mute" {
                Some(args.stream("--stream")?)
            } else {
                None
            };
            let keep = args
                .flags
                .get("--keep-streams")
                .map(|value| {
                    value
                        .split(',')
                        .map(|index| {
                            index.parse::<usize>().map_err(|_| {
                                Error::new("INVALID_ARGUMENT", "请使用逗号分隔的音轨编号。")
                            })
                        })
                        .collect::<Result<Vec<_>>>()
                })
                .transpose()?
                .unwrap_or_default();
            serde_json::to_value(store.wave_edit(
                args.required("--asset")?,
                args.number("--base-revision")?,
                args.number("--start-us")?,
                args.number("--end-us")?,
                stream,
                keep,
            )?)?
        }
        ("timeline", "read") => serde_json::to_value(
            store.timeline_read(args.flags.get("--asset").map(String::as_str))?,
        )?,
        ("timeline", "cache-read") => {
            serde_json::to_value(store.timeline_cache_view(args.number("--base-revision")?)?)?
        }
        ("timeline", "edit") => serde_json::to_value(
            store.timeline_edit(args.number("--base-revision")?, args.input()?)?,
        )?,
        ("timeline", "compose") => serde_json::to_value(
            store.timeline_compose(args.number("--base-revision")?, args.input()?)?,
        )?,
        ("timeline", "locate") => serde_json::to_value(store.timeline_locate(
            args.required("--asset")?,
            args.stream("--stream")?,
            args.required("--word")?,
        )?)?,
        ("timeline", "preview" | "export") => {
            let revision = args.number("--base-revision")?;
            let output = Path::new(args.required("--output")?);
            let interval = if action.1 == "preview" {
                Some((args.number("--start-us")?, args.number("--end-us")?))
            } else {
                None
            };
            let frames = store.timeline_render(revision, interval, output)?;
            json!({"path":output,"revision":revision,"sampleRate":podcast_desktop_lib::wave::RATE,"sampleCount":frames})
        }
        ("wave" | "timeline", "play") => {
            let stream = args
                .flags
                .contains_key("--stream")
                .then(|| args.stream("--stream"))
                .transpose()?;
            let end_us = args
                .flags
                .contains_key("--end-us")
                .then(|| args.number("--end-us"))
                .transpose()?;
            let request = podcast_desktop_lib::playback::PlayRequest {
                revision: args.number("--base-revision")?,
                audio_revision: None,
                stream,
                start_us: args.number("--start-us")?,
                end_us,
                original: args.flags.contains_key("--source"),
            };
            serde_json::to_value(podcast_desktop_lib::playback::play_to_end(
                &store,
                if action.0 == "wave" {
                    Some(args.required("--asset")?)
                } else {
                    None
                },
                request,
            )?)?
        }
        ("wave" | "timeline", "play-series") => {
            serde_json::to_value(podcast_desktop_lib::playback::play_series(
                project.to_owned(),
                if action.0 == "wave" {
                    Some(args.required("--asset")?.to_owned())
                } else {
                    None
                },
                args.input()?,
                args.flags.contains_key("--follow-latest"),
            )?)?
        }
        ("wave", "preview" | "export") => {
            let stream = args
                .flags
                .contains_key("--stream")
                .then(|| args.stream("--stream"))
                .transpose()?;
            let window = if action.1 == "preview" {
                Some((args.number("--start-us")?, args.number("--end-us")?))
            } else {
                None
            };
            let path = Path::new(args.required("--output")?);
            let revision = args.number("--base-revision")?;
            let frames =
                store.wave_render(args.required("--asset")?, revision, stream, window, path)?;
            json!({"path":path,"revision":revision,"sampleRate":podcast_desktop_lib::wave::RATE,"sampleCount":frames})
        }
        ("track", "waveform") => {
            let asset = store.asset(args.required("--asset")?)?;
            let stream = args.stream("--stream")?;
            json!({"assetId":asset.id,"streamIndex":stream,"durationUs":asset.media.duration_us,
                "peaks":store.track_waveform(&asset,stream)?})
        }
        ("track", "preview") => {
            let asset = store.asset(args.required("--asset")?)?;
            let stream = args.stream("--stream")?;
            let start = args.number("--start-us")?;
            let end = args.number("--end-us")?;
            let path = Path::new(args.required("--output")?);
            let parent = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let output_error = |error: std::io::Error| Error::new("OUTPUT_IO", error.to_string());
            let (data, samples) = media::preview(&asset, stream, start, end)?;
            let mut file = tempfile::NamedTempFile::new_in(parent).map_err(output_error)?;
            file.write_all(&data).map_err(output_error)?;
            file.persist_noclobber(path).map_err(|error| {
                if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                    Error::new("OUTPUT_EXISTS", "输出文件已经存在，请选择另一个路径。")
                } else {
                    output_error(error.error)
                }
            })?;
            json!({"path":path, "assetId":asset.id, "streamIndex":stream, "startUs":start,
                "endUs":end, "sampleRate":media::PREVIEW_RATE, "sampleCount":samples})
        }
        ("timeline", "changes") => store.manuscript_changes(args.number("--after")?)?,
        ("timeline", "operation") => {
            json!(store.manuscript_operation(args.required("--id")?, None)?)
        }
        ("document" | "outline" | "mark" | "paragraph", _) => document::run(&store, &args)?,
        ("intent", "submit") => {
            let input: IntentInput = args.input()?;
            summary(&store.submit(input.base_revision, &input.title, input.operations)?)
        }
        ("intent", "read") => summary(&store.snapshot()?),
        ("intent", "approve") => summary(&store.approve(args.number("--intent")?)?),
        ("edit", "apply") => summary(&store.apply_intent(args.number("--intent")?)?),
        ("edit", "undo" | "redo") => {
            let revision = args.number("--base-revision")?;
            let forward = args.subcommand == "redo";
            if let Some(id) = args.flags.get("--operation-id") {
                store.manuscript_history_once(revision, forward, false, id)?
            } else {
                summary(&if forward {
                    store.redo(revision)?
                } else {
                    store.undo(revision)?
                })
            }
        }
        _ => return Err(unknown_command()),
    })
}

const PERF_FLAGS: [&str; 11] = [
    "--quick",
    "--matrix",
    "--pipeline-matrix",
    "--timeline",
    "--compare-pipeline",
    "--compare-pipeline-seek",
    "--profile-ort",
    "--backend",
    "--pairs",
    "--compare-prefetch",
    "--compare-asr-threads",
];

// Validate the whole request before project identity checks or activity writes.
fn run_perf(args: &Args) -> Result<Value> {
    use podcast_desktop_lib::perf::{Comparison, preset};
    if args.flags.contains_key("--quick") || args.flags.contains_key("--matrix") {
        let quick = args.flags.contains_key("--quick");
        if args.command != "perf"
            || args.subcommand != "speech"
            || args.flags.len() != 2
            || quick == args.flags.contains_key("--matrix")
            || (!args.flags.contains_key("--input") && !args.flags.contains_key("--check"))
        {
            return Err(Error::new(
                "INVALID_ARGUMENT",
                "用法：perf speech --quick 或 --matrix，仅接受 --input 本地录音或 --check。",
            ));
        }
        if args.flags.contains_key("--check") {
            return preset::check(quick);
        }
        return preset::run(Path::new(args.required("--input")?), quick);
    }
    let choices = [
        ("--compare-prefetch", Comparison::Prefetch),
        ("--compare-asr-threads", Comparison::AsrThreads),
        ("--timeline", Comparison::Timeline),
        ("--compare-pipeline", Comparison::Pipeline),
        ("--compare-pipeline-seek", Comparison::PipelineSeek),
        (
            "--pipeline-matrix",
            Comparison::Matrix(
                args.flags
                    .get("--pipeline-matrix")
                    .map_or("", String::as_str),
            ),
        ),
        ("--profile-ort", Comparison::Ort),
    ];
    let selected = choices
        .into_iter()
        .filter(|(key, _)| args.flags.contains_key(*key))
        .map(|(_, choice)| choice)
        .collect::<Vec<_>>();
    if args.command != "perf"
        || args.subcommand != "speech"
        || selected.len() != 1
        || (args.flags.contains_key("--pipeline-matrix") && args.flags.contains_key("--pairs"))
        || args.flags.get("--backend").map(String::as_str) != Some("onnx")
        || args.flags.keys().any(|key| {
            !matches!(
                key.as_str(),
                "--input"
                    | "--backend"
                    | "--compare-prefetch"
                    | "--compare-asr-threads"
                    | "--timeline"
                    | "--compare-pipeline"
                    | "--compare-pipeline-seek"
                    | "--pipeline-matrix"
                    | "--profile-ort"
                    | "--stream"
                    | "--pairs"
            )
        })
    {
        return Err(Error::new(
            "INVALID_ARGUMENT",
            "perf speech 需要 --input MEDIA --backend onnx，且只选 --timeline（固定 1 组）、--compare-pipeline、--compare-pipeline-seek、--compare-prefetch 或诊断构建的 --pipeline-matrix、--compare-asr-threads / --profile-ort，可选 --stream N、--pairs 1..4。",
        ));
    }
    podcast_desktop_lib::perf::speech(
        Path::new(args.required("--input")?),
        args.optional_count("--stream")?,
        args.optional_count("--pairs")?
            .unwrap_or(if selected[0] == Comparison::Timeline {
                1
            } else {
                2
            }),
        selected[0],
    )
}

fn run_and_print(args: Args) -> Result<()> {
    if args.command == "timeline" && args.subcommand == "document" {
        let bytes =
            Store::open(Path::new(args.required("--project")?))?.timeline_document_json()?;
        let mut out = std::io::stdout().lock();
        out.write_all(b"{\"schemaVersion\":1,\"ok\":true,\"result\":")
            .and_then(|_| out.write_all(&bytes))
            .and_then(|_| out.write_all(b"}\n"))
            .map_err(|error| Error::new("OUTPUT_IO", error.to_string()))?;
    } else {
        let value = run(args)?;
        println!("{}", json!({"schemaVersion":1,"ok":true,"result":value}));
    }
    Ok(())
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let Some(topic) = help::requested(&args) {
        if let Some(message) = help::render(&topic) {
            print!("{message}");
        } else {
            eprintln!(
                "未找到帮助主题 {}。请运行 podcastctl --help。",
                topic.join(" ")
            );
            std::process::exit(1);
        }
        return;
    }
    if args == ["--version"] {
        println!("podcastctl {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    match Args::parse(args).and_then(|args| {
        if args.command == "perf" || PERF_FLAGS.iter().any(|key| args.flags.contains_key(*key)) {
            let value = run_perf(&args)?;
            println!("{}", json!({"schemaVersion":1,"ok":true,"result":value}));
            return Ok(());
        }
        if args.flags.contains_key("--live") || args.command == "demo" {
            if args.command != "demo"
                || !matches!(args.subcommand.as_str(), "status" | "preview")
                || args.flags.len() != 1
                || !args.flags.contains_key("--live")
            {
                return Err(Error::new(
                    "INVALID_ARGUMENT",
                    "仅支持 demo status|preview --live，不接受工程路径或其他参数。",
                ));
            }
            #[cfg(all(target_os = "macos", debug_assertions))]
            {
                let value = agent::demo::command(&args.subcommand)?;
                println!("{}", json!({"schemaVersion":1,"ok":true,"result":value}));
                return Ok(());
            }
            #[cfg(not(all(target_os = "macos", debug_assertions)))]
            return Err(Error::new(
                "DEV_MODE_REQUIRED",
                "窗口演示仅限 macOS 开发版。",
            ));
        }
        if let Some(id) = args.flags.get("--project-id")
            && agent::identity(Path::new(args.required("--project")?))? != *id
        {
            return Err(Error::new(
                "PROJECT_CHANGED",
                "工程身份已变化，停止操作并重新选择。",
            ));
        }
        if (args.flags.contains_key("--check") || args.flags.contains_key("--brief"))
            && (args.command.as_str(), args.subcommand.as_str()) != ("document", "patch")
        {
            return Err(Error::new(
                "INVALID_ARGUMENT",
                "--check 和 --brief 仅支持 document patch。",
            ));
        }

        let activity = args.flags.get("--project").and_then(|project| {
            agent::activity::Call::start(Path::new(project), &args.command, &args.subcommand)
        });
        let result = run_and_print(args);
        if let Some(call) = activity {
            call.finish(result.as_ref().err().map(|error| error.code));
        }
        result
    }) {
        Ok(()) => {}
        Err(error) => {
            println!("{}", json!({"schemaVersion":1,"ok":false,"error":error}));
            std::process::exit(1);
        }
    }
}
