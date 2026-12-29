# 码点助手（CodePoint）2.1

[English](README.md) | **简体中文**

Windows 10 / 11 x64 原生桌面应用，当前版本 **2.1.7**，源码位于 [`CodePointRust`](CodePointRust)（独立 Rust 项目；`rust-app` 为拆分前的历史源码）。
桌面端使用 Rust、Win32 和 WinHTTP，**不需要 Python**。
1.x（Python + tkinter）已归档，见 [README-1x.md](README-1x.md)。

> 在**指定的编程软件**里，把中文输入法打出来的**全角标点自动换成英文半角标点**；顺带提供代码片段 Tab 补全、截图标注与识字、划词翻译和剪贴板历史。

写给谁用：用中文输入法写代码的人 —— PLC / ST（IEC 61131-3）、C、Python、Shell 都算。
中文标点模式下 `;` 会变成 `；`、`,` 会变成 `，`，每次都要切输入法很烦。这个工具把你指定的程序"接管"掉：只要在里面打字，标点永远落在半角。

---

## 1. 功能

| 功能 | 说明 |
|---|---|
| **标点自动转半角** | 中文标点 `，。；？！：""''（）【】《》` → `,.?!:;""''()[]<>`，只在适用程序中生效 |
| **快捷输入 / Tab 补全** | 默认启用 `///` 注释头和 `{if` 仿真条件模板，输入触发词后按 <kbd>Tab</kbd> 补全 |
| **剪贴板净化** | 从别处复制来的中文标点，粘贴时换成半角（默认关，可在常规设置里打开） |
| **剪贴板历史** | 默认按 <kbd>Alt+V</kbd> 打开，窗口常开时自动更新。选中文本后按 <kbd>F2</kbd> 切换「转半角」预览，双击或回车粘贴，随后恢复原剪贴板。从设置页打开时回车复制 |
| **截图与标注** | 拖动框选、Ctrl+A 截全屏；双层工具栏、颜色与线宽、文字字号、移动工具、<kbd>Ctrl+Z</kbd> 撤销、多张钉图同时置顶 |
| **截图识字** | 框选后点「识字翻译」逐行贴图，再点一次撤销。点「文本翻译」或按 <kbd>Ctrl+T</kbd> 打开文本窗口，复用当前选区的识字原文，支持编辑、复制和贴回截图 |
| **划词翻译** | 选中文字后按热键显示原文和译文，可勾选多个引擎并行请求、独立标签页查看 |
| **AI 补全（可选）** | 选中了就改写，没选中就预测；与快捷补全共用光标旁浮窗，Tab 插入 / Esc 放弃，支持流式返回 |
| **托盘 + 全局热键** | 一键暂停 / 恢复；关窗口只收进托盘；热键被占用时会在常规设置里显示，释放后自动重试 |
| **开机自启** | 写当前用户的注册表 Run 键，不需要管理员权限 |
| **配置导入 / 导出** | 一整套规则存成 `.json` 带走；导入前先预览规则数量，导出文件不含服务密钥 |

**预览窗可调外观**：背景色、文字色、不透明度、字号、行数、宽度、插入方式（直接粘贴 / 模拟按键）都能在设置里改。

---

## 2. 快速开始

### 2.1 下载与安装

[GitHub Releases](https://github.com/xiaoenLE/codepoint/releases) · [Gitea Releases](http://124.221.183.24:3000/xiaoen/codepoint/releases)

- **安装版**：双击 `CodePoint-<版本>-Setup-x64.exe`，装完从开始菜单打开。
- **便携版**：双击 `CodePoint-<版本>-Portable-x64.exe`，单文件直接运行。

运行时使用 Win32 / WinHTTP / Windows OCR，无外部运行库依赖。选 Windows OCR 时需系统已安装对应语言的 OCR 功能；选 RapidOCR 或 OCR.Space 时由程序内置/云端处理。

### 截图快捷键与升级

新配置默认用 Ctrl+Shift+A 截图，Alt+V 打开剪贴板历史，Ctrl+Shift+D 划词翻译，Ctrl+Alt+M 暂停或恢复。默认只选用微软 Edge 翻译。升级保留原设置。

下表中的 Shift+F1、F3、Shift+F3、F4、Shift+F4 默认不注册。如需使用，在「常规设置」打开「启用快存、贴图与识字热键」。截图内的工具栏和快捷键始终可用。

| 操作 | 默认键 |
| --- | --- |
| 保存鼠标所在屏幕 | Shift+F1，在「截图与翻译」填写已有的保存目录后直接保存 PNG，留空时弹出保存框 |
| 将剪贴板图片或文字钉到桌面，显示或隐藏全部钉图 | F3，Shift+F3 |
| 框选识字后编辑原文，框选识字后直接复制 | F4，Shift+F4 |
| 截图时恢复上次选区，未框选时复制光标处色值 | R，C |
| 框选后复制文字，打开文本翻译，钉图 | Ctrl+O，Ctrl+T，Ctrl+P 或鼠标中键 |
| 框选后开始长截图 | Ctrl+L，鼠标移入选区后缓慢向下滚动 |

使用 Shift+F4 框选，或截图后点击「识别并复制文字」（Ctrl+O），识别成功会静默复制全文并保留截图。直接在图片上拖选文字，松开鼠标即复制，可跨行或反向选择。双击复制整行，Ctrl+A 全选文字，Ctrl+C 再次复制，Esc 退出划词。按 Enter 仍可复制图片。文字位置按识别行和字宽估算，未返回坐标时仍可复制全文。

长截图按画面重叠部分拼接。若预览提示未对齐，请往回滚一点。最好避开动画及大面积重复内容。支持暂停、保存、复制、钉图和识字。点击「复制文字」后可在长图上滚动划词，右键或按 Esc 返回暂停的长截图面板。上限为 3 万像素高或 2400 万像素。超过 3000 像素高的本地图像按段识字。

完整版在全新配置中默认选择 RapidOCR。轻量版文件名带 `-Lite`，不内置 RapidOCR 模型，可使用系统 Windows OCR。选择 OCR.Space 会上传选区，使用在线翻译会发送待翻译文字。

启动时默认静默检查更新，已有配置保留原选择。发现新版时只在左侧「程序列表」旁显示「有新版」。点击标记并确认后才会下载安装。可在「常规设置」关闭静默检查，或在「使用帮助」手动检查更新。手动点击立即显示连接状态和耗时。GitHub 直连失败会尝试 gh-proxy.com，附件下载还可回退到 ghproxy.net。镜像只收到公开的版本查询或下载请求。镜像可能延迟同步，检查结果会标注来源。

同意后下载对应版本，校验 SHA-256 和文件版本，安装后重启。下载期间可以关闭窗口取消。无法直连获取官方摘要时，要求发布者签名清单验证成功。安装前请保存工作。需要 Windows PowerShell 和可写的程序目录。便携版保留原路径和文件名，实际版本以「使用帮助」为准。2.0.x 需手动升级一次。

### 2.2 从 1.x 升级

1. 先从 **1.x 托盘菜单退出**（两个版本同时运行时，同一组全局快捷键只能由一个程序注册）。
2. 启动 2.0，它会自动读取当前用户 1.x 的 `%APPDATA%\CodePoint\settings.json`，继承已有快捷键、规则和 DPAPI 加密的服务密钥。
3. 2.0 的配置保存在 `%APPDATA%\CodePointRust\settings.json`；可在常规设置中查看和修改快捷键。

### 受限程序中的复制

在「适用程序」点击目标行的编辑图标，勾选「仅复制（不模拟按键）」。只对该程序生效，其他程序继续使用原有设置。

- 允许快捷键和剪贴板时，整词补全和 AI 补全仍可预览。按 Tab 会复制结果，保留原文和触发词。选中需替换的文字，再用目标程序的粘贴命令完成替换。
- 剪贴板历史改为复制，Ctrl+V 交给目标程序。自动标点替换和单字符触发暂停。可在剪贴板历史里用 F2 转换半角后复制。
- 若无法使用键盘监听，打开「快捷输入」点击规则旁的复制图标，作者和时间等变量会自动展开。若工作环境也限制剪贴板，请联系管理员确认允许的输入方式。

### 2.3 最短上手路径

1. 打开**程序列表**页 → 点 **+ 添加程序** → 从"正在运行的程序"里挑一个，或切到目标软件再点「加入当前程序」。
2. 回目标软件正常打字，中文标点自动变半角。
3. 输入 `///` 或 `{if`，看到提示后按 <kbd>Tab</kbd>。也可在「快捷输入」中启用其他预置规则。
4. 按 <kbd>Ctrl+Alt+M</kbd> 暂停或恢复，也可以使用托盘菜单或主窗口的总开关。

**「使用帮助」页有运行诊断**：功能不对时先看它，会摊开运行状态、钩子状态和"没转换的原因"计数。

### 2.4 命令行参数

```powershell
.\CodePoint-2.1.7-Portable-x64.exe --minimized          # 启动后直接收进托盘
.\CodePoint-2.1.7-Portable-x64.exe --autostart          # 开机自启（按配置决定是否隐藏）
.\CodePoint-2.1.7-Portable-x64.exe --config D:\cfg      # 指定配置目录
.\CodePoint-2.1.7-Portable-x64.exe --selftest           # 不挂钩子、不开界面，自检退出码 0 为通过
.\CodePoint-2.1.7-Portable-x64.exe --preview            # 仅预览界面（不注册钩子/热键）
```

---

## 3. 配置

| 场景 | 配置文件路径 |
|---|---|
| 默认（安装版 / 便携版） | `%APPDATA%\CodePointRust\settings.json` |
| 便携模式（exe 旁放 `portable.flag`） | exe 所在目录 `data\settings-rust.json` |
| 指定 `--config <目录>` | 该目录下的 `settings.json` |

- 服务密钥（百度、微软 Azure、AI、OCR.Space）用当前 Windows 账户的 **DPAPI 加密**保存，不写明文。
- 「导入配置 / 导出配置」可整套带走规则；导出 JSON 不含密钥。
- 界面导航：**程序列表、常规设置、截图与翻译、标点符号、快捷输入、适用程序、AI 补全、使用帮助**。

### 截图识字

在「截图与翻译」→「截图识别引擎」中选：

| 引擎 | 特点 |
|---|---|
| **Windows OCR** | 轻量版默认项，使用系统已装 OCR 语言包，离线识别 |
| **RapidOCR（离线）** | 完整版内置 PP-OCRv6 Tiny。首次使用时解包到 `%LOCALAPPDATA%\CodePointRust\ocr`，模型按需加载，空闲时按所选模式释放 |
| **OCR.Space（云端）** | 填自己的 API Key 后点击云端识字会**上传所框选的截图**，Engine 2 自动识别语言；免费接口图片上限 1 MB，程序会按需缩小；涉密截图勿用 |

在「截图与翻译」中选择 **RapidOCR（离线）** 后，可调整「模型内存」。设置自动保存。升级保留原识别引擎，未设置内存策略时默认使用智能模式。

| 模式 | 识别结束后多久释放 |
| --- | --- |
| 智能模式（默认） | 首次等待 5 秒。期间再次识别，之后每次完成重新计时 15 秒 |
| 节省内存 | 每次完成立即释放 |
| 性能优先 | 每次完成重新计时 30 秒 |

长截图的各段共享一次模型加载。系统物理内存使用率达到 90% 或可用物理内存不超过 512 MiB 时，三种模式都会提前释放空闲模型。切换识别引擎、暂停助手或退出程序也会释放模型。轻量版不内置 RapidOCR，不显示此选项。

### 翻译引擎

「截图与翻译」可勾选多个引擎并行对比，各引擎结果在独立标签页查看：

- AI 翻译、百度翻译 API、MyMemory（免费）、微软 Edge（免费）、火山网页版、Lara 网页版、有道网页词典
- 目标语言：自动识别、简中、英语、日语、韩语、德语、法语、西班牙语、俄语、土耳其语

网页翻译服务的可用性和免费额度由各服务决定。

### AI 补全

预设了 llama.cpp（本机）、Ollama（本机）、CodeGeeX（智谱）、DeepSeek 和「自定义 OpenAI 兼容」，共用一套 OpenAI 兼容协议；云端服务会把提示词发出去，全程离线请用本机模型。补全预览与快捷输入共用外观与插入方式设置。

---

## 4. 构建与测试

需 **Rust x64 MSVC 工具链**、Visual Studio C++ 构建工具和 Windows SDK；构建安装包另需 **Inno Setup 6**。执行：

```powershell
.\CodePointRust\tools\build_rust.ps1                       # 便携版 + 安装包
.\CodePointRust\tools\build_rust.ps1 -PortableOnly         # 只构建单文件便携版
.\CodePointRust\tools\build_rust.ps1 -BuildRoot D:\Build   # 指定工具链与缓存目录
```

脚本默认使用 `D:\CodePointBuild` 作为 Rust 工具链、依赖缓存和构建目录；首次打包会下载并校验 RapidOCRLite 组件。`CodePointRust` 独立项目的版本号在 `CodePointRust/Cargo.toml`，发布新版时同步 `codepoint/__init__.py` 与 `build/version_info.txt`（见 [AGENTS.md](AGENTS.md)）。

产物输出到 `CodePointRust\dist\`：
- `CodePoint-<版本>-Portable-x64.exe`
- `CodePoint-<版本>-Setup-x64.exe`

测试与自检：

```powershell
cargo test --release --locked --manifest-path CodePointRust/Cargo.toml
.\CodePoint-<版本>-Portable-x64.exe --selftest
```

可执行文件的 `--selftest` 验证原生窗口装配；Rust 截图测试用内置生成图像检查裁剪像素、PNG 编码和本机 OCR。

版本变更明细见 [CodePointRust/README.md](CodePointRust/README.md)。

---

## 5. 目录结构

```
codepoint/
├── CodePointRust/              ★ 2.0 全 Rust 版（主线，独立项目）
│   ├── Cargo.toml / Cargo.lock Rust 依赖与版本（当前 2.1.7）
│   ├── build.rs                Windows 资源（图标 / 版本信息）
│   ├── README.md               2.0 构建与使用、各版本变更记录
│   ├── defaults.json           默认配置
│   ├── build/
│   │   ├── CodePointRust.iss   2.0 Inno Setup 安装包脚本
│   │   └── icon.ico            应用图标
│   ├── tools/
│   │   ├── build_rust.ps1      2.0 一键构建便携版与安装包
│   │   └── prepare_rapidocr.ps1  准备 RapidOCRLite 与 PP-OCRv6 tiny 模型
│   └── src/
│       ├── main.rs             入口、窗口消息循环、托盘、热键与事件分发
│       ├── dashboard.rs        工作台与各设置页 UI
│       ├── input.rs            全局键盘钩子、热键解析、按键注入、输入法状态
│       ├── surface.rs          原生绘图与界面渲染
│       ├── forms.rs            表单与对话框控件
│       ├── screenshot.rs       框选、裁剪、标注、钉图与 OCR 调度
│       ├── clipboard.rs        剪贴板历史、读写与回贴
│       ├── completion_card.rs  光标旁补全浮窗
│       ├── translate.rs / translate/web.rs  翻译引擎与网页接口
│       ├── ocr_space.rs        OCR.Space 云端识别
│       ├── rapidocr.rs         RapidOCRLite 原生离线识别
│       ├── panel.rs            翻译面板（原 native/translation.rs 内联）
│       ├── config.rs           配置读写、1.x 迁移、DPAPI 密钥、导入导出
│       └── win.rs              Win32 辅助封装
├── rust-app/                   拆分前的 2.0 Rust 源码副本（历史保留）
├── native/                     原生翻译桥接模块（1.x 兼容用）
├── tools/                      1.x 测试与界面预览工具
├── build/
│   ├── CodePointRust.iss       2.0 安装包脚本（根目录旧位置）
│   └── version_info.txt        Windows 文件版本信息
├── codepoint/ / main.py / run.bat / requirements.txt / tests/
│                               ★ 1.x Python 版源码（归档，见 README-1x.md）
├── README.md                   本文件（2.0 主线说明）
├── README-1x.md                1.x Python 版原始 README 归档
├── CodePoint-维护手册.md        1.x 详细维护手册
├── AGENTS.md                   打包与版本号同步约定
└── dist/                       构建输出（不进 git）
```

---

## 6. 文档索引

- **2.0 快速上手与功能**：本文件 [README.zh-CN.md](README.zh-CN.md)
- **2.0 构建、配置与版本变更**：[CodePointRust/README.md](CodePointRust/README.md)
- **1.x Python 版说明**：[README-1x.md](README-1x.md)
- **1.x 详细维护手册**：`CodePoint-维护手册.md`（当前仓库未收录）
- **打包与版本号约定**：[AGENTS.md](AGENTS.md)
