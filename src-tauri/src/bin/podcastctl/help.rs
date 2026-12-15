const CATALOG: &str = "podcastctl --project PATH COMMAND [OPTIONS]
  perf speech --quick|--matrix --input MEDIA  Apple Silicon 内置：6/48 轮静音 ONNX 对照，固定第 0 流，结果保存到下载目录；用 --check 代替 --input 检查入口
  perf speech --input MEDIA --backend onnx --timeline [--stream N]  含波形时间线和仅语音对照，最多 10 分钟
  perf speech --input MEDIA --backend onnx --compare-pipeline [--stream N] [--pairs 1..4]  同时扫描波形，对比原串行队列与多级流水的时间线，最多 10 分钟
  perf speech --input MEDIA --backend onnx --compare-pipeline-seek [--stream N] [--pairs 1..4]  同上，另含最多三次无声跳听取样
  perf speech --input MEDIA --backend onnx --pipeline-matrix 144,244,162j [--stream N]  诊断构建，依次指定备料窗数、转写线程、对齐线程，j 表示静音跳听
  perf speech --input MEDIA --backend onnx --compare-prefetch [--stream N] [--pairs 1..4]  独立临时工程，默认关开开关四轮
  demo status|preview --live              仅 macOS 开发版；空闲首页使用临时工程预览，不接收文件路径
  storage inspect                         查看应用存储
  storage downloads [--apply]             仅清理中断下载，放弃续传
  storage models|reset|uninstall [--apply]  默认预览，清理全部模型、重置或卸载；保留 Codex 技能和集成
  update verify --input DIRECTORY        验证本地签名更新包
  update check [--input LOOPBACK_URL]     检查构建时指定的更新源（未配置时不联网）
  update download --output FILE [--input LOOPBACK_URL]  下载并验证升级包
  components setup [--id speech] [--input DIRECTORY_OR_URL]  在线最多四路下载语音和标点，指定 speech 仅安装语音
  components catalog [--input DIRECTORY_OR_URL]  检查签名、版本与下载大小
  components repair [--id ID] [--input DIRECTORY_OR_URL]  校验并修复模型
  components list                         查看本机模型与组件和逐项进度
  components profiles                     查看本机原生方案和 Python 后端
  components select --id HASH|python|auto 切换推理后端或恢复自动
  components inspect|install|update --id runtime|sensevoice|align|vad|punctuate|media|speech [--input DIRECTORY_OR_URL]
  components pause|remove --id runtime|sensevoice|align|vad|punctuate|media|speech
  components pause --id setup             暂停在线批量安装
  media probe --input MEDIA               list every audio stream and its timing
  project current                        查找桌面已打开的工程，无需路径
  project create                         指定 --project 文件路径创建空工程
  project create --output DIRECTORY --name TITLE  在父目录中新建同名工程文件夹，不需要 --project
  project files                           show generated cache and missing sources
  project save-as --output FILE.podedit
  project package --output NEW_FOLDER
  project delete [--apply --id TOKEN]     预览项目回收路径；确认后将专属目录或单个工程移到废纸篓
  project delete-file --apply             旧命令，永久删除单个项目文件，不删除所在文件夹
  project relink --input FOLDER
  project rename --text NAME
  project ingest --input items.json [--apply]  register referenced media (apply also appends)
  project import --input PROJECT         import registered media and track documents
  asset add --input MEDIA [--primary-stream INDEX]
  asset set-primary --asset ID --primary-stream INDEX [--base-revision N]
  asset list                             list project media and alignment status
  track import-srt --asset ID --stream INDEX --input subtitles.srt
  track put-document --asset ID --stream INDEX --input document.json
  track read-document --asset ID --stream INDEX
  track read-page --asset ID --stream INDEX --max-chars N [--offset N] [--base-revision N]
  speech enqueue|annotate|punctuate|pause|resume|retry-failed|cancel|retry --asset ID --stream INDEX
  speech focus --asset ID --stream INDEX --start-us N
  speech retry --asset ID --stream INDEX --cue ID[,ID...]   暂停时仍可对齐指定句，批量任务等待继续
  speech prepare|cues|models
  speech status                           manualQueued / manualRunning 为手动对齐片段数
  speech issues --asset ID --stream INDEX --stage STAGE --state review|failed [--offset N] [--limit N]
    转写接缝返回默认正文 current（如有）和候选 text。
  speech review-audio --asset ID --stream INDEX --start-us N --end-us N --output WAV
  speech review-detail --id ID [--cue ID]
  speech resolve-review --input decision.json
  speech repair-review --asset ID --stream INDEX [--stage STAGE]
  speech repair-start --asset ID --stream INDEX
  speech apply-start-repairs --asset ID --stream INDEX --input PROJECT
  speech run [--keep-warm]
  track add-mark --asset ID --stream INDEX --base-revision N --input mark.json
  track set-structure --asset ID --stream INDEX --base-revision N --input entry.json
  track delete-words --asset ID --stream INDEX --base-revision N --input ids.json
  track waveform --asset ID --stream INDEX
  track preview --asset ID --stream INDEX --start-us N --end-us N --output WAV
  snapshot list | snapshot create --text NAME
  snapshot restore --id ID --base-revision N
  snapshot rename --id ID --text NAME
  snapshot delete --id ID --apply
  project init --input project.json       create from aligned sample data
  project status                         project and sequence revisions
  document info
  document read [--max-chars N] [--cursor CURSOR] [--section REF] [--mark REF] [--emotion NAME]
  document read --source [--offset N] [--limit N]
  document find --text QUOTE [--section REF] [--limit N]
  document organize --input changes.json [--operation-id ID]
  document correct --input correction.json
  document delete-text --input quotes.json [--apply [--operation-id ID]]
  document align --input quote.json
  document traces [--id ID]
  document patch --input changes.json [--brief] [--check | --output NEW_DIRECTORY | --apply-plan PLAN]
  document export --input selection.json --output WAV
  outline read | outline add|update|remove --input heading.json
  paragraph split|join --input paragraph.json
  mark types | mark find [--preset NAME] [--type TYPE] [--origin SOURCE] [--section REF]
  mark add|update|remove --input mark.json
  intent submit --input intent.json      baseRevision, title, operations
  intent read | intent approve --intent ID
  edit apply --intent ID | edit undo --base-revision N [--operation-id ID]
  wave read --asset ID
  wave prepare --asset ID [--stream INDEX]
  wave cache-read --asset ID --base-revision N [--stream INDEX] [--source]
  wave clear-cache
  wave delete --asset ID --base-revision N --start-us N --end-us N
  wave move --asset ID --base-revision N --start-us N --end-us N --before-us N
  wave mute --asset ID --stream INDEX --base-revision N --start-us N --end-us N [--keep-streams I,J]
  wave preview --asset ID --base-revision N --start-us N --end-us N --output WAV [--stream INDEX]
  wave play --asset ID --base-revision N --start-us N [--end-us N] [--stream INDEX] [--source]
  wave play-series --asset ID --input seeks.json [--follow-latest]
  wave export --asset ID --base-revision N --output WAV [--stream INDEX]
  timeline read [--asset ID]
  timeline document                        read the main sequence transcript projection
  timeline changes --after N
  timeline operation --id ID
  timeline cache-read --base-revision N
  timeline edit --base-revision N --input operation.json  insert_asset, move_range, restore_move, restore_delete, delete_ranges
  timeline compose --base-revision N --input clips.json
  timeline locate --asset ID --stream INDEX --word ID
  timeline preview --base-revision N --start-us N --end-us N --output WAV
  timeline play --base-revision N --start-us N [--end-us N]
  timeline play-series --input seeks.json [--follow-latest]
  timeline export --base-revision N --output WAV
  edit redo --base-revision N [--operation-id ID]
Command responses use the versioned JSON envelope.
";

const ROOT: &str = " · podcastctl
用文稿剪辑本地 .podedit 项目

  podcastctl --project PATH COMMAND [OPTIONS]

  project current                发现桌面工程，无需路径
  --project PATH --project-id ID  固定后续操作的工程
  document info / read / find    看字数、读稿、找原话
  outline read / mark find       读大纲、查标记
  document organize              整理标题、段落和标记
  document patch                 按原话预览、删除、调序、应用剪辑
  document correct               校正转写，保留原音
  snapshot list / create / rename         查看和创建快照
  edit undo                      撤销上次剪辑
  timeline export                导出整集 WAV
  document export                按原话导出局部 WAV

  建议流程：读稿 → 确认剪辑意向 → 预览并应用 patch → 确认导出
  podcastctl document patch --help   参数、示例与错误处理
  podcastctl help advanced          素材、多轨、语音处理、缓存与兼容命令
  podcastctl storage --help         管理存储和卸载
  podcastctl update --help          检查并下载应用更新
  podcastctl components --help      管理本机模型与组件
  podcastctl agent --help           安装 Codex 技能、检查连接与交接项目
";

const ADVANCED: &str = "进阶命令 · podcastctl GROUP --help 查看参数
  project / asset / media              项目管理、素材入库与媒体探测
  track / timeline / wave              源轨、时间线、试听、导出与缓存
  speech                               转写、对齐、补标点与任务控制
  document / outline / paragraph / mark  文稿、结构、标记与局部导出
  edit / intent / snapshot             撤销重做、旧版意向与快照
  agent                                Codex 集成与工程交接

  podcastctl help all                  完整兼容命令目录
";

const AGENT: &str = "  agent status                        检查本机 CLI 和 Skill
  agent install                        安装或更新用户级 CLI 和 Skill
  agent progress --project PATH [--input notes.json]   读写本机工作进度
  agent handoff --project PATH         生成当前工程的 Codex 提示
  agent bind-session --project PATH [--thread LINK]   关联本地 Codex 调试会话
";

const DETAILS: &[(&str, &str)] = &[
    (
        "project current",
        "仅 current 非空时自动选择。后续命令传 --project PATH --project-id ID。多工程请从 projects 选择。\n",
    ),
    (
        "agent progress",
        "用 revision、change 和自定义进度字段写入 JSON。stale 为真时复读相关正文。\n",
    ),
    (
        "agent bind-session",
        "绑定当前 Codex 会话，也可传本地会话链接或 ID。绑定记录供桌面开发菜单使用。建议同时传 --project-id。\n",
    ),
    (
        "document correct",
        r#"校正文字，不删除声音。重新获取版本和对齐情况。
{"baseRevision":3,"baseChange":9,"at":{"quote":"误写原文"},"text":"正确文字"}
"#,
    ),
    (
        "document align",
        r#"仅对引文命中的字幕补齐字级边界。会更新对齐，完成后重读版本再预览。
{"quote":"重复的原话","precededBy":"相邻前文"}
"#,
    ),
    (
        "document info",
        "返回 projectId、revision、change、durationMs、字数、大纲、标记、transcription 和 alignment。先用它判断读取范围。\n",
    ),
    (
        "document read",
        "按 Unicode 字符分页。nextCursor 非空时，用同样的筛选继续读取。\nJSON 示例调用：podcastctl --project episode.podedit document read --max-chars 2400\n",
    ),
    (
        "document find",
        "输入原话，返回命中的段落、偏移和前后文。重复原话可用紧邻上下文区分。\n示例：podcastctl --project episode.podedit document find --text '我们先说开场'\n",
    ),
    (
        "document organize",
        "一次事务写入文稿结构。唯一原话无需 paragraph，可加 precededBy、followedBy 或 from / through。版本字段从同一次 document read 或 document info 取得。带 --operation-id 可安全重试相同批次，用 timeline operation --id ID 查询回执。\n{\"baseRevision\":3,\"baseChange\":9,\"operations\":[{\"op\":\"add_heading\",\"at\":{\"quote\":\"欢迎收听\"},\"level\":1,\"title\":\"开场\"}]}\n",
    ),
    (
        "document patch",
        "--brief 精简预检和提交回执，预览仅列剪口、时长、操作与试听。--check 只读逐项诊断，不签发计划。正常预览得到 plan，再用相同 JSON 和 --apply-plan PLAN 应用。--output NEW_DIRECTORY 保存接点试听。\n{\"baseRevision\":3,\"baseChange\":9,\"operations\":[{\"op\":\"delete\",\"at\":{\"quote\":\"我我\",\"followedBy\":\"觉得\"}}]}\n长选区 at 可写为 {\"from\":{\"quote\":\"开头\"},\"through\":{\"quote\":\"结尾\"}}，包含两端。返回 beforeMs、afterMs 和剪口 joins。delete、replace、move 可带 reason，预览和痕迹均保留它。\n另支持 move（before 放置锚点，null 追加）与 replace（按原顺序保留已有语音）。\nAMBIGUOUS_TEXT：补紧邻的前后文。VERSION_CONFLICT / STALE_TEXT_RANGE：重读并重新预览。ALIGNMENT_REQUIRED：等待或补齐字级对齐。\n",
    ),
    (
        "document traces",
        "列表按当前成片位置排序，--id 查询一处。frame 和 fromFrame 以 sampleRate 为单位。restore_delete / restore_move 用原痕迹的 deleteId / moveId 和最新 revision。旧痕迹可能无 reason。\n",
    ),
    (
        "document export",
        "按指定原话或 from / through 首尾引文范围导出，WAV 路径由 --output 指定。\n{\"baseRevision\":4,\"baseChange\":10,\"at\":{\"quote\":\"指定原话\"}}\n",
    ),
    (
        "timeline export",
        "导出当前主序列。--base-revision 使用最新版本。\n示例：podcastctl --project episode.podedit timeline export --base-revision 4 --output episode.wav\n",
    ),
];

pub(super) fn requested(args: &[String]) -> Option<Vec<&str>> {
    let mut words = Vec::new();
    let mut args = args.iter();
    let mut requested = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--project" | "--project-id" => {
                args.next();
            }
            "-h" | "--help" => requested = true,
            "help" if words.is_empty() => requested = true,
            "--json" => {}
            word => words.push(word),
        }
    }
    requested.then_some(words)
}

pub(super) fn render(topic: &[&str]) -> Option<String> {
    let root = || format!("{}{ROOT}", podcast_desktop_lib::product_name());
    match topic {
        [] => return Some(root()),
        ["advanced"] => return Some(ADVANCED.into()),
        ["all"] => return Some(format!("{}\n{CATALOG}\n{AGENT}", root())),
        [_, ..] if topic.len() > 2 => return None,
        _ => {}
    }
    let matching = CATALOG
        .lines()
        .chain(AGENT.lines())
        .filter(|line| {
            line.trim().split(" | ").any(|part| {
                let mut words = part.split_whitespace();
                words.next() == Some(topic[0])
                    && topic.get(1).is_none_or(|command| {
                        words.next().is_some_and(|operations| {
                            operations.split('|').any(|op| op == *command)
                        })
                    })
            })
        })
        .collect::<Vec<_>>();
    if matching.is_empty() {
        return None;
    }
    let detail = DETAILS
        .iter()
        .find(|(name, _)| *name == topic.join(" "))
        .map_or("", |(_, detail)| *detail);
    let usage = if topic == ["project", "current"] {
        "podcastctl project current"
    } else if topic[0] == "storage" {
        "podcastctl storage COMMAND [--apply]"
    } else if topic[0] == "update" {
        "podcastctl update COMMAND [OPTIONS]"
    } else if topic[0] == "components" {
        "podcastctl components COMMAND [OPTIONS]"
    } else if topic[0] == "agent" {
        "podcastctl agent COMMAND [OPTIONS]"
    } else {
        "podcastctl --project PATH COMMAND [OPTIONS]"
    };
    Some(format!("{usage}\n{}\n{detail}", matching.join("\n")))
}
