# 随手译 SnapTranslate

使用 Rust 编写的 Windows 轻量截图翻译工具：**原生 Win32 界面、单文件、无运行时依赖**。按下快捷键框选屏幕上的文字，自动识别并翻译，随后在鼠标附近弹出译文卡片。

- 可执行文件大小：约 **489 KB**（`snaptranslate.exe` 500,736 字节）
- 空闲内存占用：约 **14 MB**（工作集），私有内存约 5 MB，4 个线程
- 冷启动到托盘就绪：约 **0.25 秒**
- 热键触发到全屏框选遮罩出现：约 **0.2 秒**（实测 3627×1338 虚拟桌面）
- 本机 OCR 耗时：约 **37–106 毫秒**

---

## 功能特点

| 功能 | 说明 |
| --- | --- |
| 全局快捷键截图翻译 | 默认 `Ctrl+Alt+Q`，可在设置中自由修改，保存后立即生效 |
| 全屏框选遮罩 | 屏幕变暗、选区高亮、实时显示选区尺寸，支持多显示器虚拟桌面与高 DPI |
| 本地文字识别（OCR） | 调用 Windows 10/11 内置 `Windows.Media.Ocr` 引擎，离线识别，中英文混排效果好 |
| 悬浮译文卡片 | 显示译文、原文预览、翻译服务、OCR/翻译/总耗时；支持 **复制译文**、关闭、拖拽标题、滚轮/方向键滚动、`Esc` 关闭 |
| 自定义快捷键 | 设置窗口内点击输入框直接按键录制（支持 `Ctrl` / `Alt` / `Shift` / `Win` 组合键，`F1–F24` 可直接使用），含冲突检测与「恢复默认」 |
| 翻译服务可选 | **MyMemory 免费翻译**（无需 API Key，开箱即用）；**OpenAI 兼容接口**（DeepSeek、硅基流动、OpenAI 等，译文质量更高） |
| 目标语言 | 简体中文、繁體中文、English、日本語、한국어、Français、Deutsch、Español、Русский |
| 测试翻译 | 设置窗口一键测试当前翻译配置，弹窗显示原文、译文、服务与耗时 |
| 托盘常驻 | 托盘左键打开设置；右键菜单：截图翻译 / 设置… / 退出；资源管理器重启后自动恢复托盘图标 |
| 单实例 | 重复运行自动激活已有实例：`--capture` 直接开始截图，普通启动打开设置 |
| 极低资源占用 | 纯 Win32 + GDI 双缓冲绘制，无 WebView / Electron / .NET 运行时 |

---

## 快速开始

1. 进入 `dist` 目录，双击运行 **`snaptranslate.exe`**（请保持 `snaptranslate.exe.manifest` 与 exe 在同一目录）。
2. 程序启动后常驻系统托盘（蓝色「译」字图标），不会弹出主窗口。
3. 按默认快捷键 **`Ctrl+Alt+Q`**（或托盘图标右键 → 截图翻译）进入截图模式：
   - 屏幕变暗，拖动鼠标左键框选要翻译的文字；
   - 松开鼠标后，选区下方弹出「随手译」结果卡片，先显示进度条，随后显示译文；
   - 卡片中可点击 **复制译文**（变为绿色「已复制」）、**关闭**，或按 `Esc` 关闭；可拖动卡片顶部移动位置，滚轮/方向键查看长文；
   - 框选过程中按 `Esc` 或鼠标右键可取消。
4. 需要修改快捷键或翻译设置：**托盘图标左键单击**，或右键 → **设置…**。

> 运行要求：Windows 10 1809 及以上 / Windows 11（x64）。系统需安装「中文(简体)」等语言的 OCR 语言包（中文版 Windows 一般已自带）。若未安装，程序会给出明确提示。

---

## 设置界面说明

设置窗口包含两部分：

### 1. 截图翻译快捷键
- 点击输入框后直接按下新的组合键（例如 `Ctrl+Shift+R`、`Alt+Space`、`F9`）。
- 组合键必须包含 `Ctrl`、`Alt`、`Shift` 或 `Win` 之一；`F1–F24` 可单独使用。
- 不合法按键会以红色提示，且不会覆盖原有快捷键；按 `Esc` 可清除提示。
- **恢复默认**：恢复为 `Ctrl+Alt+Q`。
- 点击 **保存**（或在输入框内按 `Enter`）后立即重新注册全局热键并写入配置文件；若新热键已被其他程序占用，会提示更换，原热键保持可用。
- 点击 **取消** / 窗口关闭按钮 / `Alt+F4`：放弃本次修改。

### 2. 翻译设置
- **目标语言**：9 种常用语言；若识别出的文字本身就是目标语言（例如框选中文且目标为简体中文），会直接返回原文而不调用翻译接口。
- **翻译服务**：
  - `MyMemory 免费翻译（推荐）`：无需配置，开箱即用，适合日常短句。
  - `OpenAI 兼容接口（需 API Key）`：选择后展开 API 配置项：
    - **API 地址（API Base）**：如 `https://api.deepseek.com`、`https://api.siliconflow.cn`、`https://api.openai.com`（程序会自动补全 `/v1/chat/completions` 路径）；
    - **模型名称**：如 `deepseek-chat`、`Qwen/Qwen2.5-7B-Instruct`、`gpt-4o-mini` 等；
    - **API Key**：仅保存在本机 `%APPDATA%\SnapTranslate\config.ini` 中。
- **测试翻译**：使用当前表单中的配置翻译一句示例文本，成功/失败结果以弹窗展示，并在按钮旁显示状态（绿色「测试通过 · N ms」或红色「测试失败」）。

---

## 翻译准确度与额度说明

- **MyMemory（默认）**：免费、无需注册，使用 MyMemory 公共翻译记忆库。日常短句可用（实测 `Screenshot translation makes reading foreign documents effortless.` → `屏幕截图翻译让阅读外文文档变得轻松自如。`）。但它是公共记忆库，长句/专业文本质量不稳定；且匿名用户有每日免费额度（约 5000 字符/天），超出后会提示「MyMemory 免费翻译今日额度已用完，请在设置中改用 OpenAI 兼容接口，或明天再试」。
- **OpenAI 兼容接口（推荐用于准确翻译）**：使用大模型翻译，长句、专业术语和上下文理解明显更好，且无 MyMemory 的公共额度限制（按服务商计费）。填写 API 地址、模型名称与 API Key 即可，例如 DeepSeek、硅基流动、OpenAI 及各类中转/自建兼容服务。
- 识别质量取决于系统 OCR 与截图清晰度：文字越大越清晰越准确；程序会对小图自动放大、加白边以提升识别率，并清理 OCR 在中文之间插入的多余空格。

---

## 配置文件

位置：`%APPDATA%\SnapTranslate\config.ini`（UTF-8 纯文本，首次保存设置时自动创建）。

```ini
# 随手译 SnapTranslate 配置文件（UTF-8）
hotkey_mods=3          # 1=Alt 2=Ctrl 4=Shift 8=Win（默认 3 = Ctrl+Alt）
hotkey_vk=81           # 虚拟键码（默认 81 = Q）
provider=mymemory      # mymemory 或 openai
api_base=https://api.deepseek.com
model=deepseek-chat
api_key=               # OpenAI 兼容接口的密钥（明文保存于本机）
target_lang=zh-Hans    # zh-Hans / zh-Hant / en / ja / ko / fr / de / es / ru
```

> 配置文件可手工编辑，但修改热键后需重启程序生效；推荐直接在设置窗口修改（保存即生效）。

---

## 命令行参数（可选）

| 参数 | 作用 |
| --- | --- |
| `snaptranslate.exe` | 启动并常驻托盘；若已有实例运行则打开其设置窗口 |
| `snaptranslate.exe --capture` | 启动后立即进入截图框选；若已有实例则在已有实例中开始截图 |
| `snaptranslate.exe --settings` | 启动后打开设置窗口（已有实例则激活其设置窗口） |
| `snaptranslate.exe --test-ocr <bmp> <out.txt>` | 开发自测：对 24/32 位 BMP 执行 OCR，结果写入文本文件 |
| `snaptranslate.exe --test-scan <bmp> <out.txt>` | 开发自测：OCR + 清理 + 翻译全流程，结果写入文本文件 |
| `snaptranslate.exe --test-translate <out.txt> <文本...>` | 开发自测：按当前配置翻译指定文本，结果写入文本文件 |

---

## 系统要求

- Windows 10 1809+ / Windows 11，x64
- 系统已安装可用的 OCR 识别语言（推荐安装「中文(简体)」语言包，其识别器对中英文混排均有良好支持；若未安装，可在「Windows 设置 → 时间和语言 → 语言和区域」中添加语言并勾选「光学字符识别」）
- 使用 MyMemory 需要能访问 `api.mymemory.translated.net`；使用 OpenAI 兼容接口需要能访问所填写的 API 地址
- 多显示器、125% / 150% 等高 DPI 环境已适配（PerMonitorV2，窗口随 DPI 缩放）

---

## 从源码构建

环境：Rust 1.75+（edition 2021），Windows 目标工具链（MSVC 或 GNU 均可）。

```bat
cargo build --release
```

构建完成后：

1. 生成的可执行文件位于 `target\release\snaptranslate.exe`；
2. 将 `assets\snaptranslate.exe.manifest` 复制到 exe 同目录并命名为 **`snaptranslate.exe.manifest`**（清单提供 Common Controls v6 视觉样式、PerMonitorV2 高 DPI 感知与系统兼容性声明；若使用 MSVC 工具链也可自行将清单嵌入资源）。

> **提示**：本机使用便携版 GNU 工具链（`D:\rust-toolchain`，链接器为 `ld`）。GNU `ld` 无法处理含中文的工程输出路径，因此在中文目录（如 `D:\Vagent_workspace\翻译小软件`）下构建时，请把 Cargo 的 target 目录指向纯英文路径：
>
> ```bat
> set PATH=D:\rust-toolchain\cargo\bin;%PATH%
> set CARGO_HOME=D:\rust-toolchain\cargo
> set RUSTUP_HOME=D:\rust-toolchain\rustup
> set CARGO_TARGET_DIR=D:\st_build
> cargo build --release
> ```
>
> 随后到 `D:\st_build\release\snaptranslate.exe` 取可执行文件。使用 MSVC 工具链或在纯英文路径下构建则无需此设置。

### 依赖

| Crate | 用途 |
| --- | --- |
| `windows-sys 0.59`（`Win32_*` 特性） | Win32 窗口、GDI 绘制、热键、托盘、剪贴板、WinHTTP、DPI |
| `windows 0.58`（`Media_Ocr`、`Graphics_Imaging` 等） | 调用系统 `Windows.Media.Ocr` 进行本地文字识别 |

发布配置：`opt-level="s"`、`lto=true`、`codegen-units=1`、`panic="abort"`、`strip=true`，成品约 489 KB。

---

## 项目结构

```
翻译小软件/
├─ Cargo.toml / Cargo.lock
├─ README.md
├─ assets/
│  └─ snaptranslate.exe.manifest     # 视觉样式 + PerMonitorV2 DPI 清单
├─ dist/
│  ├─ snaptranslate.exe              # 发布版可执行文件（约 489 KB）
│  ├─ snaptranslate.exe.manifest
│  └─ README.md
└─ src/
   ├─ main.rs        # 程序入口、单实例、托盘图标与菜单、全局热键、工作线程、隐藏测试参数
   ├─ config.rs      # 配置读写（%APPDATA%\SnapTranslate\config.ini）、语言/服务列表、热键常量
   ├─ overlay.rs     # 全屏截图与框选遮罩（虚拟屏幕捕获、变暗、选区高亮、尺寸标签）
   ├─ result.rs      # 悬浮结果卡片（加载动画、译文排版滚动、复制、关闭、拖拽、错误态）
   ├─ settings.rs    # 设置窗口（自定义热键录制控件、语言/服务选择、OpenAI 字段、测试翻译）
   ├─ ocr.rs         # Windows.Media.Ocr 封装（语言选择、缩放/放大、白边、中文空格处理）
   ├─ translate.rs   # 文本清理、MyMemory 与 OpenAI 兼容接口调用、译文整理
   ├─ http.rs        # WinHTTP 封装（HTTPS、超时、重定向、响应读取）
   ├─ json.rs        # 轻量 JSON 解析与构造
   └─ util.rs        # 宽字符、剪贴板、DPI、字体、内存 DIB、运行时绘制应用图标
```

---

## 常见问题

- **按下快捷键没反应 / 启动时提示快捷键注册失败**：快捷键可能被其他程序占用。程序会弹出提示并自动打开设置窗口，重新录制一个组合键并保存即可。
- **点击测试翻译提示「请填写 API Key」**：当前选择的是 OpenAI 兼容接口但未填写 Key；填写后保存，或切换回 MyMemory。
- **提示「未识别到文字，请框选包含清晰文字的区域后重试」**：选区为空白、文字过小或模糊。放大文字区域重新框选即可。
- **提示找不到 Windows 文字识别引擎**：系统缺少 OCR 语言包。打开「Windows 设置 → 时间和语言 → 语言和区域」，为「中文(简体)」安装语言包（含光学字符识别），或安装英文语言包后重试。
- **翻译失败 / 提示 MyMemory 额度已用完 / 网络错误**：检查网络连接，或在设置中改用 OpenAI 兼容接口；MyMemory 匿名额度用完后次日恢复。
- **如何完全退出**：托盘图标右键 → 退出（或在任务管理器中结束 `snaptranslate.exe`）。
- **托盘图标不见了**：重新运行 `snaptranslate.exe` 会激活已有实例并打开设置；资源管理器重启后托盘图标会自动恢复。

---

## 验证记录（本机实测）

- `cargo build` / `cargo build --release` 零警告通过；`cargo test` 3 项单元测试通过。
- OCR 实测（1280 级截图样张）：约 37–106 ms，中英文混排识别正确。
- 翻译实测：MyMemory 英→中、英→日正常返回并正确整理排版；OpenAI 兼容接口的请求构造、错误提示（缺 Key、测试失败）与界面反馈已验证。
- 界面实测：设置窗口（150% DPI）、快捷键录制（有效组合键 / 无效提示 / F8 / 恢复默认 / 保存持久化与即时生效）、服务切换、测试翻译、目标语言切换、托盘左键/单实例转发、框选遮罩（提示条 / 高亮选区 / 尺寸标签 / 右键与 Esc 取消 / 极小选区）、结果卡片（加载态 / 译文态 / 复制译文与「已复制」/ Esc 关闭 / 空选区错误态）均通过截图与脚本交互验证。
- 资源实测（Release）：exe 500,736 字节；空闲工作集约 13.9 MB、私有内存约 5.3 MB、4 线程；完成一次 OCR 任务后工作集约 33 MB（含系统 OCR 引擎常驻）；启动约 245 ms；热键到遮罩约 199 ms。
