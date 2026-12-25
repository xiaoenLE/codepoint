# 码点助手 2.0 Rust 版

Windows 10 / 11 x64 原生桌面应用。运行时使用 Win32、WinHTTP 和 Windows OCR，可直接运行便携版。1.x 与 2.0 可以分开安装。两个版本同时运行时，同一组全局快捷键只能由一个程序注册。

## 构建

在项目根目录执行，需 Rust x64 MSVC 工具链、Visual Studio C++ 构建工具和 Windows SDK。安装包额外需要 Inno Setup 6。

```powershell
.\tools\build_rust.ps1
```

本机的 2.0 工具链、缓存和构建目录位于 D:\CodePointBuild。其他机器可传入 -BuildRoot 指定目录，并通过 PATH 使用已安装的 Cargo。-PortableOnly 只构建单文件便携版。安装包和便携版都输出到 dist，文件名包含版本号。

## 使用与配置

- 2.0.1 恢复了快捷键录制、规则与快捷输入的独立录入、运行中程序选择和开关即时生效。截图支持双层工具栏、颜色与线宽、文字字号以及 Ctrl+A 全屏。
- 默认从当前用户的 1.x 配置读取已有快捷键、规则和同账户 Windows 加密密钥。2.0 保存到 %APPDATA%\CodePointRust\settings.json。
- 在可执行文件旁放置 portable.flag，可将 2.0 的配置保存在旁边的 data\settings-rust.json。
- 需要切换到 2.0 时，先通过 1.x 托盘菜单退出。启动 2.0 后可在常规设置中查看和修改快捷键。
- 百度翻译、微软 Azure Translator、MyMemory、LibreTranslate 和 OpenAI 兼容 AI 翻译使用各自的服务。截图识字使用安装在 Windows 上的 OCR 语言包。
- 以 --minimized 启动可直接收进系统托盘。双击启动时会显示工作台。

## 检查

2.0.11 加入 OCR.Space 截图识别。在「截图与翻译」中选用 OCR.Space 后填写 API Key。点击云端识字时上传所框选的图片，使用 Engine 2 自动识别语言。免费接口的图片上限为 1 MB，程序会按需缩小图片。密钥在当前 Windows 账户下加密保存。

2.0.10 在「截图与翻译」中加入本地 RapidOCR。Windows OCR 继续作为默认项。RapidOCR 使用 RapidOCRLite 5.0.0a18 的原生 CPU 引擎和 PaddleOCR PP-OCRv6 tiny 检测、识别模型。首次使用时将组件解包到 %LOCALAPPDATA%\CodePointRust\ocr。每次识别完成后退出识别进程。安装包和单文件便携版均包含模型，截图在本机处理。

组件来源为 [RapidOCRLite SDK](https://github.com/RapidAI/RapidOCRLite/releases/tag/v5.0.0a18) 与 [RapidOCR 的 PP-OCRv6 tiny 模型](https://www.modelscope.cn/models/RapidAI/RapidOCR/tree/v3.10.0/onnx/PP-OCRv6)，按 Apache 2.0 许可分发。首次打包会下载并校验组件，后续使用 D:\CodePointBuild 中的缓存。

2.0.9 将译文按已启用的引擎纵向排列。原文和目标语言都可选择土耳其语。截图使用单行图标工具栏，绘制时可展开颜色和线宽。

2.0.8 的直接粘贴会恢复粘贴前的剪贴板，支持文本、图片和文件格式。备份失败时会提示，保留已输入的触发词。翻译可勾选多个引擎并行请求，各引擎的结果在独立标签页查看。

2.0.7 将快捷补全和 AI 补全放进同一个光标旁浮窗。两页都可进入「补全外观与插入」，设置颜色、透明度、大小和插入方式。默认直接粘贴，内容超出时显示滚动条。AI 触发时立即显示等待状态，支持流式的服务会在返回片段时更新。

网页翻译接入微软 Edge、火山、Lara 和有道网页词典。有道支持中英互译。网页服务的可用性和免费额度由各服务决定。

2.0.6 修复 MiMo 在光标后有文字时的 AI 补全。MiMo 使用对话接口提交光标前后的上下文，兼容原有的本地 FIM 服务。Esc 可退出预览、错误提示和正在等待的补全。

2.0.5 修复辅助键盘或远程软件发出的按键无法触发标点替换和快捷补全的问题。

2.0.4 将光标旁的预览精简为待插入的代码，可在快捷输入页调整提示不透明度（20%–100%，默认 94%）。恢复输入法状态不可读时的标点替换，并修复适用程序勾选和切页残留。

2.0.3 恢复光标旁的快捷输入预览。Tab 接受，Esc 取消。截图的「重选」会回到框选模式并清理旧标注、拖动状态及未完成的 OCR。


2.0.2 更新了程序选择、规则表、设置布局和截图遮罩。无法通过标准接口读取的划词会尝试前台程序的复制操作，并在可安全备份时保留原剪贴板。快捷输入沿用 1.x 的程序名与窗口标题匹配规则。被其他程序占用的热键会显示在常规设置里，释放后自动重试。


```powershell
cargo test --release --locked --manifest-path rust-app/Cargo.toml
```

可执行文件的 --selftest 验证原生窗口装配。截图测试用内置生成的图像检查裁剪像素、PNG 编码和本机 OCR。

