# podcastctl 命令行参考

## 语音预读性能对比（独立进程，不接管桌面）

```sh
podcastctl perf speech --input "/path/录音.mkv" --backend onnx --compare-prefetch --stream 0 > report.json
```

开发目录未安装新版 CLI 时把上面的 `podcastctl` 换成 `cargo run --locked --offline --manifest-path src-tauri/Cargo.toml --bin podcastctl --`。终端 stderr 展示轮次、开关、首段和完成进度；stdout 只输出版本化 JSON。不会在正在编辑的窗口中显示光晕。无需 `--project`，拒绝 `--live`、`--apply`、输出路径等附加参数。

- 已安装并通过校验的原生 ONNX CPU 方案，含运行时、SenseVoiceSmall、fa-zh 和 VAD；标点按已安装方案。只在本进程内选用原生，不改后端偏好，不回退 Python，不安装组件。若进程指定了 `PODCAST_SPEECH_CONFIG` 则拒绝运行。默认采用媒体主音轨；`--stream` 是文件里的流编号。仅支持有可识别时长的本地文件，最多 30 分钟。
- 默认 `--pairs 2` 对应 **关、开、开、关**，可选 1–4 对，逐对反转次序。每轮单独建临时项目，只引用原件，运行前检查磁盘空间，结束后回收。Mac 上 Ctrl-C 请求取消，模型和解码在各自的检查点退出。按轮设置 90 秒 + 音频时长两倍的协作超时，不包含开始前的组件验证。不要依赖强制结束进程来清理临时文件。
- 每轮都是新的语音进程和项目 PCM 缓存，不清操作系统缓存。组件预检可能预热系统缓存。只切换已知窗口的异步预读，同步批量取音和窗口复用始终保留。单个可执行文件串行运行，不开波形、播放或编辑器，不加 15 秒保温等待。
- `setupMs` 为项目、探测和入队；`wallMs` 为从开始消费语音队列到结束，含首段、对齐、标点和重试；`firstTextMs` 是首次写入非空转写的事件时间，不是首字绘制延迟。组件预检、结果比对和清理不纳入队列墙钟。
- `stages.requests` 计实际发出的模型请求及首发时间；`stages.successful` 统计整轮成功请求与准备 WAV，不裁切到桌面最近 128 次。首请求可能含加载，暖均值排除每个新 worker 的首请求；包含进程通信，不是纯模型内核时间。P95 是该轮该阶段从小到大第 ceil(0.95 × 样本数) 项，不是整轮耗时的 P95。前后台有重叠，不把阶段相加当作墙钟。
- `pcmDecoderLaunches` 只计实际成功启动的 PCM 解码进程（含预读，不含探测与模型验证），不是解码块数；`prefetchedBlocks` 是提前发布的块。没有适用预读窗口或不可索引的素材可能为 0。
- `matchesFirst` 分别核对首轮的逐项文本、起止微秒与字级标志、ASR 窗口和任务计数，不输出路径、原文、音频或内容指纹。`matches` 是比较结果，`hasFailuresOrReview` 表示有失败、待核对或取消。即使相同，也不代表逐字正确。语音输入全零、无有效首段或没有可用模型时命令返回错误，不以空结果宣称加速。全零检查不等于人声检测，请使用有实际对话的录音。

## 语音与多轨波形执行时间线

```sh
podcastctl perf speech --input "/path/录音.mkv" --backend onnx --timeline --stream 0 > timeline.json
```

- 最多 10 分钟，固定一组两轮，均开启预读。第一轮在同一个临时工程内运行选定音轨的生产语音队列，并用一条独立通道按素材音轨顺序调用编辑器所用的波形扫描。第二轮新建独立工程，只运行相同的语音队列，核对文字、时间戳、窗口与任务计数。两轮顺序固定，单轮差值不能解释为波形本身开销。波形扫描在音轨之间检查取消；不打开窗口、不模拟绘制或实际播放，不改变模型调度和线程设置。
- 第一轮的 `result.rounds[0].timeline` 从新建项目开始，含导入探测、登记、入序列、入队，到语音与波形两者最后结束。不含 CLI 启动、提前校验素材和模型、清理及结果比对。单调时钟，以整数微秒记录 `total_us`、首次保存非空文字的 `first_text_us`。原有 `firstTextMs` 和 `wallMs` 仍从消费语音队列开始计算，单位毫秒。
- 甘特图横轴使用 `events[].start_us/end_us`。可选 `id` 是本轮临时任务编号，不是进程、素材编号或标点与 ASR 的一对一关系。`source_start_us/source_end_us` 是素材时间范围，不是耗时：ASR 任务取核心区间，模型调用取含上下文的请求窗口（无法匹配临时音频时不推测），标点只处理对应文字。
- `job` 是父级任务，含可能的重试；`commit` 是保存通知（也含标点等后续写回）。`spawn` 为启动进程，不是完整初始化；`asr/vad/align/punctuate` 为请求往返，含通信及可能的失败，`first` 含该进程尚未完成的初始化和首个请求本身。整轮成功数仍看 `stages.successful`。
- `pcm` 前台取音包含在 `wav` 内。`job/lookahead` 是尝试预读；`prefetch` 是实际尝试解码并发布的批次，成功发布块数看 `prefetchedBlocks`。`waveform` 单独记录各轨波形耗时。`union_us` 合并同一通道的覆盖区间；`overlap_us` 给出主要通道之间的重叠时间，切勿把父子任务或并行工作直接相加。事件不包含原文、文件路径或音频。

## 语音流水线与静音跳听对照

```sh
podcastctl perf speech --input "/path/录音.mkv" --backend onnx --stream 0 --compare-pipeline --pairs 2 > pipeline.json
podcastctl perf speech --input "/path/录音.mkv" --backend onnx --stream 0 --compare-pipeline-seek --pairs 2 > seek.json
bash scripts/native-speech/compare-asr.sh --compare-pipeline 2 --input "/path/录音.mkv" --stream 0 --pairs 1 > fa2.json
```

- 本版源码中，原生 Intel Mac（不含 Rosetta）系统可用并行度至少 8，使用带 VAD 的托管原生 ONNX 转写与对齐时，开发版和正式构建都默认使用**一窗**流水线。Intel 参考组件依次为转写 4、对齐 4、VAD 1、标点 1（标点可选）。`PODCAST_SPEECH_PIPELINE=0 pnpm dev` 仅关闭这次进程的流水调度；设为 1 不能绕过资格检查。Apple Silicon、Python 及不符合条件的路径仍用原队列。短片整轮可缩短，冷跳和 CPU 仍可能有额外开销。
- 前两条不依赖该环境变量，显式比较原队列与多级流水。限 10 分钟内，默认两对（串行、流水、流水、串行）；每轮都带波形扫描、预读和时间线。串行指模型调用顺序，旧版的 PCM 预读仍可并行。`--timeline` 采用本机默认队列；`--compare-prefetch` 仍单测旧版 PCM 预读。
- `pipeline` 表明是否启用流水路径，不保证每段可预备或并行。`owner_ids` 是实际所属的一个或多个 ASR 任务编号，结合 `purpose` 区分备料用途。`input_ready` 只在确定切点并生成实际转写 WAV 后记录；`wav/slice_asr` 是从同相位的已有转写输入截取对齐音频。真正模型重叠看请求，不把 `job` 范围当作模型时间。`publish/rebase_membership` 表示同一批字拆分后重新映射标点，`publish/retry_membership` 表示成员有变，丢弃旧结果并重新排队。
- `priority/yield_to_jump` 记录本窗在阶段边界实际让路的时间，`job/admit` 是准备完成后的派发检查，二者都不是模型推理。已在解码的同批必需 PCM 可以与跳職取音重叠，不能把预读区间与让路区间相加当作总耗时。
- 第二条在第 2、6、10 次转写请求启动后，分别模拟跳到素材 70%、80%、90%，静音读取目标后 50 毫秒 PCM 并复读核对。只对可索引音轨；短素材可能只触发部分或没有探针。比较 `seek/jump` 与 `seek/repeat` 的读取耗时，不代表声卡首响或断流。
- `cpuMs` 为 macOS 本进程及已回收子进程累计 CPU 时间增量（可高于墙钟）。`schedule.threads` 仅列成功请求涉及的模型。`native_source_defaults` 按原生源码配置标注，不是 OS 活跃线程计数；`worker_reply` 是诊断进程逐次回报并校验。普通源 PCM 解码未固定 FFmpeg 线程数；波形另走单路低采样扫描。
- 第三条只编译临时诊断程序，使用本机同版动态库及匹配的本地 C API 头文件（`ORT_HEADER_DIR` 指向可信 `ort.h` 所在目录）。参数 1、2、4 只决定流水轮的 FA 线程数，串行轮固定 4。转写始终 4，VAD、标点各 1。不替换已安装组件，不修改默认设置。

## Apple Silicon 安装版：本机性能矩阵（自 0.1.14 起）

下例使用新装路径。原位升级保留安装文件名，若仍为 `文字剪辑.app`，请把命令中的应用名替换为实际名称。

在「模型与组件」中确认已装好原生 ONNX 1.0.3（含 SenseVoice、FA-ZH、VAD、智能标点）。打开终端运行下面一条命令，录音位置可拖入自备的约五分钟音频。无需另装 Python、Rust 或 Xcode；不改应用设置，不替换已装组件，不向线上发送结果。旧版 0.1.13 不包含此入口。

```sh
"/Applications/HateCut.app/Contents/MacOS/podcastctl" perf speech --matrix --input "/path/录音.mkv"
```

- `--matrix`：依次测试备料 1/2 窗、转写 4/6、对齐 4/2，检测与标点各 1。每组不跳/静音跳听各三次，共 48 轮。若只想先跑六轮，把 `--matrix` 换成 `--quick`，固定一窗和 4/4/1/1。以 `--check` 替代 `--input 文件` 仅自检随包工具和计划，不验证本机模型。
- 固定文件中的第 0 流，另扫描各轨波形。使用足够长、连续有人说话的片段，短片或缺少跳听、未实际调用四个模型时不会伪造完整回执。完整矩阵限 10 分钟；Ctrl-C 可请求停止。每轮从空项目和新进程开始，不清系统磁盘缓存；静音跳听测的是首 50 毫秒数据就绪，不代表声卡首声。
- 完成后终端显示中位数及下载目录下新建的 `PodcastResults-…` 文件夹。内含 `matrix.csv`、`matrix.json`（快速测试为 `quick.csv`、`quick.json`）和 `intel-matrix.csv`。CSV 仅含数值；JSON 另含相对时间线、机器型号、系统与原文件 SHA-256，用于核对同一输入，不含原稿、录音或原路径。Intel 参考为调试版、ONNX 1.0.4，Apple Silicon 为正式版、ONNX 1.0.3，差异并非单纯的芯片差距。先看与第一轮的正文、时间、切段和任务状态是否一致，再比较耗时。

## 仅开发诊断：多级队列参数矩阵

在仓库根目录任选一条。录音只读，固定第 0 音频流，不改应用设置。各档使用同一份自备短片，长测传入已有的约半小时样本，不自动生成素材。仓库只提供 [Intel 数值基线](spec/assets/speech-pipeline-matrix-302s.csv)，不含原始录音或原稿。

```sh
bash scripts/native-speech/benchmark.sh --quick "/path/录音.mkv"
bash scripts/native-speech/benchmark.sh --matrix "/path/录音.mkv"
bash scripts/native-speech/benchmark.sh --long "/path/循环样本.mkv"
```

- `--quick`：一窗 4/4/1/1，无跳与三跳各 3 轮。`--matrix`：按固定顺序跑 8 档 × 2 种跳听状态 × 3 轮，合计 48 轮。`--long`：3 轮长测 + 5 轮差异复核，分两次调用，各自以首轮作参照。
- 在原生 macOS 终端运行。需要 Python 3 标准库、完整的托管 ONNX 组件、可用的 FFmpeg/FFprobe。默认复用下方脚本，用已备齐离线依赖的 Rust、Xcode 命令行工具和匹配的本地头文件编译临时诊断程序。可用 `SHERPA_C_API_DIR` 指定与运行库匹配的 `c-api.h` 目录（已校验的 1.13.4 或 2.0.4），`ORT_HEADER_DIR` 指定配套 `ort.h` 目录。
- 显式诊断不受常规 Intel 默认开关限制，Apple Silicon 原生环境可请求同一矩阵；要有匹配的 arm64 组件和配套开发依赖，不代表已做过 M4 实机验收。若已有可信、同架构且绑定的诊断 worker 仍可用，可在命令末尾加 `--cli "/path/podcastctl"` 复用该诊断 CLI，跳过编译。**0.1.13 内置 CLI 不含此功能**；普通 CLI 即使有帮助条目也不能代替。仅安装该版应用、没有开发环境的 M 芯片 Mac 不能直接跑。
- 终端打印各档全程与首段中位时间、冷跳中位和最大等待、相对首轮差异数。在 `~/Downloads/PodcastResults-*/` 写入相应的 JSON 和 CSV（如 `matrix.json`、`matrix.csv`，长测另有 `check` 组）；可用 `PODCAST_BENCH_RESULTS` 指定已有输出目录。先比 JSON 中的 `machine.inputSha256`、架构、系统和 `result.profile`。若组件版本不同（如 1.0.3 与 Intel 的 1.0.4），差异不能只归因于芯片。回执只验证本次调用内部的输出一致性，不比较两台机器的逐字稿。

自定义档位及已有 JSON 转换：

```sh
bash scripts/native-speech/compare-asr.sh --pipeline-matrix 144,244,162j,262j \
  --input "/path/录音.mkv" --stream 0 > matrix.json
python3 scripts/benchmark-speech-matrix.py < matrix.json > matrix.csv
```

- 每项依次是**提前窗数**（1 或 2）、**转写线程**（4 或 6）、**字级对齐线程**（2 或 4）；末尾可加 `j` 启用上述三次静音跳听。VAD、标点各 1 线程。左到右串行跑，不混用 `--pairs`；10 分钟以内最多 48 轮，超过 10 分钟至 30 分钟最多 6 轮。各轮新建临时工程及模型进程，原文件只读，不清系统文件缓存。使用带配套头文件的 macOS 诊断构建和完整原生 ONNX 配置；正式 app、普通 CLI 及开发开关都不会自动改为两窗。
- 以 A、B、C 表示相邻转写窗。一个准备线程依次做 B、C，只有 B 的 VAD 切点确定后才按其向前余段计算 C。第二窗的 `projected_from` 是前一段任务号；先用负号暂记，待正常派发事务创建并核对真实 C 后再关联，不为预测写库。焦点切到中间、请求不匹配、无法索引等场景不强求第二窗。标记 `input_ready` 是确实生成 ASR WAV 的时刻；读取磁盘或预读 PCM 不能算准备完毕。
- 每轮 `matchesFirst` 分别与本次第一轮比较正文（含标点）、字级起止与标志、切点、任务计数，首轮本身为 `null`；不一致时先查差异，不能只比较速度。按每个模型的回执核实线程数。`workerPeakRssBytes` 是各模型进程在回执时报告的历史最高 RSS，不是并发总内存。跳听按是否等待请求区间的缺块标记 `miss` / `hit`，可能与在途解码共享，不按时间阈值猜测。
- 若正文相同，`timingVsFirst` 与 `timingVsPrevious` 对照同一调用中的首轮、上一轮，给出起点/终点改变数、实际移动的单元数、仅对齐标志改变数、最大端点偏移（微秒）和差异所在的原 ASR 段序号。无参考或正文不一致时为 `null`。`issues` 只列失败、待核对或取消的工序与源区间，不记录错误详情或稿件。
- CSV 用 `total_s` 和 `first_s` 表示从创建临时工程起的全程和首段落库（秒）。`middle_asr_x` / `middle_fa_x` 以首次覆盖音频 20% 和 80% 的连续写回段终点计算中间吞吐倍数，覆盖不完整则留空。按任务及请求首尾配对依次实际送入模型的 WAV；`ready_shortfall_ms` 累计下一份输入晚于上次 ASR 返回的部分，与 `asr_gap_ms`（到下次 ASR 开始的总交接间隔）不叠加。`ready_by_two_before` 统计 C 输入不晚于 A 返回的次数，`unused_wav` 仅计已准备好却未消费的完整 WAV，未完成预读不计。

## 仅开发诊断：ASR 4 与 6 线程

```sh
bash scripts/native-speech/compare-asr.sh --input "/path/录音.mkv" --stream 0 > asr.json
```

仅 macOS 离线开发环境。需要 Xcode 命令行工具、Rust 缓存和本地已验证的 ONNX 组件。需要相同版本的 sherpa-onnx C 头文件，可用 `SHERPA_C_API_DIR` 指定可信的 `c-api.h` 所在目录；默认只找已装本地环境的匹配版本，不启动 Python。默认使用独立临时构建目录，需另留数 GB 空间；反复诊断可单独指定 `PODCAST_DIAG_TARGET` 为专用 Cargo 缓存，勿指向开发应用的构建目录。运行库切换或升级后须重新编译。

- 以同一份 `worker.mm` 的 ASR 代码另编译带数值回执的诊断进程，临时 CLI 在编译期限定诊断程序路径、哈希及已装运行库，启动每轮前校验。正常应用与 CLI 不接受外部程序路径；普通构建拒绝 `--compare-asr-threads`。不下载文件，不替换正式组件，不改变默认 4 线程。
- 仍走 `podcastctl perf speech` 的真实新建工程及语音队列。预读一直开启，默认顺序 4 / 6 / 6 / 4，可指定 `--pairs 1..4`。只有 ASR 的线程配置改变；其余阶段一直用已安装 worker。顶层 `profile` 和 `workerThreadDefaults` 是已装方案信息；每轮实际诊断程序摘要、线程参数与回执见 `rounds[].asrDiagnostic`。
- `initMs` 是首个请求之前创建识别器的耗时；`readMs` 为读 WAV；`acceptMs` 含新建流和送入波形；`decodeMs` 含特征处理、模型计算及识别解码，并非纯 ONNX 算子；`resultMs` 含获取输出、整理结果和释放本条音频。外层 `exchangeMs` 是 Rust 请求与应答。两者相减的 `residualMs` 含启动、消息序列化、通信和调度等，首个请求可因启动重叠出现负数，不是纯 IPC。暖均值不含各进程首请求。
- `requestCpuMs` 为读 WAV 到处理结果阶段的子进程 CPU 时间；`processCpuMs` 为各 ASR 进程从启动到最后一次有效回执累计的 CPU 时间（用户态加内核态），可高于实际等待时间。峰值 `peakRssBytes` 是单个 ASR 进程采样的最大常驻内存，不是全机或应用总内存。该测试不测声卡、播放或波形，缺失诊断回执或线程数不符时拒绝比较。

### 单独观察 ONNX Runtime（只在诊断构建启用）

```sh
bash scripts/native-speech/compare-asr.sh --profile-ort --input "/path/录音.mkv" --stream 0 > ort.json
```

- `--profile-ort` 放在脚本参数第一位。使用同一诊断 worker，预读开、ASR 固定 4 线程；默认比较轨迹关/开/开/关，`--pairs 1` 只跑一对。只用于可匹配本机 sherpa/ORT 的短录音，限 10 分钟。普通预读与线程对照不采集运行时轨迹。
- 仅开启的轮次包含 `asrDiagnostic.ort`。按时间顺序一一核对同一进程的请求和 ORT `model_run`，每条按 `decodeMs = modelRunMs + outsideRunMs` 分解。剩余时间混合特征与输入整理、贪心解码和其他调用开销，不再按比例猜测。`modelLoadMs`、`sessionInitMs` 是首次启动子项，不能再叠加到 `initMs`。
- `warmMeanMs` 排除进程首次请求；`ops` 是每次暖请求中、不重叠的 CPU 节点按算子类型累计的平均墙钟毫秒。它们已包含在 `modelRun` 中；不加总工作线程、嵌套执行器事件或不同层次的耗时。`unattributedInRun` 是未落在节点区间内的时间，含调度和分析开销，不等于纯调度时间。
- 分析会额外占用 CPU、内存和时间，性能基线看未开启轮次。开启轮次的墙钟包含退出等待 `shutdownMs`，不含解析轨迹。若不是单会话、发生重启、请求数量不匹配、非 CPU 节点或事件重叠，拒绝输出归因。原始轨迹仅写入本轮临时目录，单文件限 192 MiB，随临时工程回收；报告只给出汇总和数值，不含原始节点名与路径。

## 开发窗口演示（macOS）

从仓库根目录运行 `pnpm live:demo`。可保留 `pnpm dev` 终端，**请先手动返回首页并关闭弹窗**，再开一个终端运行。命令会离线构建此目录的开发版 CLI，等待 Rust 重启和 React 握手。如果没有桌面应用、开发进程或已占用的开发端口，会直接启动 Tauri dev，此时需保留新终端。它不会先关闭现有应用。若另一个版本占用窗口或端口，请自行确认，脚本不会抢占。

开发版的 CLI 也可单独调用：
- `podcastctl demo status --live`：与当前开发窗口握手，无工程参数，只表示可连接。
- `podcastctl demo preview --live`：从空闲首页打开 96 秒合成测试信号工程，使用已配置的本地语音模型，静默定位到 00:32 后暂停。**这不是人声、字幕质量测试或扬声器性能测试**。没有模型时会提示，不自动安装。正常可看到原有 CLI 光晕和进度提示；最后检查播放头和状态栏“已暂停”。成功 JSON 中的 `speechStarted` 要求已观察到运行中或已完成的任务；`paused` 要求当前片段也已停止运行，不是仅按下暂停。返回首页即清理演示，不加入最近项目、不消耗下个项目的统计开关。

`--live` 只允许上述两条命令。正式版、普通无头命令和其他路径不参与。演示通过当前用户、当前检出目录专属的本机 Unix 套接字及一次性握手接入，主窗口核对版本、工程身份和音频版本。已有项目、忙碌、窗口重载、手动接管、超时或不完整回执都会中止，不自动重试写操作。手动接管后请自行检查任务状态。

## 帮助与 Agent 安装

`podcastctl --help` 显示日常命令。用 `podcastctl document --help` 查命令组，用 `podcastctl document patch --help` 查单项参数、示例与错误。其他能力用 `podcastctl help advanced` 发现，`podcastctl help all` 显示完整目录。帮助和 `--version` 输出纯文本，实际命令继续输出版本化 JSON。

| 命令 | 用途 |
| --- | --- |
| `agent status` | 返回 `connected`、`cliPath` 与 `skillPath`。无需工程参数。 |
| `agent install` | 安装或更新随本版本提供的 CLI、技能和配套的 PodcastMedia 工具。保护自行修改的文件，冲突返回 `AGENT_INSTALL_CONFLICT`。 |
| `agent handoff --project PATH` | 返回 `prompt`，包含本机 CLI 和工程路径。桌面通过同一接口生成提示并复制。 |

macOS 应用包内的 CLI 位于 `Contents/MacOS/podcastctl`。安装后可直接调用用户级固定路径。项目路径可从桌面复制，命令执行仍受 Agent 的本地访问权限约束。

## 从一句话开始

首页点「连接 Codex」，打开工程后直接描述目标。用户无需手输路径。安装使用当前用户目录，更新应用后再次连接可同步版本。`agent status` 的 buildId、installedBuildId 是调用端配套 CLI 和用户级 CLI 的 SHA-256。skillDigest 是内嵌技能的摘要，skillMatches 表示全部受管文件一致。compatible 还检查安装记录。比较新包与旧安装时要使用新包里的命令。自定义修改会被保留。

```sh
CLI="$HOME/.local/share/podcast-desktop/agent/podcastctl"
"$CLI" project current
# 从 current 读取 path 和 projectId，后续所有项目命令沿用它们。
"$CLI" --project "$P" --project-id "$ID" document info
```

`project current` 无需工程路径。仅当唯一工程打开时 current 非空。无窗口时 projects 为空，多个时请用户从 projects 选择。窗口关闭和进程退出后锁失效。显式指定工程时用首次 document info 返回的 projectId。旧命令仍支持仅传 --project。传入 --project-id 后，路径或文件身份变化返回 PROJECT_CHANGED，文件丢失返回 PROJECT_NOT_FOUND。

`agent progress --project PATH [--project-id ID]` 读取 notes 和 stale。加 `--input notes.json` 写入含 revision、change 及自选工作摘要的对象，旧版本写入返回 STALE_TEXT_RANGE。进度保存在工程数据库中，随快照保存和恢复。开发菜单可以打开或复制本机 progress 子目录下的 JSON 副本。旧版 JSON 仅在工程版本完全一致且工程尚未接管进度时读取。跨会话续剪先核实用户要求和已完成的剪口。

`agent bind-session --project PATH --project-id ID [--thread LINK]` 将本地 Codex 会话绑定到开发菜单。Skill 确认工程后会调用该命令。省略 `--thread` 时取当前 Codex 会话。也可以传入 `thread://…?hostId=local` 或本地会话 ID。重复绑定刷新同一项。

打开工程时，文稿读取、整理、剪辑和导出命令会在对应桌面窗口显示操作光晕。CLI 直接按工程报告活动，无需会话绑定；可识别的 Codex 调用显示「Codex」，其他调用显示「CLI」。反馈不占用命令的 JSON 输出。升级桌面后，再点一次「连接 Codex」可更新已安装的 CLI。

开发时也可以运行 `cargo run --locked --manifest-path src-tauri/Cargo.toml --bin podcastctl -- --help`。

## 命令与返回值

除帮助、版本、agent status/install、project current、project create 的目录模式、media probe 和 mark types 外，以下命令都需要 `--project PATH`。示例省略此前缀。

| 命令 | 输入与结果 |
| --- | --- |
| `media probe --input MEDIA` | 探测本地媒体的所有音轨与时间信息，可独立于项目执行。 |
| `project create` | 显式传 `--project PATH` 创建空共享项目，重复执行保留已有内容。或传 `--output DIRECTORY --name TITLE`，在已有父目录下创建同名文件夹，返回实际项目 `path`。目标名称已存在时返回 `PROJECT_FOLDER_EXISTS`，不覆盖。 |
| `project import --input PROJECT` | 从另一个多轨 SQLite 项目导入素材引用和各轨文稿，返回源素材 ID 到目标素材 ID 的映射。 |
| `asset add --input MEDIA [--primary-stream INDEX]` | 登记媒体引用和所有音轨，返回素材 ID、音轨信息及对齐状态。可指定 FFmpeg 容器流编号。 |
| `asset set-primary --asset ID --primary-stream INDEX [--base-revision N]` | 更换素材主轨，提交可撤销的新版本。自动化应传入读到的版本。重复设置同一主轨不创建版本。 |
| `asset list` | 读取当前项目登记的素材、主轨及各轨信息。 |
| `track put-document --asset ID --stream INDEX --input document.json` | 保存该轨已有的字级对齐、标记和大纲。 |
| `track read-document --asset ID --stream INDEX` | 返回 `assetId`、`streamIndex` 和该轨的 `document`。 |
| `track read-page --asset ID --stream INDEX --max-chars N [--offset N] [--base-revision N]` | 按本轨原字幕或对齐文字分页。返回工程版本、稳定文字 ID、时间、该页涉及的标记和结构节点、实际字数及 `nextOffset`。下一页传回游标和首次读取的版本。 |
| `track add-mark --asset ID --stream INDEX --base-revision N --input mark.json` | 在该轨上添加一个字典内的内容标记，返回更新后的文稿。 |
| `track set-structure --asset ID --stream INDEX --base-revision N --input entry.json` | 用稳定文字 ID 设置标题或段落起点，或移除该处已设置的结构。返回更新后的文稿，可按项目版本撤销。 |
| `track delete-words --asset ID --stream INDEX --base-revision N --input ids.json` | 删除主轨文稿中的指定单位及对应音频。输入为该轨原文 ID 的 JSON 数组，例如 `["cue-1"]`。与波纹删除共用版本和撤销。 |
| `track waveform --asset ID --stream INDEX` | 返回与源轨共用时间尺的 960 个音量峰值桶。 |
| `track preview --asset ID --stream INDEX --start-us N --end-us N --output WAV` | 从素材时间零点取不超过 20 秒的源轨试听，写入 WAV。返回区间、采样率和每声道采样数。 |
| `project init --input project.json` | 读取已对齐的项目数据，初始化 SQLite。返回版本与意向摘要。已有项目保留当前内容。 |
| `project status` | 返回 `revision`、项目变更序号 `change` 和 `intents`。 |
| `document read [--source] [--offset N] [--limit N]` | 默认读剪后序列及剪辑痕迹。加 `--source` 读原始范围。结果包含 `revision`、`ranges`、`total` 和 `nextOffset`。 |
| `mark types` | 返回标记类型、来源与用途字典。 |
| `mark find [--preset NAME]` | 按用途查找标记和对应范围 ID，例如 `speech_cleanup`。返回 `revision` 和 `matches`。 |
| `intent submit --input intent.json` | 提交待确认意向，返回包含新意向 ID 的摘要。 |
| `intent read` | 列出项目中各条意向及状态。 |
| `intent approve --intent ID` | 经用户明确确认后登记批准。也可以由用户在桌面点击「确认意向」。 |
| `edit apply --intent ID` | 应用已确认的意向。重复调用同一 ID 不重复应用。 |
| `edit undo --base-revision N` | 按当前版本撤销一次编辑，返回更新后的摘要。 |

`project init` 的输入是共享编辑服务的 `ProjectData`。包含 `source`（秒）、`groups`、已对齐的 `clips`、`paragraphStarts`、`initialDraft` 和 `marks`，格式可参考 [Rust 数据定义](../src-tauri/src/live.rs) 和 [集成测试示例](../src-tauri/tests/collaboration.rs)。

## 多轨素材

```sh
"$CLI" media probe --input "/素材/下集.mkv"
"$CLI" --project "$PROJECT" project create
"$CLI" --project "$PROJECT" asset add --input "/素材/下集.mkv"
"$CLI" --project "$PROJECT" asset add --input "/素材/上集.wav"
"$CLI" --project "$PROJECT" asset list
```

`tracks` 列出全部音轨。使用 `streamIndex` 标识容器中的音轨，视频流也占容器编号。返回 `title`、`codec`、`channels`、`sampleRate`、`startUs`、`durationUs`、`isDefault`、原始 `startPts`、有理数 `timeBase`（例如 `"1/1000"`）及基于轨名提示的 `role`（`mix`、`isolated` 或 `unknown`）。未知时间值返回 `null`。素材的 `startUs` 是容器起点，`durationUs` 是从该起点起算的长度。建议素材主轨 `primaryStreamIndex` 优先识别合并轨，其次是容器默认轨，再其次是第一音轨。

同一路径重复登记返回同一个素材。登记只保存本地引用和元数据。从桌面直接导入音频所做的登记，等价于依次运行 `project create` 与 `asset add`。新素材的 `alignmentStatus` 为 `pending`，表示仍需对齐；当前切片没有启动转写任务。无音轨为 `MEDIA_NO_AUDIO`，无效主轨编号为 `UNKNOWN_AUDIO_TRACK`。

## 每轨对齐文稿

`track put-document` 接收 `words`、可选 `marks` 和 `outline`。字的时间使用与 `media probe` 相同的容器时钟，单位为整数微秒。字 ID 在该轨内唯一，时间依序且互不重叠。每项可选 `characterTimed: true`，表示该项是已经对齐的单字，默认按字幕区间使用。`track read-document` 和 `timeline document` 会返回已登记的字级标识。没有人声的轨可以提交空 `words`；来源仍由音轨记录保存。

```json
{
  "words": [{"id":"w1","text":"嗯","startUs":100000,"endUs":200000}],
  "marks": [{"id":"m1","type":"filler","origin":"user","anchor":{"scope":"source","ids":["w1"]}}],
  "outline": [{"id":"o1","label":"开场","firstWordId":"w1","lastWordId":"w1"}]
}
```

`asset list` 返回 `alignedStreams` 和状态。已登记但没有已对齐轨为 `pending`，已有部分为 `partial`，全部音轨都登记了对齐结果为 `ready`。重复保存同一文稿只保留一份。非法时间或无效标记、大纲引用报告 `INVALID_TRACK_DOCUMENT`，旧版文稿保留。查未对齐音轨返回 `ALIGNMENT_NOT_READY`。此入口保存已有对齐成果，自动转写参见 speech 命令。

`track read-page` 以完整字幕或对齐单元分页。单个单元已经超过预算时，整条返回以保证游标可前进。`nextOffset` 为 `null` 表示读完。`track add-mark` 的输入例如 `{"type":"filler","origin":"agent","anchor":{"scope":"source","ids":["cue-2"]}}`。类型、来源、备注和锚点校验失败返回 `INVALID_MARK`。

`track set-structure` 的输入例如 `{"wordId":"cue-2","kind":"heading","level":1,"title":"开场"}`。设段落起点用 `{"wordId":"cue-2","kind":"paragraph"}`，移除用 `{"wordId":"cue-2","kind":"remove"}`。标题必填，层级依次从一级开始，可降回上一级。无效输入返回 `INVALID_STRUCTURE`，过期版本返回 `VERSION_CONFLICT`。这组命令目前针对素材文稿的结构整理。

`project import` 迁移已登记的多轨素材、主轨设置、轨道时间、各轨的字级对齐、标记和大纲。它保留媒体的绝对路径，目标项目分配新的素材 ID。对同一来源重复导入会复用初次导入的记录。该命令目前移植素材库和文稿，旧单轨原型和成片编辑序列属于后续迁移。

## 源轨试听

下例试听指定独立轨从第 1 秒到第 4 秒的音频，起止时间是相对容器起点的微秒。音轨起点较晚时会保留对应的前置静音。桌面文稿编辑器定位后，底部播放控件使用同一套源轨渲染。输出路径已存在时报 `OUTPUT_EXISTS`，无效区间时报 `INVALID_PREVIEW_RANGE`。

```sh
"$CLI" --project "$PROJECT" track preview --asset asset-1 --stream 2 \
  --start-us 1000000 --end-us 4000000 --output "/tmp/guest-preview.wav"
```

## 无字幕波形剪辑

| 命令 | 行为 |
| --- | --- |
| `wave read --asset ID` | 返回当前版本、48 kHz 源轨采样帧映射、静音范围和撤销状态。 |
| `wave prepare --asset ID [--stream INDEX]` | 将指定源轨准备到磁盘 PCM 缓存。默认主轨，返回 `streamIndex`、`sampleCount` 和 `cacheHit`。 |
| `wave cache-read --asset ID --base-revision N [--stream INDEX] [--source]` | 返回该版本、采样率和当前试听的 `ready` 区间，坐标为 48 kHz 半开采样帧。默认剪后坐标，加 `--source` 查询原版。 |
| `wave clear-cache` | 清理该工程可重建的 PCM 并返回 `removedBytes`。缓存正在被读取或生成时返回 `PCM_CACHE_BUSY`，稍后可重试。 |
| `wave delete --asset ID --base-revision N --start-us N --end-us N` | 波纹删除，所有关联音轨一起缩短。 |
| `wave move --asset ID --base-revision N --start-us N --end-us N --before-us N` | 移动剪后时间轴上的一段音频，所有关联轨道一起移动。落点是移动前的剪后坐标，落在所选范围内时工程不变。可撤销。 |
| `wave mute --asset ID --stream INDEX --base-revision N --start-us N --end-us N [--keep-streams I,J]` | 静音指定轨，不改变时长。用 `--keep-streams` 明确替换合并轨时保留的独立轨编号。含已识别合并轨的保留列表返回 `INVALID_MIX`。省略列表时只静音指定轨。 |
| `wave preview --asset ID --base-revision N --start-us N --end-us N --output WAV [--stream INDEX]` | 从固定版本渲染最多 20 秒剪后试听。省略音轨编号时使用主轨与区间替换。 |
| `wave play --asset ID --base-revision N --start-us N [--end-us N] [--stream INDEX] [--source]` | 通过默认设备连续试听至指定终点，省略终点则播到素材或剪后序列末尾。默认剪后坐标，加 `--source` 使用原版素材坐标。 |
| `wave play-series --asset ID --input seeks.json [--follow-latest]` | 在同一个设备会话中连续定位，采集每次首个媒体缓冲的延迟。输入 JSON 数组，例如 `[{"revision":2,"startUs":1000000,"endUs":1500000},{"revision":2,"startUs":3000000,"endUs":3500000}]`。使用 `--follow-latest` 时每次定位刷新工程版本，保留输入的工程时间坐标，适合压力测试。 |
| `wave export --asset ID --base-revision N --output WAV [--stream INDEX]` | 同一渲染器导出该素材的剪后 WAV。输出路径已存在时返回错误。 |
| `edit redo --base-revision N` | 重做上一次撤销。 |

更新对齐文稿会更新版本，使旧文字 ID 的变更请求过期。已授权的 `track delete-words` 从源文稿位置投影，其结果可用 `wave read` 核对。独立轨使用区间静音。

剪后试听和导出共用磁盘 PCM 和 Rust 分块混音。缓存目录是 SQLite 文件路径附加 `.pcm-cache`，源文件和编辑历史不存放在这个目录。编辑事务无需 PCM，`track waveform` 也会复用落盘的峰值文件。符合时钟条件的 48 kHz PCM WAV、FLAC 和 1024 帧的 MKV/MKA AAC-LC 可按需填充四秒块，其余素材首次访问沿用顺序解码。独立块采用约 2 GiB 的每工程软预算，按最近读取时间回收。显式准备的整轨和导出使用的连续缓存由「清空缓存」管理。缓存 I/O 失败返回 `PCM_CACHE_IO`，解码过程中源文件改变返回 `PCM_SOURCE_CHANGED`。

`wave play` 在播放结束后输出 `positionUs`、`revision`、`deviceRate`、`deviceSession`、`deviceReused`、`underruns` 和 `firstBufferUs`。首缓冲耗时从播放请求计至设备回调取到第一个媒体帧。设备会话 ID 在本进程内有效。`wave play-series` 默认在设备启动前检查全部请求，逐次出声后发起下一次定位，返回同结构的数组。空数组报告 `EMPTY_PLAYBACK_SERIES`。设备不可用或失联返回 `AUDIO_DEVICE`，过期请求返回 `VERSION_CONFLICT`。长时间试听可用终端中断。生成 WAV 用 `wave preview` 或 `wave export`。

波形命令的起止坐标为当前剪后时间（微秒、半开区间）。时间只量化一次。CLI 直接写入用于用户明确授权的操作。Agent 可通过既有意向入口提交 `wave_delete` 或 `wave_mute`，字段为 `assetId`、`startUs`、`endUs`，静音另带 `stream` 和可选 `keepStreams`。同一批操作按列表顺序执行，每一步基于前一步的剪后坐标。用户批准后通过 `edit apply` 提交整批事务。依赖当前主轨的替换存在时，换主轨返回 `PRIMARY_IN_USE`。

## 工程时间线

| 命令 | 行为 |
| --- | --- |
| `timeline read [--asset ID]` | 读主序列或素材序列，返回版本、总帧数、片段的源帧和工程帧，以及各素材同步组和轨道偏移。 |
| `timeline changes --after N` | 按 `change` 游标同步主序列的删字、撤销与重做。返回 `reset` 和按顺序排列的 `changes`。需重置时重新取 `timeline document`。 |
| `timeline operation --id ID` | 查询指定的提交回执。返回版本、音频版本和变化序号。没有已提交记录时返回 `null`。 |
| `timeline document` | 在同一个工程版本读取主序列片段、投影字幕和撤销状态。每条字幕返回出现 ID、原字幕 ID、片段 ID 和工程帧。结果中的 audioRevision 用于区分音频改动与字幕写回。CLI 的 --base-revision 继续使用 revision。 |
| `timeline edit --base-revision N --input operation.json` | 移动独立片段或正文范围、批量删除、标记正文及设置标题或段落。与桌面主序列编辑共用事务。 |
| `timeline play-series --input seeks.json [--follow-latest]` | 在同一设备会话中定位主序列并测量首缓冲延迟。输入与 `wave play-series` 一致。 |
| `timeline compose --base-revision N --input clips.json` | 按输入顺序原子更新主序列。版本冲突返回 `VERSION_CONFLICT`。非法片段范围或重复 ID 返回 `INVALID_TIMELINE`。 |
| `timeline locate --asset ID --stream INDEX --word ID` | 把原轨文稿的文字 ID 映射到主序列，返回各出现位置和 Clip ID。 |
| `timeline preview --base-revision N --start-us N --end-us N --output WAV` | 从主序列生成最多 20 秒的试听文件。 |
| `timeline play --base-revision N --start-us N [--end-us N]` | 通过默认设备连续播放主序列。 |
| `timeline export --base-revision N --output WAV` | 按各片段路由导出主序列。 |

主序列的 `operation.json` 支持以下写入。`clipId` 和 `wordId` 来自 `timeline document`。范围帧按提交前的同一版工程坐标解释。

- `{"op":"move_range","start":0,"end":48000,"before":96000}` 移出一段音频并插到指定落点。
- `{"op":"add_mark","targets":[{"clipId":"opening","wordId":"cue-1"}],"kind":"quote","origin":"user"}` 给源文字打标记，重复出现处一起显示。
- `{"op":"set_structure","target":{"clipId":"opening","wordId":"cue-1"},"structure":{"kind":"heading","level":1,"title":"开场"}}` 给该次出现设置标题。`structure.kind` 也可用 `paragraph` 或 `remove`。

## 用正文读稿和组织文稿

用 `document delete-text --input quote.json` 提交单处文字删除意向。JSON 包含 `quote`，重复内容可补 `precededBy` 或 `followedBy`。默认只定位并返回所选文字，追加 `--apply` 才会在一次事务中删除并写入撤销历史。支持句内中文选区。剪口无法可靠定位时返回 `ALIGNMENT_REQUIRED`，目标在准备期间变化时返回 `STALE_TEXT_RANGE`。 批量输入使用 {"deletions":[{"quote":"原话","followedBy":"紧邻的后文"}, ...]}。同一字幕有多处目标时共用对齐结果，整批成功后一次提交和撤销。已有后台任务按优先级复用。预览可生成并保存对齐时间戳，音频版本和撤销历史不变。

`document delete-text --input quote.json --apply --operation-id ID` 可在响应丢失时安全重试。同一编号、同一 JSON 输入返回原回执 `{revision,audioRevision,change}`。同一编号搭配不同输入返回 `OPERATION_ID_CONFLICT`。省略编号时保持原有时间线输出。回执随工程持久保存。批量整理可用 `document organize --input changes.json --operation-id ID`，整批修改和回执在同一事务提交。用 `timeline operation --id ID` 查询回执。编号与输入相同则重试直接返回原回执，改变批次须用新编号。`edit undo` 和 `edit redo` 也支持 `--operation-id ID`，相同编号、基础版本和方向返回同一回执。

增量以 `baseChange` 和 `change` 表明相邻版本，带当前序列片段、剪辑痕迹及撤销状态。先移除 `remove` 中的旧行，再合入局部 `words` 与 `marks`。保留的字可通过 `occurrence` 和源帧在新时间线定位。回放最近 128 次变化，跨越未覆盖的修改时返回 `reset:true`。

下列命令操作主序列。单组 `document read --source|--offset|--limit` 保留旧样稿的读取格式；`timeline document` 继续提供包含帧和 ID 的工程投影。

| 命令 | 用途 |
| --- | --- |
| `document info` | 返回版本、文稿变更号 `change`、正文字符数、段落数、章节数和标记数。 |
| `document read [--max-chars N] [--cursor C] [--section S1] [--mark M1] [--emotion NAME]` | 读取可读正文，按需组合章节、标记和情绪筛选。每页字数可变。省略上限读取整个指定范围。游标绑定工程、版本、文稿变更号及筛选；失效返回 `STALE_CURSOR`。 |
| `document find --text QUOTE [--section S1] [--limit N]` | 返回每次匹配的段落引用和上下文。默认最多 30 条。 |
| `outline read` | 返回树状大纲、`S` 引用、标题级别、摘要及各节正文字符数。 |
| `mark find [--type TYPE] [--origin SOURCE] [--section S1] [--preset NAME]` | 返回 `M` 引用、备注、类型及出现的 `P` 段落引用。 |
| `document organize --input changes.json [--operation-id ID]` | 在同一事务写入一组文稿结构或文字校正操作。任何一项失败则全部回滚。 |
| `outline add\|update\|remove --input change.json` | 单项标题新增、修改、移除。更新可改标题、级别和摘要。 |
| `paragraph split\|join --input change.json` | 从引文所在的对齐单元开始一段，或将有上文的正文段落并入上一段。 |
| `mark add\|update\|remove --input change.json` | 新增或更改源内容标记。重复使用同段录音时共享该标记。 |
| `document correct --input change.json` | 校正同一音频片段内连续的完整文字单元，保留其音频范围。改字后为该范围排入字级对齐。 |

分页以 Unicode 字符计数。`charCount` 表示本页正文字符数，`totalChars` 表示筛选范围的字符数，`nextCursor` 为 `null` 时读完。同一段中的多个不连续标记区间在响应中保持分开。写入时 `baseRevision`、`baseChange` 取自同一次正文查询。`P`、`S`、`M` 引用只对该快照有效。

```json
{
  "baseRevision": 2,
  "baseChange": 8,
  "operations": [
    {"op":"add_heading","at":{"paragraph":"P1","quote":"今天聊矿井"},"level":1,"title":"开场","summary":"介绍旅行缘由"},
    {"op":"split_paragraph","at":{"paragraph":"P1","quote":"下去以后"}},
    {"op":"add_mark","at":{"paragraph":"P1","quote":"里面特别安静"},"kind":"quote"}
  ]
}
```

`at.followedBy` 可给出紧接引文的文字，区分同一段内的重复表达。引文仍无法唯一定位时返回 `AMBIGUOUS_TEXT`。组织范围以已有字幕或对齐单元保存。单项命令的 JSON 写入相同版本字段，再平铺一项操作所需字段。例如 `outline update` 使用 `section` 及需调整的 `title`、`level`、`summary`，`paragraph join` 使用 `paragraph`，`mark update` 使用 `mark` 及 `kind` 或 `note`。单项命令隐含 `op`。

输入示例。源帧采用从容器起点起算的 48 kHz 坐标，结束帧不包含在区间中。可选的 `stream` 使用 FFmpeg 容器流编号，省略时采用该素材主轨。同一源范围重复使用时为每次出现提供不同的 `id`。

```json
[
  {"id":"opening","sourceId":"asset-1","sourceStartFrame":0,"sourceEndFrame":48000},
  {"id":"guest","sourceId":"asset-2","sourceStartFrame":96000,"sourceEndFrame":144000,"stream":2}
]
```

首次打开旧 SQLite 工程时在事务内升级到 schema 1，保留工程 revision。未显式组装主序列时，主序列沿用第一份素材的剪辑与静音。组装后主序列拥有自己的片段实例和次序。`wave` 命令和现有桌面素材视图依然编辑相应素材序列。请用新版本编辑已经升级的数据库。

## 用文字选择范围

`document info` 还返回成片 durationMs、按主序列字幕区间并集计算的 textCoverageMs、alignment 的 totalUnits / characterTimedUnits / remainingUnits 以及各源音轨 transcription 的 processedMs、totalMs、paused、review、failed。静音不计入字幕覆盖。没有 ASR 任务的导入字幕也可以剪。

organize、correct、patch、align 和局部 export 共用选择器。单句可写 `{"quote":"原话","precededBy":"紧邻前文","followedBy":"紧邻后文"}`。前后文和 paragraph 可省略。长段可写 `{"from":{"quote":"试音开始"},"through":{"quote":"试音结束"}}`，首尾均包含，允许跨段。两端各自唯一，可分别带上下文。反向选择返回 INVALID_TEXT_TARGET。结构定位保持原来的字幕单元规则，剪音频必须有安全的边界。

`document align --input quote.json` 直接接收一个选择器，仅为命中的字幕请求已有对齐服务，不执行删除。操作后重新读取最新版本再试剪。失败时保留该处，勿扩大范围。校正使用 document correct，不能通过修改文字生成原录音中没有的语音。

## 按原话试剪、应用和导出

delete、replace 和 move 项可带 `reason`。预览返回理由，应用后可用 `document traces [--id ID]` 按成片位置回查。返回 revision、change、sampleRate 和 traces。每条包含 id、kind、frame、text，有理由时含 reason，移动的原位置可用 fromFrame。未指定理由的旧痕迹仍可查看。无动作 ID 的旧痕迹按当前版本提供定位 ID，查找失败返回 TRACE_NOT_FOUND。单处恢复用 `timeline edit --base-revision N --input FILE`，输入 `{"op":"restore_delete","deleteId":"…"}` 或 `{"op":"restore_move","moveId":"…"}`，以 canRestore 和最新位置为准。

复杂批次先执行 `document patch --input patch.json --check --brief`。按输入顺序模拟，跳过有问题的项继续检查，issues 的 index 从零开始。返回 total、ready、blocked 及错误原因。检查不写入剪辑，不签发 plan，不能与 --output 或 --apply-plan 组合。移除或修正冲突后重新预览。普通预览与提交仍遇错整批停止。

预览提供 beforeMs、afterMs 和每项的 removedMs、joins。每个剪口列出左右最多各 32 个字符。移动按原位、新首、新尾列出。--brief 可选，预检与提交省略 changes，预览只保留操作索引、类型、移除时长、剪口及可用的试听路径。默认完整返回原话和差异。

先运行 `document info` 获取 `revision` 和 `change`。在 `patch.json` 填入这两个值，并写出原话及需要的上下文。

```json
{
  "baseRevision": 3,
  "baseChange": 9,
  "operations": [
    {"op":"delete","at":{"quote":"这些这些","followedBy":"但这些东西"}},
    {"op":"replace","at":{"quote":"我也我也会有情绪"},"target":"我也会有情绪"},
    {"op":"move","at":{"quote":"先介绍一下现场"},"before":{"quote":"接下来聊创作"}}
  ]
}
```

```sh
podcastctl --project session.sqlite document patch --input patch.json --output auditions
podcastctl --project session.sqlite document patch --input patch.json --apply-plan PLAN
```

- 第一个命令返回 `plan`、`changes` 和实际准备删掉的文字，可省略 `--output`。指定一个尚未创建的输出目录时，每条操作分别生成原声和剪后约 6 秒的接点试听。后续项的「原声」是同批前面的操作已经模拟后的声音。
- 确认意向后，把返回的 `plan` 原样传给第二个命令。项目、JSON 意向、版本都必须对应同一次预览。任意一项无法执行时整批保持原样。应用后一次 `edit undo` 撤销这一批，一次 `edit redo` 恢复。
- 定位接受 `quote`、`precededBy` 和 `followedBy`，上下文需紧邻原话。`move.before` 为 `null` 时追加到末尾。`replace` 只允许按原顺序保留已有的完整对齐单元。字幕单元内部的剪点返回 `ALIGNMENT_REQUIRED`。增字、换序式替换或无法按单元组成的目标返回 `UNREACHABLE_TEXT_TARGET`。
- `timeline document` 的 `editTraces` 是正文使用的剪辑痕迹，包含成片坐标 `frame`、`kind` 和说明 `text`。桌面和 CLI 共用这些记录，撤销及重做会同步更新。类型包括 `delete`（完整删去的原话）、`delete_partial`（局部字幕或无对齐文字的音频剪口）、`move`（移动的内容）和 `insert`（插入的素材）。保留的正文由 `document read` 返回。
- 新移动痕迹提供 `moveId`、可定位的原位 `fromFrame` 和 `canRestore`。可用 `timeline edit --base-revision N --input operation.json` 提交 `{"op":"restore_move","moveId":"move-12-0"}`，恢复会进入撤销历史。原位或移动内容不再匹配时返回 `MOVE_RESTORE_CONFLICT`，未知移动编号返回 `MOVE_NOT_FOUND`。


按文字导出 WAV 使用 `document export --input selection.json --output excerpt.wav`。选择 JSON 形如 `{"baseRevision":4,"baseChange":10,"at":{"quote":"指定原话","precededBy":"紧邻的前文"}}`。导出完整成片使用 `timeline export --base-revision N --output episode.wav`。

## 从素材库插入到成片

先用 `asset add --input recording.mka` 登记素材，取得素材 ID。已有对齐稿可通过 `track put-document` 登记到对应源轨。素材库中的后续素材由显式插入加入主序列。

```json
{"op":"insert_asset","assetId":"asset-2","atFrame":9600}
```

```sh
podcastctl --project session.sqlite timeline edit --base-revision N --input insert.json
```

`atFrame` 是当前 48 kHz 成片坐标，允许 0、成片末尾以及两者之间的位置。位置在片段内时拆开原片段，将注册素材的完整源区间插入中间。多轨素材仍共享同一个源时间基准。后续文字、结构、接点和音频同步后移。每次插入产生独立片段 ID，整次操作占一条撤销记录。位置超出当前序列返回 `INVALID_TIMELINE`，过期版本返回 `VERSION_CONFLICT`。桌面拖放会先吸附，再提交同一操作。

`timeline cache-read --base-revision N` 返回成片坐标中的可用音频缓存区间。它只检查当前缓存覆盖，兼容跨素材片段。

### 给已入库的源轨添加 SRT

```sh
podcastctl --project session.sqlite track import-srt --asset asset-2 --stream 1 --input episode.srt
```

`--stream` 取自 `asset list` 返回的容器流编号。SRT 的零点对应所选源轨起点，现有片段会重新投影正文。重复导入相同字幕保留标记且不新增版本。有不同文稿时返回 `SUBTITLES_ALREADY_ATTACHED` 并保留已有内容。桌面素材库的轨道「字幕」按钮调用同一服务。SRT 解析复用 [subtp](https://docs.rs/subtp/0.2.0/subtp/srt/)。

`insert_asset` 的 `stream` 字段可选。省略时放入整组轨道，成片按素材主轨试听。传入有效的流编号时只放指定轨道，其字幕和声源都来自该轨。

## 本地语音任务

`speech enqueue --asset ID --stream INDEX` 检查源轨。已有对齐稿时排入细化任务，只有音频时先排入转写。每块完成后立即写入句级字幕，并排入独立的对齐任务。排队与运行是独立命令，桌面会驱动同一队列。现成的工程编辑命令直接读取逐步写入的文稿。

`speech annotate --asset ID --stream INDEX` 为已有文稿的音轨排队分析情绪，保留原字、时间和音频版本。重复排队会复用已有任务。使用 `speech run` 推进队列，`speech status` 返回独立的 `emotions` 计数。当前转写模型不支持情绪时，任务记录具体原因。

`speech punctuate --asset ID --stream INDEX` 为已有文稿排队补标点，重复执行复用任务并重排失败的标点块。执行 `speech run` 后可从 `speech status` 查看独立的 `punctuation` 计数。未配置模型时返回 `SPEECH_PUNCTUATION_UNSUPPORTED`。候选改变原字时保留原文并记录原因。正文位置和游标按文稿变更号重新读取，词 ID、音频时间戳及音频版本沿用。

`document read --emotion happy --max-chars 1200` 从主序列读取匹配的原话，返回普通正文及段落位置。支持 `happy`、`sad`、`angry`、`fearful`、`disgusted`、`surprised`。中性和未知结果省略。情绪作用域是模型分析片段。通过 `timeline document` 可读取投影到保留文字的只读 `emotion` 字段。

| 命令 | 用途 |
| --- | --- |
| `speech prepare` | 为已有字幕的音轨补排对齐任务，并为主序列缺少任务的纯音频轨补排转写。已安装标点时为转写轨补排缺失的标点块，不改变已有任务状态。桌面打开共享工程会执行同一操作。 |
| `speech run` | 在当前进程执行队列，空闲时自动复核可验证的接缝冲突。同一候选在相同模型和修复策略下只自动复核一次。跨接缝复转写能验证单字与后文连续时，只补上缺失文字并排队对齐和补标点。另一进程正在执行时返回当前状态。 |
| `speech run --keep-warm` | 预热已有素材工程的中文字级对齐模型。没有待处理任务时仍保留约 15 秒，便于验证后续请求复用；打开的桌面工程会续租。 |
| `speech models` | 读取当前配置的转写、字级对齐、语音检测和标点模型标识（`transcribe`、`align`、`vad`、`punctuate`）。可选项未配置时为 null。它不启动模型，也不推断历史字幕来源。 |
| `speech status` | 返回每个音轨已完成、待处理、正在处理、失败、取消及需核对的任务计数。`transcription` 和 `alignment` 分别返回 `queued`、`running`、`done`、`failed`、`cancelled` 和 `review`，顶层计数包含各阶段。manualQueued 和 manualRunning 分别是排队和运行总数中手动对齐的片段数，已包含在总数内。`transcribePending` 统计待处理和运行中的转写任务，有运行任务时 `runningKind` 为 `transcribe` 或 `align`。失败或待核对原因在对应音轨的 `error` 中。 |
| `speech focus --asset ID --stream INDEX --start-us N` | 优先处理源音轨位置附近的块，`N` 是相对容器起点的微秒。 |
| `speech pause --asset ID --stream INDEX` | 持久化暂停该轨的后台处理。当前正在运行的片段可以保存，暂停期间等待的片段保留在队列。状态返回 `paused: true`。等待计数沿用，以便继续时保留进度。整轨补标点、分析情绪、批量修复和失败重试均等继续后执行。批量删字若需补对齐，会等待同一工程在桌面或另一终端执行继续。 |
| `speech resume --asset ID --stream INDEX` | 继续该轨尚未完成的工作（包括旧版取消的片段），保留失败与待核对状态。 |
| `speech retry-failed --asset ID --stream INDEX` | 只将失败的片段重新排队。如果音轨仍暂停，继续处理后才会执行。 |
| `speech cancel --asset ID --stream INDEX` | 兼容旧版。停止该轨尚未完成的转写和对齐，保留已写入的文稿和字级时间。 |
| `speech retry --asset ID --stream INDEX` | 兼容旧版。将失败、取消和待核对的任务重新入队。已保存的转写保留，后续仅补齐仍是句级的字幕。使用 `speech run` 开始，或让打开的桌面工程继续执行。 |

`speech issues --asset ID --stream INDEX --stage transcribe|align|annotate|punctuate --state review|failed [--offset N] [--limit N]` 查询对应计数里的片段。按源音频时间排序，默认每页 20 条，上限 100。返回 `total`、`nextOffset` 和 `items`。每项包含 `id`、素材内的 `startUs`、`endUs`、可选 `reason`，以及已记录的逐句 `targets`，含句子 ID、文字和可选原因。转写接缝的 `text` 是候选文字，`current` 是同一争议区间的默认正文，缺少正文时省略。

`speech cues` 返回未对齐且已取消或需要核对的句子。每项含 `assetId`、`stream`、`cueId`、`state`、`reasonCode` 和 `reason`。原因代码包括 `unsupported_text`、`unit_mismatch`、`time_bounds`、`model_error` 和 `unknown`。已排入重试的句子等待新结果。字序一致且时间越过窗口时，队列最多再尝试一次扩窗，左右各可借用最多 250 毫秒，止于源音轨和相邻字幕边界。仍越界时 `reason` 包含越界位置和毫秒数。如果挡住扩窗的是相邻的句级字幕，可局部联合对齐并同时更新两句。

`speech retry --asset ID --stream INDEX --cue ID[,ID...]` 只排入指定句子的对齐。句子 ID 来自 `speech cues` 或 `track read-document`。可重复调用，同一待处理句子只排一次。应用以同一接口处理正文选区。暂停期间仍优先执行手动单句和选区对齐，保持整轨暂停。桌面自动唤醒执行者，独立 CLI 用 `speech run` 执行。

新建纯音频任务先登记待处理的源范围。共享服务按播放头位置选择下一段，优先 300 毫秒以上的停顿，其次 150 毫秒以上的停顿，连续发声时选择低能量位置。每侧最多借用 1.5 秒上下文，所有原音均有归属。确定切点后落库，重试沿用已确定区间。旧工程沿用原计划。

`speech status` 的 `transcribedUs` 为已完成和待核对的转写源时长，`transcriptionTotalUs` 为该轨全部转写源时长。单位微秒，重叠上下文不重复计算。处理顺序受焦点影响，累计时长不代表连续位置。任务数会随分段变化，请用这两个时长计算进度。

`speech.json` 的 `transcribe.maxInputMs` 可设为 6000 到 28000，默认上限 28000，包含上下文。可选的独立 `vad` 配置复用 program、args、model 字段。生成配置时用 `scripts/configure-speech.py --vad-python <已安装 faster-whisper 的 Python>` 配合原有参数加载 Silero ONNX。无此配置时使用音量分析。VAD 接收 `{"op":"vad","audio":"路径"}`，返回 `{"spans":[{"startMs":0,"endMs":1200}]}`，语音区间按相对时间排序，互不重叠。检测只用于选择边界，不移除静音或短语音。

适配器以 JSON Lines 接收 `transcribe` 和 `align` 请求。请求带本地 16 kHz WAV 路径，`align` 另带有序的 `units` 字符数组。响应包含 `items`，每项为 `text`、`startMs`、`endMs`，时间相对请求音频起点。失败返回 `error`，诊断日志写 stderr。配置分别指定两个执行程序、参数和可辨认的模型版本。`speech run` 返回队列统计，各块推理或写入失败会记在队列里。缺少模型配置返回 `SPEECH_CONFIG`。

## 项目文件与缓存

- `project files` 返回 `title`、`cachePath`、`cacheBytes`、`cacheAvailable` 和 `missingMedia`。
- `project save-as --output NEW.podedit` 生成工程一致性副本。输出文件须尚不存在。
- `project package --output NEW_FOLDER` 复制工程及素材到一个新目录。源素材保持原位。
- `project relink --input FOLDER` 按文件名、时长和音轨布局重新链接缺失素材。
- `project ingest --input items.json` 接收 `[{"input":"/path/audio.mkv","subtitle":"/path/audio.srt","stream":0}]`，后两项可省略。默认引用源素材，追加 `--apply` 将新素材放在主序列末尾。TXT 保存为参考稿，定时文字由语音任务生成。
- `project delete` 预览待回收的 `target` 完整路径、范围 `directory` 和确认 `token`。核实路径后执行 `project delete --apply --id TOKEN`，成功返回 `trashed: true`。macOS 专属目录内的原始录音、导出及其他内容都会一起进入废纸篓；外部引用不受影响。无法确认目录归属时只回收工程文件并清理可重建的缓存。路径变化（PROJECT_CHANGED）须重新预览；正在处理（PROJECT_BUSY）须等待任务结束；系统拒绝回收（PROJECT_TRASH）不会改为永久删除。
- `project delete-file --apply` 保留旧语义，永久删除所选工程文件和可清理缓存，不删除上级目录或外部素材。
- `project rename --text NAME` 将显示名称保存到工程文件。

`speech status` 有错误时提供最近失败或待核对片段的 `issue.stage`、`issue.startUs`、`issue.endUs`，`error` 为诊断说明。

## 工程快照

`snapshot create --text NAME` 固定已提交的文稿、时间线、标记和语音进度。快照共用原素材和未变化的压缩文稿块。结果的 `addedBytes` 是本次新增的压缩数据量。用 `snapshot list` 查看快照，`parentId` 记录来源，`active` 标记当前来源，`lineageKnown` 区分历史未知节点。`snapshot rename --id ID --text NAME` 更名，不改文稿。`snapshot restore --id ID --base-revision N` 切换来源并恢复当前进度，有未保存的改动时先保存恢复点。发生切换时生成新修订，未完成的语音工作先保持暂停。用 `snapshot delete --id ID --apply` 删除快照，`releasedBytes` 是可由数据库复用的空间。

`timeline document` 的删除痕迹可提供 `deleteId` 和 `canRestore`。通过 `timeline edit` 应用 `{"op":"restore_delete","deleteId":"delete-3-0"}`，其余剪辑留在当前版本。已准确对齐的单段删除可附加 `"selection":{"start":1,"end":3}`（该痕迹内的 Unicode 字符范围，右端不包含）。剪口冲突返回 `DELETE_RESTORE_CONFLICT`，缺少安全字界返回 `DELETE_RESTORE_ALIGNMENT_REQUIRED`。

### 处理语音核对

- `speech review-audio --asset ID --stream INDEX --start-us N --end-us N --output WAV` 从原音缓存试听核对区间，最多 20 秒。
- `speech review-detail --id CHUNK [--cue CUE]` 返回当前正文、可用转写候选、原音时间、文稿版本及是否可安全修改。ID 来自 `speech issues`。
- `speech resolve-review --input decision.json` 保存核对结果。JSON 使用 `chunkId`、可选的 `cueId`、`decision`（`keep`、`accept` 或 `correct`）、文稿 `revision`，以及手工修正时的 `text`。文字校正必须提供读取详情时的版本。已完成的条目从核对列表移除。
- `speech repair-start --asset ID --stream INDEX` 只重新排入含历史首字越界记录的对齐任务，再用 `speech run` 处理。可在同一项目的验证副本运行，再用 `speech apply-start-repairs --asset ID --stream INDEX --input VERIFIED_PROJECT` 写回经重新核验的结果。它验证源文件、原文及时间边界，跳过已变化或仍需核对的句子。

- `speech repair-review --asset ID --stream INDEX` 为当前音轨提交待核对的接缝局部复核，并重试含时间、字序或模型执行错误的对齐块。返回 `seams` 和 `alignment` 提交数。用 `speech run` 处理，结果通过 `speech status` 或 `speech issues` 查看。

`speech repair-review` 可加 `--stage transcribe|align|punctuate|annotate`，仅提交指定阶段的失败或可复核任务。待确认转写的重叠区间暂缓对齐与补标点，确认后由队列继续处理。

接缝候选待核对时，只有实际源音频争议范围与后续任务重叠，才暂缓对齐与补标点。空闲复核会独立转写正文未覆盖的边缘。候选与现稿在已覆盖部分一致、且补出的内容与边缘原音的复转写一致时，才补入文稿并排队对齐。


### macOS 内测包的媒体依赖

0.1.1 起内测包的桌面与 CLI 优先查找可执行文件旁的 PodcastMedia/ffmpeg 和 PodcastMedia/ffprobe。缺少完整工具对时依次查找 /opt/homebrew/bin、/usr/local/bin、/opt/local/bin 和 PATH。只有动态库无法使用。解码错误不会切换到另一版本重试。

从应用包运行 `agent install` 会同步两项工具到已安装 CLI 旁，可脱离应用目录运行。移动应用不影响这份副本。配套目录缺少单项工具时返回 AGENT_CLI_MISSING，遇到用户修改返回 AGENT_INSTALL_CONFLICT。更新桌面后重新连接以同步。无内置工具的开发版继续支持系统安装。

## 本机组件（macOS）

桌面与 CLI 共用签名清单和安装服务。分项 ID 为 `runtime`（共享运行库）、`sensevoice`（转写、情绪和词表）、`align`（fa-zh）、`vad`（Silero VAD）、`punctuate`（智能标点）、`media`（可选完整 FFmpeg）。原 `speech` 仍表示运行库和前三个模型。单装任一模型前先装运行库，桌面自动处理此依赖。保留其他模型时不能移除运行库。旧版已装语音可直接复用。

```sh
podcastctl components setup
podcastctl components repair
podcastctl components install --id runtime
podcastctl components install --id punctuate
podcastctl components repair --id vad
podcastctl components remove --id align
podcastctl components list
podcastctl components profiles
podcastctl components select --id HASH   # profiles[].id；不能指定文件或目录
podcastctl components select --id python # 使用已配置的 Python 环境，不重新安装
podcastctl components select --id auto   # 恢复自动解析
podcastctl components catalog [--input DIRECTORY_OR_URL]
podcastctl components inspect --id speech --input "/绝对路径/组件目录"
podcastctl components install --id speech --input "/绝对路径/组件目录"
podcastctl components install --id punctuate --input "/绝对路径/组件目录"
podcastctl components install --id media --input "/绝对路径/组件目录"
podcastctl components update --id media --input "/绝对路径/新组件目录"
podcastctl components pause --id media
podcastctl components pause --id setup  # 暂停在线批量安装
podcastctl components remove --id media
```

- `--input` 接受本机绝对目录、HTTPS 根地址或本机回环 HTTP 测试服务。也可通过 `PODCAST_COMPONENT_SOURCE` 指定默认源。原语音包的四个分项沿用 speech.json 和 speech.json.sig，按白名单选取文件。其他组件使用对应的签名清单。安装器验证内置公钥签名、架构、固定文件集合、长度和 SHA256。未指定时只使用构建时明确配置的组件仓。没有组件源时，list 仍可查看已安装项；需要下载时返回 `COMPONENT_UNCONFIGURED`。
- `repair [--id ID] [--input DIRECTORY_OR_URL]` 无 ID 时按顺序核验运行库及四个模型，跳过完整 FFmpeg。逐项比对签名清单中的长度和 SHA256，正常项保留，缺失或损坏的项重新安装。已完成项在后续失败时保留。
- `list` 不联网。返回兼容的 items 和分项 models，后者每项包含 id、installed、version、bytes、progress。分项 pause、remove 和重试均以对应 ID 操作。catalog 的 models[].available.urls 列出实际下载地址或本地路径，inspect 单项也包含 urls。`catalog` 在列表基础上逐项读取并检查签名，返回 available（与 inspect 字段相同）或 error（code 和 message）。部分组件不可用时仍返回其他组件。source 是本次使用的根目录。版本低于本机时返回 COMPONENT_DOWNGRADE。同版本 update 可重新安装修复。
- `inspect` 只获取并验证清单，返回 version、download（压缩字节）、bytes（展开字节）、required（两者之和）。其他成功响应返回 items 数组（id、installed、version、bytes、progress）及 source、override。传输中 progress 包含 received 和 total 字节数。中断后用相同源再次 install 或 update，HTTP 续传需要 Range 支持。remove 清理该项和未完成的压缩文件。
- 推理后端：profiles 返回去重后的完整原生候选、automatic（默认原生配置）、python（available、reason、detected、pinned）、current 和 fallback；仅有默认原生安装时无须探测第二套。select 接受候选标识、python（已有默认 speech.json 的虚拟环境、脚本、依赖与本地模型齐备）或 auto（清除偏好）。检查不启动 Python，不保证模型加载或推理成功。切换只影响后续任务，不安装、替换或删除组件。PROFILE_BUSY 请在任务结束后重试。PROFILE_UNAVAILABLE 请重新检查本机方案。PROFILE_OVERRIDE 表示指定配置优先。
- `PODCAST_SPEECH_CONFIG` 显式配置优先，其后是有效的手动选择；自动优先托管原生语音包，再读取默认用户配置。list 的 hasSpeechPreference 仅表示已保存偏好；请用 profiles 查看实际配置和回退情况。手动选用的 Python 失效时优先回退原生，无原生时提示修复而不是启动未知程序。完整媒体工具优先于内置和系统版。更新或移除前请结束相应任务，已启动的进程不会热切换模型。
- `COMPONENT_ID` 表示 ID 无效，`COMPONENT_PLATFORM` 表示平台不支持，`COMPONENT_SOURCE` 检查源，`COMPONENT_INVALID` 检查签名、架构、组件文件或模型加载，`COMPONENT_SPACE` 释放空间，`COMPONENT_DEPENDENCY` 检查安装顺序，`COMPONENT_BUSY` 等待正在执行的操作，`COMPONENT_PAUSED` 可重新提交，`COMPONENT_IO` 检查目录和权限。

## 应用更新（macOS 0.1.3 起）

无需工程路径。与首页使用同一架构、版本和签名校验规则。

- `podcastctl update check` 按[构建渠道](release-channels.md)检查当前架构的更新 ZIP。普通构建返回 `channel: "disabled"`，不联网。公开版只查所属仓库的正式发布，不调用 gh。内部版还可读取内测版，受限时可复用 gh 登录；仅配置了 OSS 的内部版可设 `PODCAST_UPDATE_SOURCE=oss`。结果含 `current`、`version`、`arch`、`available`、`automatic` 和 `changes`，有新版时还返回 `bytes`。automatic 表示存在可验证的升级包，只有 DMG 时为 false。
- `podcastctl update download --output FILE` 获取高于当前版本的升级包，验证签名、版本和架构后写入新文件，返回同样的版本信息。不会覆盖已有文件。CLI 不会触发退出或替换正在运行的应用，安装重启由首页确认。
- 两个命令仅在调试构建中接受 `--input http://127.0.0.1:端口`。该服务根目录需提供对应的 metadata-x64.json 或 metadata-arm64.json 和版本目录。
- UPDATE_LOGIN 表示需要 GitHub 登录或仓库读取权限，UPDATE_SOURCE 表示来源不允许，UPDATE_NETWORK 表示请求失败，UPDATE_INVALID 表示索引不匹配或没有适用的升级包，UPDATE_SIGNATURE 表示包或签名验证失败，UPDATE_OUTPUT 表示目标文件不可写或已存在。

## macOS 存储与卸载

不传工程路径。以下命令只预览，返回 `items[]`（`name`、`path`、`bytes`）、合计 `bytes` 和 `applied`。按文件逻辑长度统计，嵌套路径及同一设备上的同一 inode 只计一次；实际释放量可能受其他硬链接、文件系统共享块和快照影响。

| 命令 | 范围 |
| --- | --- |
| `podcastctl storage inspect` | 当前用户的应用数据清单，不含应用程序。Codex 技能与集成仅在此显示 |
| `podcastctl storage downloads` | 仅清理未完成的、可确认归属的组件下载；失去断点，不移除已安装组件 |
| `podcastctl storage models` | 全部按需组件、下载残片和Python 语音环境，包括可选完整 FFmpeg |
| `podcastctl storage reset` | 上述内容、内部工程和媒体副本、设置、WebKit、缓存、日志；保留 Codex 技能和集成 |
| `podcastctl storage uninstall` | 重置并删除当前 CLI 所属的应用包，需从已安装应用的 Contents/MacOS/podcastctl 运行 |

后四项追加 `--apply` 才会永久删除。先备份内部工程，等任务结束。重置和卸载需先退出桌面。指定外部路径、使用安装镜像中的 CLI 卸载、用独立 CLI 卸载均不支持。不会扫描其他磁盘位置。Codex 技能和本地集成、应用数据目录外的自定义配置指向的文件、独立工程及其旁边的缓存、源录音、导出和下载的安装介质由用户管理。工程缓存用项目菜单或 `wave clear-cache` 清理。清理前请确认有可用的组件源或离线包。Python 语音环境未必能一键恢复，不能把全部模型清理当作清理下载使用。

存储面板只按已选项目预览、复核并尝试清理，按项目报告结果。工程缓存和可选组件分别使用已知工程及当前安装清单，媒体或语音使用时拒绝移除相关组件。若用 CLI 单独移除组件，参考 `components remove --id ID`（此命令还会移除该组件的下载残片）。界面磁盘缓存限正在显示的 WebKit 数据存储，独立 CLI 无法确认窗口归属，不提供删目录的替代命令。

`STORAGE_ARGUMENT` 表示操作或参数不支持，`STORAGE_BUNDLE` 表示需改用可写位置的已安装副本，`STORAGE_PATH` 表示固定位置有异常或符号链接，`STORAGE_BUSY` 表示请先等待任务完成或退出实例。文件访问失败时可能已部分清理，遇到 `STORAGE_IO` 检查权限并再次预览后重试。

## 离线验证签名更新

`podcastctl update verify --input DIRECTORY` 验证解压后的本地目录。保留当前架构的 `arm64.app.tar.gz` 或 `x64.app.tar.gz` 及其同名 `.sig`，不再展开内层压缩包。返回 current、version、arch、bytes、available、automatic 和 changes。仅当签名有效且版本更高时 available 为 true。命令不联网、不安装。UPDATE_LOCAL 表示文件缺失、非常规文件或超限，UPDATE_SIGNATURE 表示签名、架构或版本验证失败。桌面自动跳过同版或旧版。安装和重启需要用户在桌面确认。

### Apple Silicon 离线组件目录

如果已有适用于 macOS 14 或更高版本的签名组件包（完整或精简），解压后使用 `podcastctl components catalog --input DIRECTORY` 查看语音、标点。通过 `components install --id speech --input DIRECTORY` 安装语音，再以相同方式安装 punctuate。精简目录中的 upstream.txt 指示从 sherpa-onnx 官方 GitHub 获取标准权重。只匹配内置哈希，校验压缩归档和签名清单中的目标文件。完整包不联网。download 和 required 计入上游归档及本地压缩文件。暂停后使用同一目录重试，网络失败返回 COMPONENT_SOURCE，校验或模型加载失败返回 COMPONENT_INVALID。语音包不提供可选的完整 FFmpeg。先移除标点再移除语音，或执行 storage models 清理全部组件。

### 一键准备语音

`podcastctl components setup [--input DIRECTORY_OR_URL]` 在线最多四项并行下载，按依赖顺序校验和启用。完整离线目录仍串行。只安装缺少的本地语音和智能标点。指定 `--id speech` 仅安装语音。返回与 list 相同的组件状态。重复执行跳过已安装项，标点失败保留语音，重试时只补齐缺少项。复用错误码和签名校验。用 `components pause --id setup` 暂停整批在线安装，再运行 setup 续传。进行中 list 的 progress.phase 可为 download、local、ready、verify 或 load，分别表示网络下载、本地文件读取、已下载等待校验、解压校验和加载自检。

应用更新仓不会自动成为组件源。只有内部版对构建时指定的组件仓允许受限时复用 gh 登录。公开版和自定义地址均不使用 GitHub 登录。

指定兼容的组件仓后，两种 Mac 使用受签名保护的架构清单、原生运行库与项目适配的 fa-zh。SenseVoiceSmall 和词表、CT-Transformer、Silero VAD 由安装器直接从固定上游获取。自定义目录、完整离线包与 Lite 原有行为保留。组件列表支持逐项安装，CLI components setup 仍可安装组合。
