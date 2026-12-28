# CodePoint 镜像与自动更新

适用于 CodePoint 2.1.3 的 Windows x64 安装版和便携版，覆盖完整版与轻量版。2.0.x 用户需要先手动升级到支持自动安装的版本。

**GitHub 无法直连时也能更新，但要同时满足两个条件。** 客户端能通过版本镜像查询到新版，且能从可用镜像下载匹配的安装文件和有效的签名清单。仅能下载 EXE 时，客户端无法确认文件来源，会停止安装。

## 用户如何更新

1. 点击左侧「程序列表」旁的「有新版」查看更新确认窗口。也可在「使用帮助」点击「检查更新」，立即查看连接来源、进度和耗时。重复点击会显示同一个任务。
2. 发现新版后，先保存工作。重启会关闭当前截图和钉图窗口。选择「是」后，程序自动下载、校验、安装并重新启动，无需打开浏览器。
3. 下载时可查看当前下载源和已接收的 MB 数。进度条表示任务仍在进行，不代表精确百分比。检查和下载期间可按 Esc 或关闭进度窗口取消。进入自检和安装阶段后，请等待程序完成。
4. 重启后在「使用帮助」核对版本号。便携版会保留原路径及文件名，因此文件名中可能仍有旧版本号。

新配置默认启用「常规设置」中的「启动时静默检查更新」，已有配置保留原选择。首次运行和开机启动都能在后台检查。只有发现未忽略的新版本时才会显示「有新版」，不会弹窗、打开主界面或自动安装。若不希望启动时联网查询版本，可以关闭此选项。

在确认窗口选择「否」会忽略该版本，仍可通过手动检查重新选择。选择「取消」保留新版标记。

## 客户端如何选择镜像

来源列表固定在 [update.rs](CodePointRust/src/update.rs) 的 `SOURCES` 中。客户端按顺序尝试，不会从网上搜集新域名或按测速结果排序。

| 用途 | 首选 | 失败后 |
| --- | --- | --- |
| 查询最新版本 | GitHub 的 `releases.atom` | `gh-proxy.com`，仍失败则结束检查 |
| 读取官方 SHA-256 | 直连 GitHub 发布附件页 | 改用发布者签名清单 |
| 下载签名清单、安装包或便携包 | GitHub | 先试 `gh-proxy.com`，再试 `ghproxy.net` |

**如果查询版本时已经切到镜像，本次更新会跳过后续 GitHub 直连请求。** 两个镜像都用于下载，只有 `gh-proxy.com` 用于查版本。因此即使 `ghproxy.net` 能下载文件，也不能单独完成版本检查。镜像可能有缓存延迟。

### 地址如何拼接

镜像地址由镜像前缀加完整的 GitHub HTTPS 地址组成。以下用 `v2.1.0` 展示地址格式，不代表该版本已经发布。

~~~text
版本列表
https://github.com/xiaoenLE/codepoint/releases.atom
https://gh-proxy.com/https://github.com/xiaoenLE/codepoint/releases.atom

官方摘要页（仅直连）
https://github.com/xiaoenLE/codepoint/releases/expanded_assets/v2.1.0

签名清单（镜像示例）
https://gh-proxy.com/https://github.com/xiaoenLE/codepoint/releases/download/v2.1.0/CodePoint-2.1.0-update.json

完整版安装包（镜像示例）
https://ghproxy.net/https://github.com/xiaoenLE/codepoint/releases/download/v2.1.0/CodePoint-2.1.0-Setup-x64.exe
~~~

客户端从列表中筛选三段数字版本，按数字比较，取列表中最高版本。只有版本高于本机时才提示安装。`v2.1.0-rc1` 等带后缀的标签会被跳过。发布时统一使用小写 `v` 加三段版本号。

## 如何选包、校验和安装

完整版与轻量版由当前程序编译时是否内置 RapidOCR 决定。切换识字引擎不会改变更新版本。当前可执行文件名为 `CodePoint.exe` 且同目录存在 `unins000.exe` 时，按安装版更新。其他情况按便携版处理。

| 当前程序 | 2.1.0 对应文件名示例 |
| --- | --- |
| 完整版安装版 | `CodePoint-2.1.0-Setup-x64.exe` |
| 完整版便携版 | `CodePoint-2.1.0-Portable-x64.exe` |
| 轻量版安装版 | `CodePoint-2.1.0-Lite-Setup-x64.exe` |
| 轻量版便携版 | `CodePoint-2.1.0-Lite-Portable-x64.exe` |

1. **确定可信摘要。** 优先从直连 GitHub 的附件页读取对应文件的 SHA-256。读取失败或版本来自镜像时，下载 `CodePoint-<版本>-update.json`。客户端用内置公钥验证 ECDSA P-256 签名，再核对版本标签和完整文件名。镜像提供的版本信息本身不能授权执行文件。
2. **下载并校验。** 检查可执行文件的 `MZ` 文件头和 SHA-256。请求失败、文件截断或摘要不符时，尝试下一来源并重新下载。所有来源都失败时，保留当前程序。
3. **准备交接。** 在程序所在目录创建 `.codepoint-<进程号>-<时间戳>` 临时目录。Windows PowerShell 更新助手复核文件摘要和 Windows 文件版本。便携版还会先运行新文件的 `--selftest`。助手就绪后，主程序才退出。
4. **安装并重启。** 安装版先备份主程序，再由 Inno Setup 静默安装到原目录，安装完成后运行自检。便携版原位替换并保留备份，替换后再次校验。更新助手随后启动程序，保留自定义 `--config` 路径，原先以最小化或自启方式运行时以最小化方式重启。

安装或启动失败时，助手会尝试恢复旧的主程序并重启。**恢复范围限于主程序文件**，无法保证撤销安装器对其他文件或注册表的全部修改。如果自动恢复失败，请保留错误提示中列出的 `previous.exe` 备份。

## 发布者如何准备更新

在持有签名私钥的 Windows 账户下操作。先同步 [Cargo.toml](CodePointRust/Cargo.toml)、[Python 版本号](codepoint/__init__.py) 和 [Windows 版本信息](build/version_info.txt)。以下命令从仓库根目录执行。

~~~powershell
Set-Location .\CodePointRust
.\tools\build_release.ps1
cargo test --release --locked update::manifest:: -- --ignored
~~~

[构建脚本](CodePointRust/tools/build_release.ps1) 在本地生成四个 EXE 和一份签名清单。测试会对照清单检查四个文件，并验证篡改内容会被拒绝。这些命令不会上传文件。

发布前检查以下各项。

- [ ] GitHub Release 标签、四个文件的 Windows 版本和文件名中的版本一致。例如标签为 `v2.1.0`，文件名中的版本为 `2.1.0`。
- [ ] 同一 Release 包含上表四个 EXE 和 `CodePoint-2.1.0-update.json`，共五个附件。任何 EXE 重新构建后，都要重新签名并复测。
- [ ] 仅使用 [签名脚本](CodePointRust/tools/sign_updates.ps1) 生成的清单。签名覆盖 `payload` 解码后的原始字节，其中包含 `tag` 和按文件名索引的 `files` 摘要表。手工改写内容会导致验签失败。
- [ ] 在隔离环境中用旧版分别验证直连和镜像更新，确认最终版本、安装路径、配置及完整版或轻量版身份正确。

公钥位于 [build/update-public.txt](CodePointRust/build/update-public.txt)。私钥位于构建账户的 `%LOCALAPPDATA%\CodePointBuild\update-signing-key.dpapi`，受当前 Windows 用户保护。**不要把私钥提交到仓库或作为发布附件。** 换机时仅复制该文件可能无法解密。已有项目不要重新初始化密钥，否则旧客户端无法验证新密钥签发的清单。

## 常见故障

| 现象 | 排查方法 |
| --- | --- |
| 一直显示连接中 | 看来源和已用时间是否变化。版本查询的单次收发超时为 6 秒，解析域名、建立连接和切换来源会额外耗时。可关闭窗口取消，稍后手动重试。 |
| 浏览器能下载文件，程序查不到版本 | 分别检查上面的两个版本列表地址是否返回 Atom XML。下载链接可用不代表版本列表可用。 |
| 提示缺少官方摘要或有效签名清单 | 检查同一标签下是否有签名清单、所需文件名是否完全一致，以及签名公钥是否匹配。不要跳过验签。 |
| 下载到一半换源 | 网络中断、超时或校验失败都会触发换源。当前实现从头下载。清单上限为 32 KiB，程序附件上限为 96 MiB。 |
| 提示目录不可写或自检失败 | 检查程序目录写权限、可用空间和系统 Windows PowerShell 是否可用。若有其他实例占用文件，先保存工作并退出其他实例。 |
| 重启后文件名仍是旧版本 | 便携版保留原文件名。在「使用帮助」或文件属性中核对实际版本。 |

## 维护入口

| 源码 | 职责 |
| --- | --- |
| [main.rs](CodePointRust/src/main.rs) | 手动和自动检查、忽略版本、确认安装、处理后台结果 |
| [update.rs](CodePointRust/src/update.rs) | 版本解析、来源顺序、文件匹配、下载校验与进程交接 |
| [update/progress.rs](CodePointRust/src/update/progress.rs) | 弹窗、耗时、任务复用与取消 |
| [translate.rs](CodePointRust/src/translate.rs) | 共用 WinHTTP 请求、下载超时、大小限制和进度回调 |
| [update/manifest.rs](CodePointRust/src/update/manifest.rs) | 清单验签、标签与文件摘要匹配 |
| [apply_update.ps1](CodePointRust/src/apply_update.ps1) | 退出等待、自检、安装、替换、重启与失败恢复 |
