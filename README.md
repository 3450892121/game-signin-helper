# 游戏社区签到助手（game-signin-helper）

Windows x64 **单文件绿色版（免安装）** 桌面应用：**每天自动帮你完成游戏社区签到领奖励**，内置鸣潮（库街区）、崩铁（米游社）、异环（塔吉多）三个社区，并可把当天结果汇总成一条日报发到你的 QQ。

技术栈：**Rust + Tauri v2（系统自带 WebView2）** + 原生 HTML/CSS/JS 中文界面。单文件仅约 **6.4 MB**，托盘后台常驻时自动销毁界面进程，私有内存仅约 **5～11 MB**。

---

## ⚠️ 先读这段（使用风险与免责声明）

- 本项目的签到能力依赖各社区 App / 网页的**非公开接口**（协议实现参考了若干同类开源项目，见[致谢](#致谢)）。自动签到**很可能违反**库洛（库街区）、米哈游（米游社）、塔吉多等服务的用户协议，导致**账号被警告、封禁或奖励回收**。
- 使用本项目产生的一切后果由使用者自行承担；权利方若要求移除相关接口实现，请开 issue 联系，我们会配合下架。
- 账号凭据（token / Cookie / 手机号）保存在你自己的电脑上，使用 **Windows 原生 DPAPI** 加密落盘；登录与签到会将必要凭据发往对应社区接口；失败告警与 QQ 日报仅请求你自行配置的邮箱 SMTP 或 QQ 开放平台接口。细节见 [安全说明](SECURITY.md)。
- 请勿把该工具用于代他人签到、集中托管他人账号等场景。

---

## 核心特性

| 特性 | 说明 |
|---|---|
| **单文件超轻体积** | 仅约 **6.4 MB** 单个 `.exe`，无需解压一堆 dll/pak，双击直接运行（依赖 Win10/11 系统自带 WebView2） |
| **极致低内存后台** | 托盘模式下关闭窗口直接销毁 WebView2 进程释放内存，后台仅保留纯 Rust 引擎（约 5～11 MB 私有内存） |
| **内置三游戏多账号** | 内置鸣潮、崩铁、异环，开箱即用；同游戏支持多账号，同号重登自动原地更新凭据不产生重复项 |
| **防风控错峰定时** | 支持「全局时间 → 游戏时间 → 账号时间」三级覆盖；定时自动叠加 **15～120 秒** 随机延迟，自动多号之间随机停顿 **4～12 秒** |
| **常驻与兜底可选** | 支持开机自启（`--hidden` 无窗后台常驻）与 Windows 计划任务（到全局时间拉起补签） |
| **签到日历** | 按游戏查看整月日历与奖励，点击日期看账号历史明细，记录自动保留一年 |
| **极简通知体系** | 仅保留高频实用的 **邮箱（SMTP）失败即时提醒** 与 **QQ 机器人每日签到汇总日报** |
| **凭据安全脱敏** | Windows 原生 DPAPI 加密落盘，平滑兼容旧版 Electron `v10` 历史密文；日志与界面统一自动脱敏 |

### 各游戏登录方式（默认直出最简方式，备用折叠在底部）

| 游戏 | 社区 | 默认首选（免抓包） | 折叠备用方式 |
|---|---|---|---|
| **鸣潮** | 库街区 | 一键网页登录（窗口内过验证，自动提取绑定） | 手机短信验证码 / 粘贴 token |
| **崩铁** | 米游社 | 一键网页登录（自动提取含 HttpOnly `cookie_token_v2` 的 Cookie） | 粘贴 Cookie |
| **异环** | 塔吉多 | 手机短信验证码（同游戏自动持久化复用设备指纹） | 粘贴 token |

> 所有手动粘贴的 token / Cookie 在保存前都会先联网验真，无效或过期直接拒绝，不会破坏已有账号。若遇到官方人机验证（极验拼图等），本工具**不绕过**验证码，由用户本人完成验证。

---

## 下载与使用（普通用户看这里）

1. 前往 **[最新版下载（Releases）](https://github.com/3450892121/game-signin-helper/releases/latest)** 下载单文件程序 `game-signin-helper-v3.0.0-win-x64.exe`（约 6.4 MB），版本变更见 [更新日志](CHANGELOG.md)。发布页同时提供 `SHA256SUMS.txt` 校验值。
2. 放到任意方便的位置（无需解压、无需安装），双击运行即可。
   - 程序未做商业代码签名，Windows SmartScreen 首次可能弹出安全提示，请先核对来源与 SHA-256 校验值，再点「更多信息」→「仍要运行」。
3. 首次使用可按 [使用教程-小白版.md](使用教程-小白版.md) 或速览版 [使用说明.txt](使用说明.txt) 快速绑定账号、设置错峰时间与通知。

用户数据统一保存在 `%APPDATA%\签到助手`，升级替换 `.exe` 时历史签到日历、设置和账号不会丢失（从 v2.x Electron 版升级也可平滑兼容读取旧凭据与历史日历）。

---

## 从源码构建（开发者看这里）

环境要求：Windows 10/11 x64、Rust 稳定版工具链（MSVC）、Visual Studio C++ Build Tools、系统已安装 Microsoft Edge WebView2 Runtime（Win10/11 默认自带）。

```powershell
cd rust-app\src-tauri

# 运行全部单元测试（使用临时目录隔离，不触碰真实用户数据）
cargo test

# 代码规范与静态检查
cargo fmt --check
cargo clippy --all-targets -- -D warnings

# 构建正式版单文件 EXE（产物位于 target\release\game-signin-helper.exe）
cargo build --release
```

前端为纯静态 HTML/CSS/JS（零 Node 构建链），位于 `rust-app/ui/`，可直接用 `node --check` 校验语法：

```powershell
node --check rust-app/ui/bridge.js
node --check rust-app/ui/app.js
```

---

## 目录结构

```text
game-signin-helper/
├── README.md                 # 项目首页说明
├── CHANGELOG.md              # 版本更新日志
├── CONTRIBUTING.md           # 开发环境、测试命令与贡献约定
├── SECURITY.md               # 凭据加密、安全边界与漏洞上报
├── LICENSE                   # MIT 许可证
├── 使用教程-小白版.md         # 面向普通用户的分步教程
├── 使用说明.txt              # 快速上手纯文本说明
└── rust-app/
    ├── ui/                   # 前端界面（纯 HTML/CSS/JS + Tauri v2 白名单桥接）
    │   ├── index.html
    │   ├── bridge.js
    │   ├── app.js
    │   ├── style.css
    │   └── calendar.css
    └── src-tauri/            # Rust + Tauri v2 后端源码
        ├── Cargo.toml
        ├── tauri.conf.json
        ├── capabilities/
        ├── icons/
        └── src/
            ├── main.rs / lib.rs     # 入口、单实例、托盘、按需创建/销毁主窗口
            ├── ipc.rs               # 白名单 IPC 分发与同号安全覆盖
            ├── dpapi.rs             # Windows 原生 DPAPI + 旧版 Electron v10 兼容解密
            ├── storage.rs           # 设置/账号/设备指纹原子读写与掩码保护
            ├── logger.rs            # 运行日志轮转、一年保留与日历汇总
            ├── redact.rs            # 凭据统一脱敏
            ├── runner.rs            # 全局串行签到队列与多号防风控间隔
            ├── scheduler.rs         # 三级时间调度、补签与随机错峰抖动
            ├── notify.rs            # SMTP 邮箱失败即时告警
            ├── qqbot.rs             # QQ 机器人 6 位码绑定与每日汇总日报
            ├── weblogin.rs          # WebView2 网页登录窗口与 HttpOnly Cookie 提取
            ├── system.rs            # 开机自启（Run 键）与 Windows 计划任务（签到助手-*）
            └── games/               # 内置协议：kuro（鸣潮）/ mihoyo（崩铁）/ tajiduo（异环）
```

---

## 数据与安全

- 数据目录：`%APPDATA%\签到助手`（支持启动参数 `--data-dir=<路径>` 隔离测试，支持 `--hidden` 静默无窗启动）。
- 凭据与通知密钥使用 Windows 原生 DPAPI 加密落盘，仅当前 Windows 用户可解密；兼容读取旧版 Electron 密文，解密失败时保留原密文并标记提示，绝不静默丢失。
- 日志与界面输出经 `redact.rs` 统一脱敏，网页登录提取的 Cookie 仅留在 Rust 后端，不下发至主界面。
- Windows 计划任务仅操作 `签到助手-*` 前缀任务，不触碰其他系统任务。
- 详见 [SECURITY.md](SECURITY.md)。

## FAQ

| 问题 | 办法 |
|---|---|
| 双击 exe 弹 Windows 安全提示 | 程序未购买商业代码签名；请核对本仓库 Releases 页的 SHA-256，确认无误后点「更多信息 → 仍要运行」 |
| 关窗口后软件去哪了？ | 默认会隐藏到右下角系统托盘并自动销毁界面释放内存；单击托盘图标或再次双击 exe 即可秒开界面 |
| 提示「需要人机验证」 | 鸣潮直接用默认的「一键网页登录」在窗口内完成拼图即可；短信登录遇极验可改用官方 App 发码后回填 |
| 账号过期重登会多出重复项吗？ | 不会。同游戏同账号重登会自动原地覆盖更新凭据，保留原开关和签到时间 |
| 为什么异环 3 个号不要设同一分钟？ | 同社区多账号建议在各账号时间里错开 10 分钟左右；定时执行时软件还会自动加 15～120 秒随机抖动防风控 |
| QQ 日报收不到 | 请确认没有在 QQ 机器人资料卡里关闭「主动消息」推送（否则报 `40054013`），且到达日报时间时电脑开机运行 |

## 致谢

接口协议实现参考了下列开源项目（特此署名）：
Womsxd/MihoyoBBSTools、Loping151/TGDSign、Loping151/XutheringWavesUID、Candy-QAQ/NTE-Auto-Sign、SkyBlue997/tjd-daily、Kuro-API-Collection。

### 素材

- 应用图标 `rust-app/src-tauri/icons/icon.ico`（及派生 PNG）为本项目作者自制原创素材，随本仓库一并按 MIT 授权。

## 许可

本项目源码以 **MIT License** 授权，见 [LICENSE](LICENSE)。

**再次提醒**：MIT 授权只针对本仓库的代码，不代表你有权这样调用各社区的服务接口；使用本工具造成的账号与协议风险由使用者自担。
