# 构建和更新渠道

普通构建不需要 GitHub 凭据、签名私钥或已有 Release。无论源码从哪里检出，普通构建和 PR 都不查更新，也不会拿 Git 远端或运行时环境变量推断发布地址。已有安装不会随源码换仓而改道。

本地可用 `pnpm run build` 构建前端、`cargo build --locked --manifest-path src-tauri/Cargo.toml --bins` 构建桌面程序和 CLI。旧的本地 `release:mac`、`release:publish` 是独立的签名、分发工具，不是普通构建，也不会自动绑定 GitHub 更新仓。不要用它们替代下述正式发布流程。

## Apple Silicon 正式发布

现有流程面向 GitHub.com 上以 `main` 为默认分支的个人独立仓库，由仓库所有者手动授权签名。Fork、组织成员代发和 PR 不走此流程。

1. 在仓库 **Actions → Variables** 设置渠道。公开仓设 `HATECUT_RELEASE_CHANNEL=public`，并在 `HATECUT_UPDATER_PUBLIC_KEY` 填入该渠道的 Tauri 更新公钥（单行 .pub 内容）。原私有仓下次发版前须设 `HATECUT_RELEASE_CHANNEL=internal`，沿用原内置公钥和签名环境，不换密钥。缺少渠道、仓库可见性不符或缺少公开版公钥都会在打包前失败。
2. 将对应的签名私钥仅放在受保护的 `release-signing` 环境密钥 `TAURI_SIGNING_PRIVATE_KEY` 中，限制为经审核的发布标签并设置审批。当前签名步骤使用空口令。不同发行方应使用独立密钥，不要将原私有版密钥复制到新仓库。
3. 核对项目版本及 `scripts/release-notes.json`，在审定的 main 最新提交上推送同版本的轻量标签 `vX.Y.Z`。[构建流程](../.github/workflows/arm64.yml)仅需读取权限，从 Actions 的 `GITHUB_REPOSITORY` 确定当前仓库。桌面版与 CLI 查询该仓的 Releases，并从该仓下载对应架构的更新。
4. 在[签名流程](../.github/workflows/arm64-signing.yml)填写构建运行 ID。从 main 运行默认只演练，不创建 Release。正式发布时选择同一标签，勾选 `publish`，填入已审核的完整提交 SHA。流程比对仓库名及 ID、渠道、公钥摘要、提交、制品和应用内地址；仅发布任务需要 `contents: write`，先建草稿，核对附件后再公开发布。

更新附件 `podcast-update-X.Y.Z-arm64.zip` 内含应用归档和版本签名。客户端按仓库、架构和版本选择附件，安装前验签。更新签名不等同于 Apple 开发者签名或公证。

## 组件与兼容选项

- 模型源与应用更新相互独立。若需内置下载地址，另设仓库变量 `HATECUT_COMPONENT_REPOSITORY=owner/repo`，仅指向已经审核、提供兼容签名清单和附件的组件仓。要保留原私有版的在线安装能力，也须显式填写原组件仓。当前 Apple 芯片版和字级对齐包使用 `v0.1.8-beta.1`，Intel 版其余组件使用 `v0.1.9-beta.1`。部分权重仍由[固定上游](third-party-components.md)提供。应用发布流程不会复制或上传模型。
- 不设组件仓时已安装的模型仍可用。可在「模型与组件」的高级选项指定源，或用 [CLI](cli.md) 指向可信的签名目录或 HTTPS 组件源。
- 只有内部版可以在匿名读取内置仓受限时复用 gh 登录。原 OSS 兼容通道仅内部版可选，需构建时设置仓库变量 `HATECUT_OSS_BUCKET`，运行时再指定 `PODCAST_UPDATE_SOURCE=oss`。
