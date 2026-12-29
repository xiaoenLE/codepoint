# CodePoint 2.1.7 · 码点助手

**English** | [简体中文](README.zh-CN.md)

CodePoint converts Chinese punctuation to ASCII as you type in the Windows applications you choose. For example, if your Chinese input method produces `；` or `，` in an editor, CodePoint replaces it with `;` or `,`. You can keep the same input method while writing Structured Text (IEC 61131-3), C, Python, or shell scripts.

**Windows 10 / 11 x64** · [GitHub Releases](https://github.com/xiaoenLE/codepoint/releases) · [Rust source](CodePointRust) · [Version history](CodePointRust/README.md)

The 2.x desktop app uses Rust, Win32, and WinHTTP. It runs without Python. The [1.x Python and Tkinter guide](README-1x.md) is archived.

## Get started

1. Download `CodePoint-2.1.7-Setup-x64.exe` to install the app, or run `CodePoint-2.1.7-Portable-x64.exe` directly. Builds with `-Lite` in the filename omit the RapidOCR models.
2. Open **Program List** (程序列表), choose **Add program** (+ 添加程序), and select your running editor. Alternatively, switch to the editor and use **Add current program** (加入当前程序).
3. Type a full-width comma or semicolon in that editor and check the result. You can leave punctuation unchanged in other programs.
4. Type `///` for a comment header or `{if` for a simulation condition template. Press **Tab** to insert the suggested snippet. Enable more rules under **Quick Input** (快捷输入).
5. Press **Ctrl+Alt+M** to pause or resume CodePoint. Closing the main window sends it to the system tray.

If a rule fails to fire, open **Help** (使用帮助). The diagnostics show the current state, keyboard hook status, and counts of skipped conversions by reason. **General Settings** (常规设置) lists unavailable hotkeys. CodePoint retries them when they become available.

## Everyday shortcuts

These defaults apply to new configurations. Upgrades preserve existing settings.

| Shortcut | Action |
| --- | --- |
| Ctrl+Shift+A | Select a screenshot region. Press Ctrl+A before selecting to capture the full screen. |
| Alt+V | Open the live clipboard history. |
| Ctrl+Shift+D | Translate selected text and compare the original and translation. |
| Ctrl+Alt+M | Pause or resume the assistant. |
| Tab / Esc | Accept or dismiss a completion. |

### Punctuation, snippets, and clipboard history

- Configure conversions for punctuation such as `，。；？！：`, quotes, parentheses, and brackets. **Clipboard cleanup** also converts punctuation on paste when enabled in General Settings. It is off by default.
- In clipboard history, select an entry and press **F2** to preview converted punctuation. Double-click or press **Enter** to paste. CodePoint restores the previous clipboard afterward. When you open history from Settings, Enter copies the entry.
- Adjust the preview's background, text color, opacity, font size, line count, and width. Choose direct paste or simulated keystrokes for insertion.
- Start at sign-in uses the current user's Windows Run key and needs no administrator privileges.

### Copy-only mode

For programs that restrict simulated keystrokes, edit the program under **Applicable Programs** (适用程序) and enable **Copy only** (仅复制（不模拟按键）). The change applies only to that program.

When hotkeys and clipboard use are allowed, whole-word and AI completions still appear. **Tab** copies the result and leaves the original text and trigger in place. Select what you want to replace and use the application's paste command. Clipboard history also switches to copying. Automatic punctuation and single-character triggers pause. Use **F2** in history to convert punctuation before copying.

If keyboard monitoring is unavailable, click the copy icon next to a Quick Input rule to expand variables such as author and time. If clipboard use is also restricted, ask your administrator which input methods are permitted.

## Screenshots and text recognition

Drag to select a region. The annotation toolbar lets you change color, stroke width, and font size, move annotations, and undo with **Ctrl+Z**. You can pin several images above other windows.

| During capture | Action |
| --- | --- |
| R / C | Restore the previous region, or copy the color under the pointer before selecting a region. |
| Ctrl+O | Recognize and copy text while keeping the capture open. |
| Ctrl+T | Open the text translation panel using OCR results from this selection. |
| Ctrl+P or middle click | Pin the selection. |
| Ctrl+L | Begin scrolling capture. Move the pointer inside the region and scroll down slowly. |
| Enter | Copy the image. |

Choose **OCR translation** (识字翻译) to overlay translated text line by line. Click it again to remove the overlay. In the text panel you can edit the recognized text, copy it, or place it back on the image.

After recognition, drag over text in either direction to copy on release, including across lines. Double-click a line to copy it, press Ctrl+A to select all recognized text, Ctrl+C to copy again, or Esc to leave text selection. Positions are estimated from line and character widths. Full-text copying still works when the engine returns no coordinates.

### Optional global hotkeys

Enable **Quick save, pinning, and OCR hotkeys** in General Settings to register these keys. Capture toolbar shortcuts remain available either way.

| Shortcut | Action |
| --- | --- |
| Shift+F1 | Save the monitor under the pointer as PNG. Set an existing folder in Screenshot & Translation or leave it blank for a save dialog. |
| F3 / Shift+F3 | Pin clipboard text or an image / show or hide all pins. |
| F4 / Shift+F4 | Select a region for OCR and edit the text / copy the text directly. |

### Scrolling captures

CodePoint stitches overlapping frames. Scroll back slightly if the preview reports a mismatch. Animations and repeating patterns can interfere with alignment. You can pause, save, copy, pin, or recognize text. After **Copy text**, scroll through the image to select text. Right-click or press Esc to return to the paused capture.

The limit is 30,000 pixels in height or 24 million pixels in total, whichever comes first. Local OCR splits images taller than 3,000 pixels into segments and shares a single model load across them.

### Choose an OCR engine

Choose an engine under **Screenshot & Translation** (截图与翻译). Upgrades preserve your selection.

| Engine | Processing and requirements |
| --- | --- |
| RapidOCR | Offline. The full build defaults to PP-OCRv6 Tiny. It unpacks the model to `%LOCALAPPDATA%\CodePointRust\ocr` on first use and loads it on demand. |
| Windows OCR | Offline. The Lite build defaults to the OCR language packs installed in Windows. Install the languages you need. |
| OCR.Space | Cloud. Enter your own API key. Engine 2 detects the language. CodePoint resizes images as needed for the free endpoint's 1 MB limit. |

**OCR.Space uploads the selected image. Online translation sends the text to the chosen service.** For sensitive material, use local processing.

The full build has three RapidOCR memory options. **Smart** waits five seconds after the first recognition. If you run it again within that window, the timer resets to 15 seconds after each use. **Save memory** unloads immediately. **Performance** resets a 30-second timer after each use.

All three modes release idle models early at 90% physical memory usage or 512 MiB of available memory or less. Switching engines, pausing CodePoint, or exiting also releases the model.

## Translation and AI completion

Microsoft Edge is the default translator for new configurations. Select multiple providers to run them in parallel and view each result in its own tab. Options include AI translation, Baidu Translate API, MyMemory, Microsoft Edge, Volcengine, Lara, and Youdao. Availability and free quotas depend on each provider.

Choose automatic detection, Simplified Chinese, English, Japanese, Korean, German, French, Spanish, Russian, or Turkish.

Optional AI completion rewrites a selection or predicts the next text at the caret. It supports streaming and shares preview and insertion settings with Quick Input. Presets include local llama.cpp and Ollama, CodeGeeX, DeepSeek, and custom OpenAI-compatible endpoints. Cloud services receive your prompts. Choose a local model for offline completion.

## Settings and command line

| Mode | Settings file |
| --- | --- |
| Default for installed and portable executables | `%APPDATA%\CodePointRust\settings.json` |
| `portable.flag` beside the executable | `data\settings-rust.json` relative to the executable |
| `--config <directory>` | `settings.json` in that directory |

Service keys for Baidu, Azure, AI, and OCR.Space are stored with Windows DPAPI under the current account. Exported JSON includes rules and excludes service keys. You can review the number of rules before importing.

```powershell
.\CodePoint-2.1.7-Portable-x64.exe --minimized
.\CodePoint-2.1.7-Portable-x64.exe --autostart
.\CodePoint-2.1.7-Portable-x64.exe --config D:\cfg
.\CodePoint-2.1.7-Portable-x64.exe --selftest
.\CodePoint-2.1.7-Portable-x64.exe --preview
```

`--minimized` starts in the tray. `--autostart` respects your sign-in visibility setting. `--preview` shows the UI without registering hooks or hotkeys. `--selftest` runs without a visible interface or hooks and returns exit code 0 on success.

## Upgrades

**From 1.x**, exit the old app from its tray menu first to release the global hotkeys. On migration, the Rust app reads `%APPDATA%\CodePoint\settings.json` and carries over hotkeys, rules, and DPAPI-protected keys for the same user. It keeps the new settings in the separate Rust directory above. **From 2.0.x**, install a newer build manually once.

New configurations check for updates quietly at startup. A badge beside Program List indicates an available version. Select the badge and confirm to start downloading. Disable background checks in General Settings or check manually in Help to see connection status and elapsed time.

If GitHub is unreachable, the updater tries `gh-proxy.com` and can also use `ghproxy.net` for assets. Mirrors receive public release queries or download requests. They may lag behind GitHub. The result identifies the source.

Save your work before installing. The updater checks SHA-256 and file version. When it cannot obtain the official digest directly, it requires a verified publisher-signed manifest. Close the download window to cancel. Installation requires Windows PowerShell and a writable program directory. The app restarts after installation. Portable upgrades retain the original path and filename, so check Help for the installed version.

## Build and test

Install the Rust x64 MSVC toolchain, Visual Studio C++ Build Tools, and Windows SDK. Installer builds also require Inno Setup 6. Run one of these commands from the repository root.

```powershell
# Portable executable and installer
.\CodePointRust\tools\build_rust.ps1

# Portable executable only
.\CodePointRust\tools\build_rust.ps1 -PortableOnly

# Custom toolchain and cache location
.\CodePointRust\tools\build_rust.ps1 -BuildRoot D:\Build
```

The default toolchain, dependency cache, and build root is `D:\CodePointBuild`. The first packaging run downloads and verifies RapidOCRLite. Artifacts appear in `CodePointRust\dist\`.

```powershell
cargo test --release --locked --manifest-path CodePointRust/Cargo.toml
.\CodePointRust\dist\CodePoint-2.1.7-Portable-x64.exe --selftest
```

The executable self-test checks native window construction. Rust screenshot tests use generated images to check cropping, PNG encoding, and local OCR.

### Repository guide

| Path | Purpose |
| --- | --- |
| [CodePointRust](CodePointRust) | Active Rust project. [Cargo.toml](CodePointRust/Cargo.toml) holds the version. |
| [CodePointRust/src](CodePointRust/src) | Win32 UI, input handling, clipboard history, completion, capture, OCR, translation, and configuration |
| [CodePointRust/tools](CodePointRust/tools) | Build scripts, model preparation, and update signing |
| [CodePointRust/README.md](CodePointRust/README.md) | Build details and release history in Chinese |
| [rust-app](rust-app) | Historical Rust source before the project split |
| [codepoint](codepoint) and [native](native) | Archived 1.x Python sources and translation bridge |
| [AGENTS.md](AGENTS.md) | Release conventions. Keep `codepoint/__init__.py` and `build/version_info.txt` in sync with the package version. |
