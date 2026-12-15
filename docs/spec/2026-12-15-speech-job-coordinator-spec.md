# 语音任务模块边界

先锁定已有行为，再拆文件。状态查询保持原 SQL 和同一读事务，文稿进度与 CLI 状态按同一语义读取。队列控制与执行分开，不改变作业领取、暂停/恢复、手动重试、抢占及后台优先级。执行与写回分开，不移动锁、事务、模型请求、诊断计时或事件的起止点。保持现有公开方法和 JSON 字段。

验收用真实 CLI、临时工程与合成语音文件。补充全量状态视图、旧工程表缺失、队列控制、阶段事件和取消写回等关键契约。每一拆分前后对照同名用例；不为行数做调度、媒体读取或线程优化。


编辑顺序：`queue.rs` 写入请求，`runtime.rs` 领取并调度，`stage.rs` 准备输入并调用模型，`writeback.rs` 核对并发布结果。在 `status.rs` 查询状态；只有保留的旧工程兼容路径可按原方法初始化复核表。

回归：`cargo test --locked --manifest-path src-tauri/Cargo.toml --test speech_results --test media_cli speech_`，以及 `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib speech_jobs::`。使用 FFmpeg、ffprobe 和 Python 3，不下载模型。另用 `--features editor-test-timing` 复跑；真实硬件性能和声音设备不属于这次改动的验收。
