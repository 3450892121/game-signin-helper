# 参与贡献

先说清楚：**本项目的核心功能依赖对游戏社区接口的非公开调用，本身处在灰色地带。**
合并任何改动前，我们更看重「不把风险放大、不泄露凭据、不破坏用户已有配置」，其次才是功能多少。有想法建议先开 issue 讨论。

## 开发环境

- **Windows 10/11 x64**（本工具专注 Windows；DPAPI、`schtasks`、注册表、WebView2 均为 Windows 专属能力）
- **Rust 稳定版工具链（MSVC）** + Visual Studio C++ Build Tools（桌面 C++ 组件）
- **Microsoft Edge WebView2 Runtime**（Win10/11 默认自带）
- **Node.js**（可选，仅用于 `node --check` 校验前端 JS 语法）

```powershell
cd rust-app\src-tauri
cargo test
cargo build --release
```

前端源码在 `rust-app/ui/`，为纯原生 HTML/CSS/JS，无前端构建工具链。

## 代码约定

- **后端（Rust + Tauri v2）**：
  - 界面与日志文案一律中文大白话，标识符用英文；
  - 所有单元测试必须使用临时目录隔离（`tempfile` / `--data-dir=`），严禁触碰真实 `%APPDATA%\签到助手` 或真实注册表/计划任务；
  - 凭据与通知密钥统一走 `dpapi.rs`（Windows 原生 DPAPI，兼容读取旧版 Electron `v10` 密文），写盘统一走原子 `.tmp` 替换；
  - 所有日志与界面输出文本均须经过 `redact.rs` 脱敏，网页登录提取的 Cookie 仅留在 Rust 后端；
  - 外部网页登录窗口绝不授予任何 Tauri IPC 能力（`capabilities/default.json` 仅匹配 `main*` 且 `ipc.rs` 独立校验调用方窗口标签）。
- **前端（`rust-app/ui/`）**：
  - 所有后端调用必须经 `bridge.js` 白名单 `window.app.invoke` / `window.app.on`，与 `src/ipc.rs` 保持一致；
  - 通知密钥输入采用掩码保护（未改动传 `null` 保留原值，主动清空传 `""`）；
  - 时间输入仅在失焦或按回车时提交，避免输入中途重绘失焦。

## 验证命令

改完代码提交前必须全部通过：

```powershell
# 1. Rust 格式化、严格 Clippy 与全部单元测试
cd rust-app\src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test

# 2. 正式版单文件编译
cargo build --release

# 3. 前端语法检查（仓库根目录执行）
node --check rust-app/ui/bridge.js
node --check rust-app/ui/app.js
```

## 提交与版本

- 提交说明带类型前缀：`fix:`（修 bug）/ `feat:`（加功能）/ `docs:`（改文档）/ `chore:`（杂项维护），中文描述。
- 版本号以 `rust-app/src-tauri/Cargo.toml` 与 `tauri.conf.json` 为准，遵循语义化版本（`x.y.z`）。
- 达到可交付状态时更新 `CHANGELOG.md`、打 Git 标签（`vX.Y.Z`）并在 Release 附上单文件 `.exe` 与 `SHA256SUMS.txt`。

## 不要提的东西

- 绕过或自动破解验证码 / 人机校验（极验等）的代码。
- 任何形式的多用户凭据集中托管或代签服务。
- 将用户凭据发往任何第三方服务器的功能。
