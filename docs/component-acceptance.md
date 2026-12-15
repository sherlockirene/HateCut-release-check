# 无登录组件验收

**当前结论：可构建原生运行库，Intel 的语音检测已实测；从空环境安装到自动转写仍未通过。** 应用和组件使用不同的公钥。应用发布成功不意味着有可安装的语音组件。

以下命令均从仓库根目录执行。使用原生 macOS 终端、Node.js 24、Python 3、Rust 和 Xcode 命令行工具。已缓存 Rust 依赖时可以使用 `--offline`。测试不要求 GitHub 账号或正式签名私钥。

## 1. 只构建已核实的输入

[输入清单](../scripts/native-speech/inputs.lock.json)按架构固定 sherpa-onnx、ONNX Runtime、头文件和 VAD 摘要。两种架构都使用 ORT C API 18；这不是动态库版本号。来源与许可见[第三方组件](third-party-components.md)。

| 清单 | 运行库 | 本轮验证 |
| --- | --- | --- |
| x86_64 | sherpa-onnx 2.0.4 / ORT 1.28.2 | 在 Intel 上独立构建两次，语音程序、两份动态库和 VAD 逐字节一致。7.361 秒合成中文检出 3 段，等长静音 0 段，重复结果一致。 |
| aarch64 | sherpa-onnx 1.13.4 / ORT 1.24.4 | 已核对官方压缩包、架构、依赖和头文件摘要；未在 Apple 芯片上执行。 |

```sh
node scripts/native-speech/runtime-only.mjs list x86_64
node scripts/native-speech/runtime-only.mjs list aarch64
```

只需将目标架构的三份公开文件按 URL 原文件名放入独立的 `CACHE` 目录。下列命令不联网，自动选择本机架构。输出目录必须在源码仓以外且尚不存在。

```sh
node scripts/native-speech/runtime-only.mjs prepare "$CACHE" "$NEW_RUNTIME"
```

脚本先核对 SHA-256，修正库加载路径，编译原生语音程序，做本地 ad-hoc 签名并加载 VAD。输出只供本机验证，**不是可发布的组件包**。此脚本不下载或打包 `onHold` 中的三个模型。fa-zh 的现有转换产物已查明来源，无需重新导出；[公开分发条件](third-party-components.md#fa-zh-字级对齐)仍待核对。

## 2. 验证清单、下载和失败回退

```sh
pnpm exec vitest run scripts/native-speech/runtime-only.test.mjs
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib -- components::acceptance:: --test-threads=1
cargo build --locked --manifest-path src-tauri/Cargo.toml --bin podcastctl
CLI="${CARGO_TARGET_DIR:-$PWD/src-tauri/target}/debug/podcastctl"
node scripts/native-speech/test/fixtures.mjs "$CLI"
```

`CLI` 是上一步生成的 `podcastctl` 路径。测试使用现有 v1 的文件顺序、gzip 和 JSON，两个架构分别生成模拟清单。临时 RSA 密钥只在生成器进程的内存中使用。

- 正向测试在独立空 HOME 下从 `127.0.0.1` 取模拟文件，走桌面与 CLI 共用的 Rust 安装服务。只有该单元测试进程可以为这次下载指定临时验证公钥。模拟程序只能响应加载检查，不做推理。
- 错误签名、错误架构、同长度且可解压但摘要错误的文件、加载失败均须拒绝。检查每个已有模拟组件的活动指针和全部文件摘要；另验正常升级及拒绝降级。
- 最后一条命令使用真正的 CLI，预期**拒收**临时签名且不激活任何组件。正式验证公钥、已安装组件复核及真实更新路径不变。

## 3. 用新合成的中文语音检查完整链路

需要本机已有 Tingting 语音。先在独立测试目录准备媒体工具。以下示例的 `CLI` 路径应指向刚编译的测试文件，不是已安装的应用；构建脚本会从上游下载并校验源文件。

```sh
test -x "$CLI" &&
  media="$(bash scripts/build-media-mac.sh base)" &&
  test ! -e "$(dirname "$CLI")/PodcastMedia" &&
  ln -s "$media" "$(dirname "$CLI")/PodcastMedia"
```

确认 `CLI` 同目录的 `PodcastMedia` 包含基础 ffmpeg、ffprobe。测试使用独立临时 HOME，禁用 gh 和系统媒体工具回落，不读取已有工程或语音配置。

```sh
python3 -B scripts/native-speech/test/first_install.py --cli "$CLI" --expect-no-source --vad-runtime "$NEW_RUNTIME"
```

无源模式禁用联网。可选的 `--vad-runtime` 只检查第一步构建的语音检测程序，不将其安装到软件中。此次 4.524 秒合成语音检出 1 段，等长静音 0 段，重复输入同样检出 1 段。与前文独立测试使用的 7.361 秒样本不同。

无源验收脚本应报告 `BLOCKED`，随后另建工程用合成时的已知时间戳验证文字剪辑。此模式正常结束只表示阻断和有稿剪辑符合预期，**不表示转写成功**。

取得授权并准备好兼容的公开签名源后，再运行：

```sh
python3 -B scripts/native-speech/test/first_install.py --cli "$CLI" --approved-source "$SOURCE"
```

`SOURCE` 为已审核的匿名 HTTPS 组件根地址或完整离线签名目录；不传账号或令牌。仅在线安装阶段允许联网。该模式必须安装五项组件，实际完成转写、字级对齐和补标点，再从识别稿删除指定句、导出并撤销，核对恢复后的文字、导出摘要和原始音频。不会改用预置稿。两种架构都需要独立通过。
