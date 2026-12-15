# 架构约定

提供可以用文字操作的媒体剪辑基础能力。桌面和本地 CLI 共用一个编辑服务。产品覆盖从整集选材、结构重组、局部精修到组装另一版成片的整个剪辑过程。目前是 macOS 音频剪辑，支持 Intel 和 Apple Silicon。

| 组件 | 职责 |
| --- | --- |
| Tauri 2 + React/TypeScript + Vite | 查看素材与序列、全文阅读和搜索、选择编辑范围、试听和任务状态 |
| Rust | 项目与编辑事务、范围和版本校验、源时间映射、任务调度。桌面和本地 CLI 共用 |
| SQLite | 持久化素材引用、对齐稿、序列与版本、任务进度及产物索引 |
| FFmpeg | 媒体探测、解码及 WAV/RF64 封装。剪后 PCM 由 Rust 共享渲染器按块产生 |
| CPAL、Rubato、rtrb | 设备输出、后台采样率转换、有界单生产者单消费者缓冲 |
| 本地语音模型适配层 | 语音检测、转写和给定文本强制对齐。模型通过真实素材和分发测试选型 |

## 目录与依赖规范

### 仓库地图（现在）

| 入口 | 负责什么 |
| --- | --- |
| `src/main.tsx`、`src/app/AppShell.tsx` | React 启动、应用组装与页面切换。浏览器和桌面在同一套界面上接不同入口。 |
| `src/features/` | `projects`：首页、导入、存储；`components`：模型与组件管理（不是通用组件库）；`editor`：编辑工作区；`manuscript`：文稿、对齐/复核与剪辑痕迹；`timeline`：时间线与波形视图；`playback`：播放与跟随；`updates`：更新。 |
| `src/platform/`、`src/shared/` | 前者封装原生业务命令和通道，并管理文件选择和浏览器存储；后者保留跨功能数据合同、共用投影、`theme/`、`confirmation/`。产品组件和 Hook 不直接调用 Tauri 业务命令。 |
| `src-tauri/src/` | `main.rs`/`lib.rs` 启动与注册；`desktop/`、`bin/podcastctl.rs` 是两种入口；两者共享 `project/` 事务与 `editing/` 规则。`audio/`、`media/`、`speech/` 分别负责渲染/缓存/设备、素材探测、语音协议。另有组件、存储、启动和性能诊断模块。 |
| `src-tauri/tests/`、`src-tauri/capabilities/`、`src-tauri/icons/` | 前者是跨模块与 CLI 契约测试；后两者与 `tauri.conf.json` 一起维护桌面权限、图标和打包配置。 |
| `scripts/`、`.storybook/`、`.github/workflows/` | 运行时适配脚本、本地开发、诊断和发布入口；静态预览配置；CI 入口。原生语音工具在 `scripts/native-speech/`。不要在迁移前端时改这些入口的协议或位置。 |
| `docs/`、`skills/podcast-edit/` | 架构、维护、CLI 与 `docs/spec/` 功能规格；Agent 剪辑技能。规格附件在 `docs/spec/assets/`，是否可公开由维护者逐项核对清单，不能按目录推断。 |
| 根目录、`public/` | `index.html` 是网页入口，`app-icon.png` 是产品图标源图；Vite/TS 配置、依赖清单和锁文件留根目录。`public/` 当前仅跟踪占位，不用于产品代码或静态预览素材。 |

### 前端文件与命名

- `src/` 根只保留入口 `main.tsx` 和 `vite-env.d.ts`。其余归 `app/`、`features/<功能>/`、`platform/` 或 `shared/`。目录用小写英文，复合名用连字符；不建通用 `utils/` 或 `partN/`。
- 组件用 `EditorToolbar.tsx`；Hook 用 `useMainDocument.ts`（含 JSX 用 `.tsx`）；普通 TS 用 `lowerCamelCase.ts`。声明用 `.d.ts`，样式和组件就近。`platform/` 不放产品视图。
- 测试用 `.test.ts` / `.test.tsx`；当前 Storybook 只发现 `.stories.tsx`。测试和预览留在所属功能旁，场景名不必等于某个组件名。
- `pnpm test` 和前端 CI 检查工作树 `src/` 的前端位置、命名，以及已归类的文稿、项目导入、存储与最近列表、编辑器文件。对已划分的目录检查是否多嵌了一层；规则不猜测新文件的业务归属。快速运行 `pnpm test scripts/frontend-layout.test.mjs`。检查包含未忽略的新文件，排除已删除项、忽略的预览和产物；无 Git 元数据的归档只运行规则用例。诊断给路径、规则和改法。规则不猜业务归属，也不强制 Rust、脚本和文档改名；新增例外须逐路径说明。
- 单一职责仍可平铺；出现成组的行为、组件和测试再加一层功能目录，不统一建 `ui/`、`hooks/` 或 `components/`。只有多个功能已共享且语义一致才提到 `shared/`。Rust 入口与私有子模块沿用 `name.rs` 和同级 `name/`。

### Rust、脚本与文档归属

- Rust 手写 `src-tauri/src/`、`tests/`、`examples/`、`benches/` 的文件和模块目录用 `snake_case`，名字说明职责。Cargo 的 `build.rs`、`lib.rs`、`main.rs`、`mod.rs` 和公开 CLI 入口 `bin/podcastctl.rs` 按原契约留置，不是可随意改名的业务文件。
- `scripts/` 根保留开发、验证和发布入口；成组的点击诊断放 `scripts/editor-click/`，语音原生工具和适配放 `scripts/native-speech/`，独立夹具放其 `test/`。JavaScript、Shell 等用小写加连字符；需导入的 Python 用 `snake_case`，命令式 Python 可以沿用小写连字符。精准校验已归类的脚本，不凭通用名推断归属。
- `docs/` 根的常驻说明用小写加连字符；新规格直接放 `docs/spec/YYYY-MM-DD-topic-spec.md`，附件放 `docs/spec/assets/`。守卫保留已有引用的 5 个历史路径：项目基线、Skill 评估、点击基线、语音矩阵和启动记录。它们不是新文件的命名模板。
- `pnpm test scripts/repository-layout.test.mjs` 检查 Git 列出的对应路径，包括未忽略的新文件。路径检查只判断能从路径确定的规则，不替代 Cargo 的模块编译检查。同一套测试还检查 `src/`、手写 Rust 与测试、`scripts/`、`.storybook/` 和根 Vite/样式配置的源码行数（上限 1,000 行，800 行复核职责）；不计数据、文档、忽略目录和生成声明。不合规项报告路径、规则和改法。


### Rust 工具链与回归

- `rust-toolchain.toml` 固定开发和 CI 的 Rust 工具链及 rustfmt、Clippy。项目使用 Edition 2024；固定工具链不是对更早 Rust 版本的兼容承诺。
- 只检查格式用 `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check`。常规 CI 单独运行它，并显式检查 `tests/media_cli/` 的 `include!` 文件，不需要编译桌面。Clippy 使用默认 lint，有警告即失败；只允许为具体函数或类型注明理由，不做整 crate 忽略。
- macOS 从仓库根运行 `pnpm run build` 后执行 `bash scripts/test-contributor.sh`（需要 `.node-version` 指定的 Node、FFmpeg 和 ffprobe）。与 GitHub 的 ARM、Intel 两个 macOS 检查走同一入口：默认配置跑 Rust 核心和真实 `podcastctl` 合成项目回归；启动诊断检查编译及模拟运行时，编辑计时和桌面内置页面检查编译，ARM 额外检查语音性能预览开关。不会启动设备、运行长音频基准、打包、签名或发布。
- 默认入口取齐锁文件依赖后，在空 HOME 中离线运行，只允许本机回环测试替身。`--cached` 使用已有 Cargo 依赖缓存，只有显式设置 `CARGO_TARGET_DIR` 时才复用构建目录；不下载新依赖。CI 仍保留私仓 macOS 检查仅手动触发的策略。

### 呈现与流程边界

- `*View.tsx` 以 props 获取数据和回调，负责展示；局部焦点、展开/收起和纯格式化可以留在 View。不在 View 中读取平台数据或发起业务流程；`import type` 只描述 props 合同，不产生运行时依赖。
- `*Page.tsx` / `*Dialog.tsx` 组装页面或模态，并按需调用 `useX.ts` 流程 Hook。不是所有 Hook 都负责业务：普通 React Hook、只处理局部交互的 Hook 可以在 View 使用。纯逻辑文件以动作和对象命名，例如 `formatStorageSize.ts`、`validateSelection.ts`；不要求现有小组件改名或一律加 `View`。
- `pnpm test scripts/view-boundary.test.mjs` 检查工作树的 `*View.tsx`。按 TypeScript 配置解析相对路径与已配置的别名，检查静态导入/转发以及字面 `import()` / `require()`。禁止依赖 `platform/`、直接引入 Tauri，以及从有直接原生依赖的模块引入 `useX` 导出；另外明确识别少数通过回调执行编辑、复核、播放的业务 Hook（见守卫中的 `callbackFlows`）。
- 测试和 Storybook 不按 `View` 检查，同一模块明确导出的纯计算不因 Hook 得名而受限。守卫解析实际导出符号及静态转发，不推测任意组件的内部依赖或动态构造的模块名。报错时把流程移到父级，再通过 props 传入视图。
- 同一组测试检查运行时依赖方向：`shared/` 不加载 `platform/`、`features/` 或 `app/`；`platform/` 不加载功能或应用页面。可静态解析的别名、转发、字面 `import()` 和 `require()` 同样受限。显式的 `import type` / `export type` 不产生运行时依赖，允许旧浏览器合同使用。该规则不替代整图循环依赖检查。

### 原生调用边界

新增 Tauri 接入放在 `src/platform/`，以有业务含义的窄接口供页面与 Hook 调用；不要转发通用 `invoke` 让页面重新拼原生协议。视图测试可模拟适配层，原生契约测试模拟 Tauri。

`pnpm test` 和前端 CI 解析当前工作树源码。检查直接引入、动态导入/require、Tauri 全局和相应调用；残留清单只允许既有环境探测和测试模拟，精确绑定文件、原生模块、导入或调用项及次数。不能给生产业务直调开新例外，也不能借测试或 Storybook 加宽规则；迁走旧模拟后删除相应记录。快速运行 `pnpm test scripts/native-boundary.test.mjs`。

检查复用文件位置守卫的 Git 范围（已跟踪及未忽略的新文件，不读私有/构建目录）。无 Git 元数据的源码归档仍运行规则测试，不扫描整树。它检查可静态识别的依赖和命令名，不做全程序的数据流推断，也不替代原生权限或业务协议测试。

### 当前关键边界

- `features/editor/App.tsx` 组装正文、工具栏与时间线。`SharedSourceEditor.tsx` 接线工程、素材与版本选择，不持有原生播放会话；`editor/playback/useNativePlaybackSession.ts` 负责原生播放请求、停止、状态轮询、位置和重试，经 `platform/nativePlayback.ts` 接入既有命令。 `useNativePlaybackCache.ts` 则负责读绿线就绪区间和投影，播放通知与定时读取不抢占同一在途查询。两处入口、全工作台样式及只依赖其上下文的剪辑快捷键、试剪命令、原生播放接线留在编辑器根。浏览器侧播放器与播放跟随见 `features/playback/useEditorPlayback.ts`。
- `editor/media/` 分管素材清单轮询（`useProjectAssetInventory`）、波形批次与在途通道（`useEditorWaveforms`）、原音短试听和临时 URL（`useSourceAudition`），通过 `platform/nativeEditorMedia.ts` 接入。路由用工程路径标识工作台，旧波形和试听结果不能更新新工程。波形峰值不是绿线所用的播放 PCM。
- `features/editor/` 的 `workspace/` 放分栏、侧栏、工具栏、播放控制及工作台预览；`sessions/` 放进出工程、快照与会话审阅；`activity/` 放 CLI 执行动效和诊断。语音任务本身仍在 `manuscript/speech/`，详细性能面板由 `editor/activity/SpeechPerformance.tsx` 提供。
- `features/manuscript/` 按职责查看：`document/` 是正文、投影和同步；`selection/` 是选区、选区工具和段落移动；`annotations/` 是大纲、标记和情绪呈现；`speech/` 是语音任务、对齐和人工复核；`traces/` 是剪辑痕迹与移动链接。相关样式、测试和预览就近放置。
- `features/projects/import/` 的表单负责输入、配对与反馈，`platform/nativeProjectImport.ts` 接入选择器、拖入订阅和媒体探测；`AppShell` 接线新建路径，`nativeProjects.ts` 持有新建协议。追加已有工程归 `editor/media/useEditorMediaImport.ts`。已有工程批量导入不是一次事务：后项失败仍保留先前已提交的素材；新建工程失败仍清理本次新建目录。
- `features/projects/relink/` 的 View 展示缺失文件，Hook 管取消、暂时打开、找回和重新打开；`recent/manageRecentProject.ts` 管改名、移除、清缓存和另存后的最近记录。保留原单次确认与删除令牌，不让 View 执行写入。
- `editor/sessions/saveVersionedTimelineEdit.ts` 保留原编辑版本和忙重试，`platform/nativeManuscript.ts` 管桌面时间线写入和文字编辑回执。源轨文稿读取和过期写回过滤归 `editor/media/useSourceTrackDocument.ts`，原生读取、标记、结构命令由 `nativeEditorMedia.ts` 适配。原生拒绝旧版本或无效字 ID 时，不更改已有波形或文稿；撤销冲突保持当前范围，提交后才读回新版本。
- `platform/nativeProjects.ts` 核验工程、读取缺失素材信息、接入系统打开事件和活跃工程标记；`AppShell` 决定何时挂载、何时切回首页，以及如何提示。开发演示不进入真实最近记录。
- `manuscript/speech/speechSession.ts` 串行任务写入并淘汰过期读回；`nativeSpeechQueue.ts` 封装进度、句子复核和队列协议；`nativeSpeechWorker.ts` 负责工作进程事件通道及租约、焦点、播放预算传输。前端 `useSpeechJobs.ts` 仍拥有轮询、计时和文稿版本发布；`useProjectExit.tsx` 拥有退回首页的确认与继续/暂停，`nativeProjectAudio.ts` 只接收会话号和选择。Rust 仍决定何时真正取消后台任务。
- `features/projects/recent/` 按列表刷新和显示分工：`useRecentProjects` 先交付基础项目，再经 `platform/nativeProjects.ts` 补齐缓存与标题；`RecentProjectsView` 用 props 呈现列表和转发操作。`AppShell` 仍决定何时加载、维护路由和原生文件打开订阅；`ProjectHome` 保留菜单、确认和首页诊断。
- `features/projects/storage/` 负责存储与卸载：`StorageDialog` 管原生模态和焦点，`StoragePlanView` 显示清单，`useStorageDialog` 管预览、确认与刷新的顺序。`platform/nativeStorage.ts` 适配 `storage_action` 请求与返回类型，原生仍是令牌和实际清理的权威。
- 首页「体验示例」由用户主动打开。`project/intro_demo.rs` 从内置录音和时间表创建独立工程，沿用正常标记、剪辑、快照和导出服务；不把带本机路径的数据库打进应用。它与开发期的测试信号演示无关。
- 文稿同步：`SharedSourceEditor` 接收轮询和语音通知，`manuscript/document/useMainDocument.ts` 按工程、版本合并读取，增量断档才重读整稿。`platform/nativeManuscript.ts` 适配原生文稿协议，删字/历史重试复用原操作 ID。CLI 与界面都读 Rust 已提交的数据。见[文稿同步规格](spec/2026-12-15-manuscript-sync-spec.md)。
- `project/store.rs` 管工程与 SQLite 事务，`history.rs` 管撤销与重做，`files.rs` 管工程文件，`snapshots.rs` 管工程快照。`track_documents.rs` 管轨道文稿。`editing/manuscript_projection.rs` 生成桌面与 CLI 共用的主序列文稿投影，`project/render.rs` 协调试听与导出。`live.rs` 是兼容导出，不是第二套引擎。

保持小功能平铺。之后迁移文件也须同步导入、测试替身、样式和预览路径，并在旧、新位置跑同名用例。Rust、维护脚本和历史规格不随前端重排。见[早期目录迁移规格](spec/2026-12-08-repository-layout-spec.md)。

## 整理验收与剩余边界

此轮验收核对 605 个跟踪文件（前端 `src/` 230、Rust/Tauri 160、文档和附件 99、脚本 82，其余为 CI、预览、Skill 和根配置）。行数守卫覆盖 459 个手写代码、样式和测试文件，均低于 1,000 行。9 个达到 800 行的文件按职责复核：最长的生产模块是 `components.rs`（963 行），前端最长的是共用合成夹具的 `SharedSourceEditor.test.tsx`（865 行）。音频缓存、音频设备与版本事务的短小边界优先于按行数拆分。

- 普通 `pnpm test` 检查目录、命名、千行上限、View、生产原生接入和运行时依赖方向；TypeScript、样式、前端构建与静态 Storybook 分开验证。Rust/CLI 使用合成素材覆盖版本、轨道编辑、失败和回滚。
- 未改动 Rust 项目事务、原生命令、同步节奏和业务输出。待打开项目槽只在赋值或取走路径时持有锁；模拟故障可重现锁中毒后拒绝取走旧路径的现有行为。本轮不静默忽略中毒或恢复未验证的状态；将来若要改成可重试错误，单独约定待处理路径和页面反馈。模拟原生契约的测试不证明真实模型安装、更新签名、macOS 播放设备或发布渠道；这些应各自验收。本地公开候选清单不代表发布授权。

### 原生兼容清单逐项归类

`scripts/native-legacy.json` 精确列出 7 个文件、24 条导入/调用/测试替身记录，不是 24 个原生命令。业务生产命令无豁免；测试会拒绝向清单加入新的生产条目，已无效的旧条目也必须删除。

| 文件或职责 | 条目 | 保留原因 |
| --- | ---: | --- |
| `app/AppShell.tsx` | 2 | `isTauri` 的导入与调用，判断当前是桌面还是浏览器，不发出原生业务请求。 |
| `SharedSourceEditor.test.tsx`、`SpeechPerformance.test.tsx`、`StorageDialogFlow.test.tsx` | 10 | 已有回归直接模拟原生边界，产品不加载。 |
| `ProjectOpening.stories.tsx`、`ProjectSnapshots.stories.tsx`、`WorkbenchPreview.stories.tsx` | 12 | 展示工作流所需的旧 Storybook 模拟，产品不加载。 |

- 组件与模型操作在 `nativeComponents.ts`；查询、下载、安装与重启在 `nativeUpdates.ts`，各页面保留原交互和错误提示。
- 快照在 `nativeProjectSnapshots.ts`，PCM 全量补全及订阅在 `nativePlayback.ts`。诊断、按需性能采集和常驻任务计时共用 `nativeEditorDiagnostics.ts` 的协议入口，不共用开关。会话在 `nativeLiveProjects.ts`；当前普通路由不传入 `liveSession`，兼容 Hook 及其它原生审批入口按原契约保留。
- WAV 导出、语音人工复核和 Agent 交接由 `nativeWavExport.ts`、`nativeSpeechReview.ts`、`nativeEditorHandoff.ts` 适配。独立轨波形前端在现有路由有互斥条件：编辑器只有配对源轨才有单独素材 ID，但波形读取分支排除了配对轨。没有为了消除直连而启用或删除这个分支；`nativeEditorMedia.ts` 保留协议，Rust/CLI 的独立轨命令继续有回归。

Rust 保留项目创建、导入、复制和重连的现有事务边界。`live.rs` 是兼容导出；`scripts/editor-click/report.mjs`、`scripts/native-speech/export.py` 在各自目录有明确上下文，不为统一字面风格改名。

测试目录的 `media_cli.rs` 是刻意保留的集成入口；`media_cli/` 按来源与资料、轨道编辑、播放缓存、时间线、文稿编辑、语音队列、模型和复核分组，共用合成夹具。用 `include!` 保持同一测试 crate 及原测试名，旧的 `cargo test --test media_cli <用例名> -- --exact` 可以继续运行。组件测试移出后仍保留原有模块筛选名。这些不是业务代码的分层例外。

## 源素材、文字和序列

- 一个项目可以有多个音频素材与多个剪辑序列。源素材和源时间轴保持原样。没有字幕时先本地转写；已有文本和句级 SRT 可作为对齐参照。
- 对齐稿给每个可编辑文字单元稳定标识与源位置，记录不确定区间。任意范围可加标记。内容标记锚定在源素材，随素材在剪后稿投影。结构标记锚定在序列，三级章节可按父子关系嵌套，同级互不重叠。局部校正有独立的对齐版本，程序保留未匹配音频和原文。见[正文、树状大纲与音文联动](spec/2026-12-07-transcript-outline-spec.md)。
- 序列保存有序的源时间区间。区间以素材标识、整数起止时间和半开边界表达。一个源片段可重复使用，每次在序列里出现都有自己的标识。粗剪、段落重排、字级删减和跨素材集锦复用这一模型。
- 编辑序列的剪后稿按实际顺序生成，并能反查源位置。试听、导出和字幕使用同一编辑版本。撤销通过版本完成。独立序列可复用素材与对齐数据。

## 当前版本边界

新导入的 SRT 和波形工程共用 SQLite 渲染版本。主轨路由、波形删减和按文稿范围删减都进入同一个版本和撤销历史。旧的 IndexedDB 剪辑历史仍沿用原路径；桌面撤销历史和快照保存在 SQLite。源文件信息用于检测素材或缓存是否失效，不等于内容指纹。[README 的近五小时实测](../README.md)统计导入后的本地语音预处理，不代表实时播放、剪辑或导出的保证。

同一容器的音轨共享素材起点和波纹编辑。探测结果保留各流 PTS、时间基准和轨名提供的角色提示。剪后试听与导出共用按磁盘偏移读取的源缓存，磁盘缓存可以从项目首页清理。符合寻址条件的源音轨可按需解码目标附近的块。桌面连续定位只保留最新请求，设备回调切换待播缓冲，工作线程复用 CPAL 输出流。见[源时钟与同步组基线](spec/2026-12-07-source-clock-spec.md)、[磁盘 PCM 与共享渲染](spec/2026-12-07-pcm-render-spec.md)和[连续实时试听](spec/2026-12-07-realtime-playback-spec.md)。

SQLite schema 2 将撤销历史逐条存入独立表，当前状态保留片段实例和当前版本。历史与工程变更共用一个事务。素材序列和跨素材主序列使用同一个时间映射与渲染计划。未组装主序列时沿用第一份素材的剪辑。独立文件对齐到同一同步组和视图扩展仍待实现。见[工程时间线](spec/2026-12-07-project-timeline-spec.md)和[桌面和 CLI 共用主序列](spec/2026-12-08-shared-main-sequence-spec.md)。

PCM 读写细节按用途维护：`audio/pcm_cache.rs` 协调读取和解码，`audio/pcm_cache/cache_files.rs` 管文件校验、清理与容量，`audio/pcm_cache/coverage.rs` 只读取已就绪的播放区间。波形上方的缓存线不反映转写完成度。参见[PCM 存储与就绪视图](spec/2026-12-15-pcm-storage-boundary-spec.md)。

设备播放逻辑在 `audio/playback.rs`，输出回调、设备时钟、过期请求和 PCM 供给测试在 `audio/playback/tests.rs`。组件存储仍按 `components.rs` 的签名安装入口、`components/batch.rs` 的下载批次以及 `components/profiles.rs` 的方案选择维护。

## CLI 命令分派

- `src-tauri/src/bin/podcastctl.rs` 统一解析参数、校验工程身份、记录活动和输出响应。无工程的 `mark types` 留在入口。大稿件的 `timeline document` 直接输出项目服务序列化的字节，避免再构造一份 JSON 对象。
- `bin/podcastctl/speech.rs` 处理语音状态、任务控制和复核命令；`bin/podcastctl/document.rs` 处理文稿、章节、段落、标记及简略回执。两个模块从入口借用当前工程和参数，调用项目服务，不自行管理事务。对照修复用的 `--input` 仍单独读取。
- 改动命令先跑 `cargo test --locked --manifest-path src-tauri/Cargo.toml --test cli_dispatch`，再按[命令兼容性规格](spec/2026-12-15-cli-dispatch-boundaries-spec.md)回归实际读写和重试。

## 本地 Agent 接口

- Agent 可以读取或导出完整源稿与序列稿，也可以按章节、时段、关键词和上下文定位。固定快照支持分页，不完整的处理范围明确报告。
- CLI 提供机器可读契约。外部入口与桌面共用[固定标记字典和筛选预设](mark-taxonomy.json)、来源和范围，也共用创建序列、插入、删除、拆分、移动、校正、试听、应用、撤销和导出能力。接口交换可引用的源区间或序列出现位置。
- 预览、应用和导出以明确版本为准。版本用于复现结果和检测编辑冲突。用户可直接编辑和导出任意可渲染的序列版本。Agent 代剪时按用户确认的意向执行，收到用户导出指示后调用同一导出接口。低可信切点、多个匹配、版本冲突或失效锚点返回结构化结果，状态更新通过事务完成。重复请求可安全重试。
- Agent 负责选材与编辑决定，软件负责定位、剪口验证、持久化和渲染。MCP 或其他入口以后可复用同一服务。默认处理在本地。

## 长任务与验证

- 原音按块处理，有界内存，已就绪片段可先读、先剪。任务进度和可复用产物持久化，恢复后跳过仍有效的窗口。
- 编辑审阅视图依赖同一版变更记录，提供删除痕迹、移位起点与落点、带原因的黄色风险标记及原版和剪后试听引用。
- 用户在界面和 Agent 通过 CLI 可以交替接手同一序列。验证需覆盖两种入口的输出一致、多个序列间的独立性、导出字幕与音频同步。
- 字级位置用于定位。可剪边界由最短气口设置、局部语音和波形证据判断。文稿位置可直接定位播放，未提交的手动试剪由临时序列驱动试听。章节粗剪可使用已验证的段落边界，不用等待区间内部所有字都达到精修条件。

[MVP spec](spec/2026-12-06-transcript-editing-mvp-spec.md) 定义接口能力、端到端任务和验收指标。
- 同一工程的桌面与 CLI 共享单槽波形生成，固定线程预算和流式取峰值。播放及预取独立于波形槽。主序列的音频版本变化时，编辑器按新旧时间线映射当前位置，再请求切换播放；仅文字变化不会触发这次切换。见[并行编辑和试听](spec/2026-12-07-concurrent-edit-playback-spec.md)。

## 长音频转写

- `speech/worker.rs` 承载独立的 VAD、ASR、对齐和标点进程协议。检测器报告相对语音区间，不改变源文件。识别器在可用的上下文里推理，按 `ownedStartMs` 到 `ownedEndMs` 交付本段文字。
- `speech/segmentation.rs` 只决定区间与候选停顿的取舍。`project/speech_jobs/planning.rs` 按当前焦点读取局部 PCM，检测和推理均在 SQLite 写事务之外。一次事务将待规划范围拆成已定界任务及左右余量，重开、快照和失败重试复用相同边界。
- `project/speech_jobs.rs` 保留队列数据结构、表结构与共享音频输入。命令从 `queue.rs` 入队或更改状态，从 `status.rs` 读取任务进度与复核详情。
- `project/speech_jobs/runtime.rs` 持有工程级调度锁，检查播放优先级和任务代次后领取任务；`stage.rs` 取音、推理、组织结果并按原条件回退。后台对齐可返回草稿，不直接写稿。
- `project/speech_jobs/writeback.rs` 在写事务内重查任务、素材和当前稿件，保留撤销和版本规则；成功提交后才通知界面。回归入口见[语音任务模块规格](spec/2026-12-15-speech-job-coordinator-spec.md)。
- `project/speech_jobs/transcription.rs` 将识别结果转成原始时间轴上的候选词和情绪。相邻窗口的归属判断和对现有稿件的冲突检查是两件事：前者在组装候选时完成，后者留在事务里。
- `project/speech_jobs/alignment.rs` 挑选仍待对齐的句子，核对字序、相邻时间边界和整批结果。单句回退和整批校验共用同一套规则。两个结果模块均不读写工程或调用模型。参见[语音结果边界与回归用例](spec/2026-12-15-speech-result-boundaries-spec.md)。
- 每段独占一段源时间，上下文仅供推理。转写进度按独占时长累计，标点与对齐独立调度。配置与兼容规则见 [CLI](cli.md) 和 [动态分段规格](spec/2026-12-11-dynamic-asr-spec.md)。
