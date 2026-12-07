# dsh-launcher-rs

使用 **Rust + Tauri 2 + WebView2** 全面重构的 **DeepSeek Harness (`dsh`)** 多版本与多实例桌面启动器。

相比早期 PowerShell/WPF 版本，Rust 重构版实现：
- **纯原生单进程**：编译为独立 `dsh-launcher-rs.exe`，零 PowerShell 后台进程，自带 APP 图标与低内存占用。
- **零前端打包依赖**：`ui/` 采用原生 ES Modules + 现代 CSS，仅需 `cargo build --release` 即可一键构建全部前后端资源。
- **独立数据与程序目录存储**：支持通过安装器自选程序目录与数据/版本目录，默认将数据与下载的 `dsh` 版本直接存放在程序目录下以节省 C 盘空间（同时支持在「环境设置」随时切换版本目录），与旧版启动器数据完全隔离。
- **默认用户根目录工作区**：新建和导入实例的默认工作目录均为当前用户根目录 `~`（`%USERPROFILE%`）。

## 完整功能特性

1. **多实例全生命周期管理**
   - 一键启动 / 停止 / 打开网页 / 双击快启，支持 `dsh` npm 版本实例与本地 `deepseek-harness` 源码仓实例。
   - 实时流式输出 stdout/stderr 日志，自动探测端口监听并提取带 `?token=` 的 Web URL 打开浏览器。
   - 端口冲突检测与同版本遗留进程自动清理；同 `DSH_HOME` 并发启动预警。
   - 四种配置模式：`桌面模型与工作区（插件独立·推荐）`、`独立配置`、`共享工作区`、`完整桌面端配置`。
   - 桌面模型配置仅首次导入（`.models-seeded` 保护），实例内对模型的修改和删除重启后永久保留；需要时可右键手动「从桌面端同步模型配置…」。
   - 安全删除机制：所有目录删除（实例、版本、`.trash` 后台清理）均采用 Win32 长路径处理且**绝不递归删除 NTFS Junction**，保护桌面端 `~/.dsh` 与共享工作区数据。
2. **插件与官方特性迁移**
   - 同时发现外部 npm 插件（`dependencies`）和已开启的 DSH 官方内置插件 / 实验性特性（`dsh.profile.bundles`），支持将桌面端 `~/.dsh` 作为迁移源。
   - 自动校验目标版本支持的官方内置插件，不支持项自动置灰禁用。
   - 仅同步官方内置插件时秒级直写完成；包含外部插件时后台调用目标版本 `dsh plugin --profile web add` 并同步启用。
   - 可选合并 `cordis.patch.yml` 中的非模型自定义插件配置。
3. **版本管理**
   - 在线拉取 `@deepseek-ai/dsh` 的 `latest` / `next` / `alpha` dist-tags 与历史版本。
   - 独立安装到 `versions\<version>\`，互不污染全局 npm。
   - 删除版本弹窗异步统计版本目录、关联 npm 实例与源码目录体积，瞬移 `.trash\` 后后台清理。
4. **Node.js 与 npm 下载源环境管理**
   - 免起进程通过 Win32 PE VersionInfo 自动扫描 9 大 Node 来源（fnm、nvm、Volta、nvs、mise、Scoop、系统、PATH、自定义），支持全局默认与实例级单独指定。
   - 内置 4 个常用 npm 下载源与自定义 URL，支持 Tokio 并发全源测速，点击测速结果直接切换。
5. **现代双主题 UI 与交互**
   - 亮 / 暗双主题、滑动胶囊导航、微缩放按压反馈、运行状态脉冲呼吸点。
   - 现代毛玻璃自定义右键菜单（支持二级子菜单）与统一圆角模态弹窗框架。
   - 可拖动调高、可折叠的底部实时运行日志面板。
   - 退出前自动检测运行中实例，支持「停止并退出 / 保留后台退出 / 取消」。

## 安装与更新

- 从 [GitHub Releases](https://github.com/ZhouJunquanaaa/dsh-launcher-rs/releases) 下载 `dsh-launcher-rs-setup-<version>.exe`（安装时可自选安装目录及数据/版本目录，默认安装至 D 盘不占 C 盘）或免安装绿色包 `dsh-launcher-rs-portable-<version>.zip`。
- 启动器内置自动更新检查与热更新，直接对接本仓库 (`ZhouJunquanaaa/dsh-launcher-rs`) Releases。

## 开发与构建

### 前置要求
- Rust 工具链（`stable-x86_64-pc-windows-msvc`）
- Windows 10/11（系统内置 Edge WebView2 Runtime）

### 常用命令
```powershell
# 开发运行
cargo run

# 编译发布版单文件（产物位于 target\release\dsh-launcher-rs.exe）
cargo build --release

# 单元测试
cargo test

# 一键构建 Release、Inno Setup 安装包（支持自选目录）与热更新/便携包
pwsh -NoProfile -ExecutionPolicy Bypass -File .\installer\build.ps1 -Portable

# 无 GUI 冒烟测试（验证路径、默认工作目录 ~、Node 扫描、版本与实例解析）
.\target\release\dsh-launcher-rs.exe --smoke-test
```
