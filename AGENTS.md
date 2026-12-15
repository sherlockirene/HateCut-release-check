# 仓库贡献指南

本指南适用于 `podcast-desktop/`。修改功能前，先读 [README](README.md)、[架构文档](docs/architecture.md) 和相关的 [功能规格](docs/spec/)。

## 项目结构

- 按[目录与依赖规范](docs/architecture.md#目录与依赖规范)归档新增文件。前端按用户功能组织，组件、状态、样式与测试就近放置。共用代码在多个功能实际复用后提取。
- Rust 按工程事务、编辑规则、素材、音频模块组织。桌面命令和 CLI 共用业务逻辑。保留 Tauri 构建目录和单一 Cargo crate，目录随实际文件创建。
- 迁移已有文件时，先做可验证的整文件移动。拆分逻辑另行按规格实施。`docs/spec/` 规格命名为 `YYYY-MM-DD-功能-spec.md`。

## 启动、构建与测试

在 `podcast-desktop/` 执行。装好 macOS 命令行工具后，有 pnpm 就运行 `pnpm run dev`，没有就运行 `bash scripts/bootstrap.sh`。两者都会自动准备固定工具链和依赖，工具路径只在子进程内生效；不想启动用 `bash scripts/bootstrap.sh --prepare`。

| 命令 | 用途 |
| --- | --- |
| `pnpm install --frozen-lockfile` | 按锁文件安装依赖 |
| `pnpm dev` | 关闭旧实例并启动桌面开发，前端热更新，Rust 增量编译后重启 |
| `pnpm lint:styles` | 检查组件是否绕过主题颜色 |
| `pnpm test` | 运行 Vitest，含仓库命名与归属、文件行数、前端呈现和原生调用边界检查 |
| `pnpm storybook` | 浏览器热更新预览现有组件 |
| `pnpm run build` | 检查 TypeScript 类型并构建前端 |
| `pnpm run clean:rust` | 清理 Rust/Tauri 编译产物。追加 `--dry-run` 可预览 |
| `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check` | 检查 Rust 格式，不改文件 |
| `bash scripts/test-contributor.sh` | `pnpm run build` 后在 macOS 运行与 CI 相同的 Clippy、Rust／CLI 回归与特性检查 |
| `pnpm run bundle:mac --debug` | 生成 macOS 调试包。修改启动或打包流程后，启动应用验证 |

## 编码规范与架构约定

TypeScript 和 CSS 使用两个空格缩进，React 组件用大驼峰命名，目录名使用英文。Rust 模块和函数用 `snake_case`，执行 `cargo fmt --manifest-path src-tauri/Cargo.toml` 格式化，Clippy 按固定版默认规则检查；现有局部例外说明原因，不全局关闭 lint。参见 [Rust 工具链与回归](docs/architecture.md#rust-工具链与回归)。提交锁文件，用户素材、模型权重、缓存和导出产物存放在源码目录之外。

桌面界面和 Agent CLI 共用同一套 Rust 编辑服务。Agent 通过结构化接口读取全文、选材、调序和导出。原始素材只读，试听、导出和剪后字幕使用同一序列版本。

## 代码规范

- **先找现有归属。** 新逻辑放进已有职责模块，找不到合适位置再建模块。UI 和 CLI 共用业务实现，不各写一套。
- **按命名约定落文件。** React 组件用 `ComponentName.tsx`，Hook 用 `useX.ts`（含 JSX 用 `.tsx`），普通 TS 用 `lowerCamelCase.ts`；目录用小写英文，复合名用连字符。测试 `.test.*`、预览 `.stories.tsx` 跟随所属功能。不要把页面放进 `platform/`。查[仓库地图和前端规则](docs/architecture.md#前端文件与命名)；先跑 `pnpm test scripts/frontend-layout.test.mjs` 检查新路径，不要绕过失败用例。
- **Rust、脚本和规格也按归属放置。** Rust 手写模块和目录用 `snake_case`；可执行脚本用小写清楚描述用途，需导入的 Python 用下划线。产品规格直接放 `docs/spec/YYYY-MM-DD-topic-spec.md`，配图与数据放 `docs/spec/assets/`。运行 `pnpm test scripts/repository-layout.test.mjs`；保留 Cargo 固定入口、公开命令名和历史链接，不用改名代替明确职责。
- **Shell 兼容 macOS 自带的 Bash。** 变量紧接中文等非 ASCII 字符时用 `${变量}`；工具准备改动要覆盖英文和中文 UTF-8 下的旧 Node 冷启动。运行 `pnpm test scripts/source-bootstrap.test.mjs`。
- **按角色命名。** `*View.tsx` 接收 props，负责展示，可保留局部焦点、展开状态和纯格式化；不运行平台接口或业务流程 Hook。页面或模态需要组装流程时，用 `*Page.tsx` / `*Dialog.tsx`，按需用 `useX.ts` 管有状态的流程（有 JSX 才用 `.tsx`）。普通 React／局部交互 Hook 仍可在 View 使用。纯逻辑按动作和对象命名，如 `formatStorageSize`、`validateSelection`；小组件不必强加 View 后缀。见[呈现与流程边界](docs/architecture.md#呈现与流程边界)。
- **原生调用不进页面。** 新增 Tauri 调用放在 `src/platform/`，用业务接口给页面和 Hook 使用。生产业务命令不允许新增或保留清单豁免；已有环境探测和测试替身按实际记录。见[原生调用边界](docs/architecture.md#原生调用边界)。
- **按职责拆，不按行数切。** 每个模块只负责一类工作，文件名应能说明去哪找什么。禁止用 `part1`、`part2` 或通用 `utils` 藏复杂度。
- **控制文件增长。** 手写源码和测试达到 800 行时，先检查是否混了职责；上限 1,000 行，由 `pnpm test` 检查。按职责拆分，不凑行数。生成文件和数据不计。
- **先测再拆。** 先在旧实现上通过覆盖正常路径、失败和边界的测试，再拆分并复跑同一组。不要删测试或放宽断言来让重构过关。
- **重构不夹带行为变更。** 不顺手改 UI、调度、数据格式、CLI 契约或性能参数。行为变更单独提交。
- **提交前核对。** 检查改动文件的行数和职责，说明实际跑了哪些测试、哪些没验证。模块入口变了就同步更新架构文档。

## 组件复用（强制）

实现功能前必须检查仓库现有组件及成熟的开源组件、插件。存在满足需求且与技术栈、许可证和可访问性要求兼容的方案时，必须复用。只有明确的需求无法满足时才可自研。选型和自研原因写入对应功能规格。

## 卡片与选中态（强制）

- 卡片参考 Apple 通知卡片的层次，优先展示用户内容。时间和原因标签作为辅助信息，悬停标签可读完整原因。长正文可缩略，点击卡片展开并保留原有操作。
- 卡片默认、悬停和选中状态都禁止使用主题色描边。选中态通过中性材质的明度、透明度或阴影变化表达。键盘焦点保留独立可见的中性焦点提示，深浅色均需验证。

## 主题颜色（强制）

- 颜色统一从 `src/shared/theme/theme.css` 的用途变量读取。组件 CSS 使用 `var(--…)`、继承色、`currentColor` 或 `transparent`。基础色阶由 Radix Colors 提供。
- 能复用现有用途就沿用现有变量。新增用途需在 Storybook 的浅色、深色场景中验证。Canvas 从 CSS 读取解析后的颜色。
- 改动界面后执行 `pnpm lint:styles`、`pnpm test` 和 `pnpm run build`。前端构建会自动运行颜色检查。

## CLI 与桌面验收

- 新增或修改 CLI 命令、参数、JSON 字段、错误码或行为时，同一次改动更新 [CLI 参考](docs/cli.md)、`podcastctl --help`（涉及用法时）和相关合同测试。
- 顶级帮助优先展示日常剪辑命令。改动 Agent 工作流时同步验证 `skills/podcast-edit/`、二级帮助与安装包内的 CLI。
- 项目操作走共享服务和 CLI。仅在用户授权的界面设计核查中用 Computer Use，功能验收用自动化测试、CLI 和产物检查。新增用户可执行的任务，同一变更中提供 CLI 入口与契约测试，复用桌面使用的共享服务。
- 验收只运行一个桌面实例。复用已开的窗口，需要换构建时先结束自己的旧验证进程。用再次启动验证窗口聚焦，禁止为并行验收创建额外应用标识。CLI 可与桌面同时运行。

## 测试与提交

实现前在功能规格中确认范围和验收条件。先写行为测试，确认它因目标功能缺失而失败，再实现并重跑测试。前端测试命名为 `*.test.ts` 或 `*.test.tsx`。覆盖受影响的编辑、失败和恢复路径，涉及两种入口时验证桌面与 CLI 结果一致。

每次完成并验证修改后，将本次改动提交到 Git。使用简短、描述具体动作的中文提交标题。拉取请求应链接相关规格或议题，说明用户可见的变化和验证结果。界面有改动时附自动化验证结果，用户可在桌面复核交互。
