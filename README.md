# 截屏录屏助手 v0.6.0（对象层画布 + 历史库工作区 + 设置中心 + 固定区域/多热键 + 延时截图 + OCR 双引擎 + GIF）

Windows 优先的「截屏 + 批注 + 长截图 + GIF 录制 + 历史库 + 录屏讲解 + 转写」本地工具。
默认全程离线（本地 OCR / 本地 whisper）；仅在用户选择「腾讯云 OCR / 腾讯云 TMT / 腾讯云 ASR」时，相关图片或文本才会发送到腾讯云接口，未开通或失败会自动回退本地/备用方案并在界面注明。许可证 MIT。

> 本版按已确认决策实现前四项，**决策 5 暂缓**：
> - 决策 1 = **A + C**：OCR 采用 Windows 系统 OCR（默认、离线）+ 腾讯云 `GeneralBasicOCR`（云端可选；不可用/失败自动回退本地并在结果 `note` 与界面注明）。
> - 决策 2 = **A**：翻译优先腾讯云 TMT，失败/未开通回退 MyMemory。
> - 决策 3 = **a**：`ffmpeg.exe` 随安装包捆绑（NSIS 安装包与便携版目录均已附带），GIF/录屏开箱即用。
> - 决策 4 = **同意**：先做位图层 + 对象层画布重构及 B1 批次功能。
> - 决策 5 = **暂缓**：窗口级截图语义/窗口选择器、置顶固定区域小工具窗等，待本版审核预览后再研究。

## 当前进度（如实记录）

- **v0.6.0 全部落地**：对象层画布（序号/贴纸/文字描边阴影/选择与撤销）、贴纸面板与本机贴纸库、历史库左右工作区（置顶/另存/批量删/导入/重新编辑）、设置中心七分组、固定区域预设与多全局热键、延时截图（倒计时浮窗 + 白闪）、覆盖层取字模式与 OCR 双引擎、OCR 结果弹窗、长截图底部工具条、GIF 截图页、原生文件对话框。
- **录音/录屏双路声音（2026-12-21，自测通过、待真机验）**：录音转写与录屏的系统声音 + 麦克风统一由后端 WASAPI 采集（修复系统声回环方向错误、修复麦克风合不进 mp4 的停止顺序问题）；「录音转写」页新增「打开麦克风」「打开系统声音」两个开关（默认都开、录音与录屏共用、都关时拦截提示）。自测：cargo 71 passed / 6 ignored（含两项真机采集与端到端测试实测通过），CDP 全量 72 + 缩放 12 + 托盘 7 + 录音开关 10 全过。
- **修复版增量修复（2026-12-21，自测通过、待真机验）**：① 长截图自动滚动改 `SendInput` 注入真实滚轮（不再报「不支持访问」）；② 截屏批注主画布滚轮无级缩放（鼠标锚点，适应~800%）、右上角缩放条、`+ - 0 1` 快捷键、放大后中键拖动平移；③ 托盘面板 340×300 下底部提示与「拖出整批 / 清空」不再被挤成两行，拖拽期间提示常驻并防重复触发。最新产物 `output/截屏录屏助手-v0.6.0-修复版-便携版/screen-annotator-v0.6.0-修复版.exe`，校验见 `output/SHA256SUMS-fix.txt`；测试：cargo 67 passed / 4 ignored，CDP 全量 72 + 缩放 12 + 托盘 7 全过（详见 `docs/自动化验收记录.md` 增量修复一节）。
- **v0.5.0 已有能力保留**：覆盖层选区下方快捷工具条（小工具快改 / 完成进画布两条路径）、本地 OCR 与翻译、TC3 签名日期修复、腾讯云密钥本机配置（`config.json`，只写不回显）。
- **自动化证据（v0.6.0）**：
  - 后端 `cargo test --lib`：**63 passed / 0 failed / 3 ignored**（ignored 为需真实联网/环境的实测项）。
  - 前端 `pnpm build`（`vue-tsc --noEmit && vite build`）通过，产物 `dist/assets/index-lxB9m4W9.js`（约 279.5 kB）、`index-GDhcB2na.css`（约 57.1 kB）。
  - 无头 Edge + CDP + 模拟 Tauri IPC/事件，对真实 `dist` 跑交互回归：**72 项全过**，覆盖 7 大场景（A 对象层 29 项 / B 历史库 7 项 / C 设置中心 11 项 / D 延时与全局动作 7 项 / E 长截图底部工具条 5 项 / F GIF 4 项 / G 辅助窗口与覆盖层 9 项），截图见 `docs/验收截图-v0.6.0/`；逐项记录见 `docs/自动化验收记录.md`。
- **未做真机交互验收**：本会话环境无法在前台真人拖拽/点击真实 WebView2 窗口；真实鼠标/IME、真实屏幕框选与倒计时/白闪窗、真实 OCR 语言包/腾讯云联网、真实 GIF 录制、多热键冲突回滚、托盘动态菜单、原生文件对话框等请按验收记录末尾清单在本机逐项点一遍。
- 历史版本记录见 `CHANGELOG.md`；旧版（≤0.5.0）细节保留在其各版本段落。

## v0.6.0 功能清单

### 1. 画布：位图层 + 对象层
- 底图 `baseCanvas` 负责裁剪、马赛克等破坏性像素操作；标注对象存在 `objects` 列表：`rect / ellipse / line / arrow / pen / text / seq / sticker`。
- 选择工具下：点击选中、拖动移动、8 向手柄缩放、方向键 1px 微移（`Shift` 10px）、`Delete/Backspace` 删除、`Esc` 取消选中或回选择工具。
- 保存 / 复制 PNG / 导出 / 长图送入前统一烘焙为单张 PNG（不含选中框）；撤销栈覆盖对象提交、底图像素操作、整图替换（50 步）。
- 工具栏 11 种工具：选择、画笔、直线、矩形、圆/椭圆、箭头、文字、序号、马赛克、贴纸、裁剪；8 色色板与线宽 1–12。

### 2. 序号气泡与贴纸
- **序号**：点击画布自动编号（当前最大编号 + 1）；删除后按对象顺序自动重排；气泡文字按底色自动取黑白对比色；清单记录新增与删除重排。
- **贴纸面板**：内置 4 分类（标记 / 表情 / 箭头 / 气泡），显示当前贴纸名称与原始像素尺寸；支持「导入贴纸」（本机 PNG/JPG/WebP/GIF）保存到数据目录 `stickers/<分类>/` 与 `stickers.json`；「管理」态可删除自定义贴纸；默认放置最大边 = 画布宽 × `settings.sticker.defaultScale`（默认 0.25）。
- 后端命令：`list_custom_stickers` / `import_sticker` / `delete_sticker`。

### 3. 文字样式条
- 文字工具激活或选中文字对象时出现：字号 10–120、粗体、描边开关 + 宽度 0–12 + 颜色、阴影开关 + 模糊 0–24 + 颜色；3 个预设：浅底白描边 / 红字白描边 / 描边+阴影。
- 修改实时应用到选中文字并重算尺寸；去抖写入设置 `textStyle`，重启后新建文字沿用。

### 4. 历史库工作区
- 侧栏「历史库」为左右工作区：左侧懒加载缩略图列表（置顶★、尺寸、体积、时间、来源标签）、勾选/全选、批量删除所选、清空；右侧大图预览、详情（路径/尺寸/体积/时间/来源元数据）与操作（重新编辑、复制、置顶/取消置顶、另存副本、从本地添加、打开位置、删除）。
- 来源 `source`：`shot`（截屏）/ `delay`（延时）/ `region`（固定区域）/ `long`（长图）/ `gif` / `ocr`（取字）/ `import`（本地导入）；`meta` 保存对应参数（延时秒数、预设名、fps/时长、识别引擎与字数等）并显示为标签。
- SQLite `assets` 增加 `pinned/source/meta` 列并幂等迁移；`list_assets` 置顶优先再按时间倒序；新增 `set_asset_pinned`、`delete_assets`、`save_asset_as`、`import_asset`；`save_asset` 支持 `source/meta`。
- 原生 Win32 对话框：`pick_image_files(multi)`、`pick_save_path(defaultName, extension)`。

### 5. 延时截图与辅助窗口
- 截屏批注页头部「延时截图 ▾」：不延时 / 3 / 5 / 10 秒 / 自定义 1–60 秒。开始后隐藏主窗与托盘，屏幕顶部居中显示透明无边框倒计时浮窗（剩余秒数、进度环、「取消延时截图」）。
- 倒计时结束自动抓屏 → 主窗回来载入画布 → 入库（`source=delay`，`meta.delaySec`）→ 白闪反馈（可在设置关闭）→ 提示。
- 后端：`open_countdown({seconds})`、`cancel_countdown`、`trigger_flash`、`close_flash`；事件 `countdown-start/tick/fire/cancelled`、`flash-ping`。

### 6. 固定区域预设与多全局热键
- 设置 → 固定区域：预设列表（名称、显示器、x1/y1/x2/y2、实时尺寸、截取测试、删除），每个预设可绑定独立全局热键、清除热键并显示是否已注册；支持添加多个预设。
- 触发入口：主窗「固定区域 ▾」下拉、设置「截取测试」、全局热键 `region:<id>`、托盘动态菜单中的固定区域子菜单、GIF 页区域录制。
- 全局热键动作：`overlay`（框选截屏，默认 `Alt+A`）、`delayShot`（延时截图）、`directOcr`（直接取字）及各 `region:<id>`；命令 `get_action_hotkeys` / `set_action_hotkey(action, hotkey)`（失败回滚并报错；`overlay` 不允许清空；新预设会先落库再绑定热键）；热键线程通过 `global-hotkey-action` 通知主窗执行对应动作。
- 后端命令：`capture_region_preset(id)`；事件 `region-captured` 回传图像、预设名与尺寸。

### 7. 覆盖层取字模式、OCR 双引擎与翻译
- 主窗「取字识别」按钮或 `directOcr` 热键 → 打开覆盖层取字模式：冻结屏幕、只保留关闭与「识别文字」，提示「框选要识别的文字区域 / Enter 确认识别」→ 裁剪结果回主窗并自动识别（不烘焙、不影响画布）。
- OCR 引擎 `settings.ocr.engine`：`win`（默认，Windows 系统 OCR 离线）/ `cloud`（腾讯云 `GeneralBasicOCR`，复用本机 `config.json` 的腾讯云密钥）/ `auto`；云端失败自动回退 Windows OCR 并在 `note` 与弹窗副标题注明。`ocr_image_base64(dataUrl, engine?)` 返回 `fullText / blocks / engine / width / height / note`。
- **文字识别结果弹窗**：逐行校对修改、「重新识别」、「复制全部」、「送入画布（文字对象）」（可继续拖动/改样式）、「保存取字截图到历史」（`source=ocr`）。
- 翻译（`translate_text`）：`settings.translate.engine` 默认 `tencent`（腾讯云 TMT 优先），失败回退 `mymemory` 并在 `note` 注明；`settings.translate.target` 配置默认目标语言。覆盖层「翻译」保留 v0.5.0 行为。

### 8. 设置中心（七分组，配置统一落 `settings`）
- **常规**：数据目录与打开、开机自启、三个全局热键槽位（框选截屏 / 延时截图 / 直接取字）录制与状态。
- **截屏**：延时秒数、取屏显示器（光标所在屏 / 主屏）、保存到历史库、白闪开关、马赛克默认开关与不透明度。
- **标注与贴纸**：贴纸默认缩放、默认文字样式（字号/描边/阴影）。
- **OCR 与翻译**：OCR 引擎、识别语言、翻译引擎、目标语言。
- **转写**：引擎（本地 whisper / 腾讯云 ASR）、whisper 路径、腾讯云密钥等（沿用原有能力）。
- **固定区域**：预设管理、坐标/显示器、热键设置/清除、截取测试。
- **GIF**：ffmpeg 环境检测与默认录制参数。
- `get_settings / set_settings(patch)` 深合并并校验（延时 0–60、不透明度 0–0.9、GIF 1–15s / 5–20fps / 宽度 0 或 160–3840、引擎枚举、预设名非空、坐标 x2>x1 / y2>y1 且非负、预设 id 唯一、热键不可重复、`overlay` 不可清空）；保存后重建托盘菜单与全局热键。

### 9. 长截图底部工具条
- 拼图完成后底部固定毛玻璃条：`送入画布继续标注`、`带工具进画布`：画笔 / 矩形 / 文字 / 箭头（进入画布后自动选中该工具）、`保存长图`、`复制长图`、`关闭`（可收起；重新拼接后再次出现）。
- 长图进画布同时入库（`source=long`，记录屏数与方向）。

### 10. GIF 截图
- 侧栏第 5 项「GIF 截图」：时长 1–15 秒、帧率 5–20 fps、输出宽度（原始 / 720 / 540 / 480）、范围（全屏 / 主屏固定区域预设）；显示 ffmpeg 环境；结果预览、尺寸/体积/fps/时长、打开所在文件夹、保存到历史库并加入批次（`source=gif`）。
- 后端 `check_gif_env`、`start_gif_recording({params})`：隐藏主窗/托盘后用 ffmpeg `gdigrab` 录 mp4，再两遍 `palettegen/paletteuse` 编码循环 GIF 并清理临时文件。
- `ffmpeg.exe` 来源：安装包由 `bundle.resources` 内嵌到程序目录；便携版目录附带同目录 `ffmpeg.exe`；开发环境回退 `node_modules/ffmpeg-static/ffmpeg.exe`。

### 11. 保留的原有能力
- **覆盖层框选 + 快捷工具条**：全局热键（默认 `Alt+A`）或「框选截屏」→ 冻结画面 → 选区下方（贴底自动翻到上方）快捷工具条：矩形/椭圆/箭头/直线/画笔/文字/马赛克/颜色、长截图、裁剪重选、文字识别、翻译、历史库、撤销重做、保存、关闭、完成；两条路径：小工具快改或「完成 / Enter」进主画布继续编辑。
- **长截图**：自动滚动采集（竖/横、最多 12 屏、去重、连 3 次无变化提前结束）与拼接、拼缝 1px 微调、缺口/疑似漏滚高亮、缩放/平移/裁剪。
- **录屏与转写**：ffmpeg `gdigrab` 录全屏 mp4 + WASAPI 系统声 + 麦克风分轨，停止后自动 `amix` 合成带声 mp4；录制中打标记（缩略图 + 时间戳）；按标记分段转写（本地 whisper.cpp 需自备模型，或腾讯云一句话识别 55 秒切段 + TC3 签名）；任意音视频抽音频转文字；导出《录屏说明》（截图 + Markdown）。
- **批次托盘**：每次保存自动复制独立副本到 `batch/`；托盘显示总数、最近 2 张、预览切换、复制、定位、删除、清空；整批/单张拖出（`DoDragDrop` + `CF_HDROP`，只复制不移动源文件）。

## 运行与安装

- **安装版（推荐）**：双击 `output/截屏录屏助手_0.6.0_x64-setup.exe`（NSIS 向导安装，自带卸载；卸载不删除个人截图/历史数据目录；已内置 `ffmpeg.exe`）。
- **免安装便携版**：把 `output/截屏录屏助手-v0.6.0-便携版/` 整个目录拷走（`screen-annotator-v0.6.0.exe` + `WebView2Loader.dll` + `ffmpeg.exe` + README/CHANGELOG/LICENSE），或解压 `output/截屏录屏助手-v0.6.0-便携版.zip`。
- 校验和：`output/SHA256SUMS.txt`（v0.6.0 三个产物，两空格格式，可用 `sha256sum -c` 或 `Get-FileHash` 核对）。
- 数据目录：`图片\截屏录屏助手\`（`captures` 截图/长图/GIF、`history` SQLite 历史与缩略图、`exports` 导出、`recordings` 录屏会话、`batch` 批次副本、`stickers` 自定义贴纸、`config.json` 配置与云端密钥）。
- 依赖系统 WebView2 运行时（Win11 自带）。若窗口比例异常，请用 100% 或 125% 缩放并重启程序。

## 技术栈与构建

- Tauri v2（`tray-icon`）+ Vue 3 + TypeScript + pnpm
- 界面：清透浅色玻璃分层；前置编辑器模块 `src/editor/*`（types / render / stickers）、组件 `Workbench.vue / HistoryPane.vue / StickerPanel.vue / TrayPanel.vue`
- Rust：`stable-x86_64-pc-windows-gnu` + MSYS2 GCC + LLD；`CARGO_TARGET_DIR` 建议设为英文路径（如 `C:/annotator_target`）
- 依赖：`xcap 0.10.1`（截屏，Apache-2.0）、`image 0.25`、`rusqlite 0.32`（bundled，MIT）、`wasapi 0.24`、`windows 0.62`（热键/滚动注入/拖出/原生对话框/托盘）、`ureq 2`（rustls）、`sha2 0.10`、`hmac 0.12`、`base64`、`serde`、`chrono`、`dirs`、`ffmpeg-static`（捆绑 `ffmpeg.exe`）
- 构建命令（在 `src-tauri` 下）：`bash ../build-gnu.sh check | test | build`（`build` 必带 `--features custom-protocol`）
- 打 NSIS 安装包：项目根目录 `pnpm tauri build --bundles nsis`，产物在 `$CARGO_TARGET_DIR/release/bundle/nsis/`
- 交互回归脚本：`/f/annotator_target/ui_v060/regress_v060.mjs`（无头 Edge CDP + 模拟 Tauri，输出报告同目录 `cdp-report-v060.txt` 与 `docs/验收截图-v0.6.0/`）

## 主要后端命令（注册于 `src-tauri/src/lib.rs`）

- 截屏/图像：`capture_full` `capture_full_base64` `capture_region` `capture_region_base64` `read_image_base64` `copy_image_to_clipboard` `save_canvas_png` `list_monitors` `stitch_files` `files_same` `auto_scroll_step`
- 覆盖层：`open_overlay(mode?)` `overlay_payload` `crop_frozen` `close_overlay` `overlay_status`
- OCR / 翻译：`ocr_image_base64(dataUrl, engine?)` `translate_text`
- 历史库/批次：`list_assets` `save_asset` `set_asset_pinned` `delete_asset` `delete_assets` `clear_assets` `clean_orphans` `save_asset_as` `import_asset` `list_batch` `add_batch_item` `remove_batch_item` `clear_batch` `drag_out_batch`
- 设置/热键/平台：`get_settings` `set_settings` `get_hotkey_status` `get_hotkey_info` `set_hotkey` `get_action_hotkeys` `set_action_hotkey` `capture_region_preset` `refresh_hotkeys_and_tray` `show_tray` `hide_tray` `show_main_window` `get_app_paths` `open_folder` `get_autostart` `set_autostart`
- 贴纸/对话框/辅助窗：`list_custom_stickers` `import_sticker` `delete_sticker` `pick_image_files` `pick_save_path` `open_countdown` `cancel_countdown` `trigger_flash` `close_flash`
- GIF：`check_gif_env` `start_gif_recording`
- 录音/转写：`check_whisper` `save_audio_wav` `save_audio_wav_in` `transcribe_audio` `transcribe_media` `get_asr_config` `set_asr_config` `check_recording_env` `start_recording` `stop_recording` `start_audio_recording` `stop_audio_recording` `audio_input_level` `recording_status` `set_mic_offset`
- 标记/说明：`add_mark` `list_marks` `update_mark_text` `merge_mark` `delete_mark` `transcribe_session` `export_recording_notes` `export_session`

## 自动化测试（后端 `cargo test --lib`：63 passed / 0 failed / 3 ignored）

| 模块 | 覆盖 |
|---|---|
| settings | 默认值/深合并；延时 0–60、不透明度 0–0.9、显示器枚举、GIF 1–15s / 5–20fps / 宽度、引擎枚举；固定区域名称/坐标/id 唯一/热键不重复/`overlay` 不可清空 |
| platform / hotkey | 热键解析与组合；多动作热键注册/回滚/清除；固定区域触发；权限回归（前端用到的窗口/事件权限均被授权） |
| ocr | 引擎解析（win/cloud/auto 及旧别名）；云端失败自动回退 Windows OCR 并写 note；空格清理；真实系统 OCR 识别样例（中英两行 + 数字） |
| translate / tc3 | 语言码映射、切块、URL 编码、HTML 实体解码、引擎回退；TC3 签名格式与确定性；联网实测（ignored） |
| gif / recording | GIF 参数规范化与非法值拒绝；ffmpeg 录制/两遍调色板编码参数；录音合轨参数与 WAV 往返（依赖 ffmpeg 的项按环境跳过） |
| store::db / batch | SQLite CRUD 与真实缩略图；`pinned/source/meta` 排序；批量删/另存/导入来源；旧 `index.json` 迁移一次；清空删文件与孤儿清理；批次保序与独立副本 |
| stickers / dialogs | 自定义贴纸导入/列出/删除；原生对话框参数/路径扩展名处理 |
| capture::screen / longshot | 真实截屏返回 PNG data URL；保存 PNG；长图竖向/横向各 20 组拼缝 ≤2px、1px 微调、缺口检测/补齐、3 屏链、`stitch_files` 真读写 |
| drag_out / export | `DROPFILES` 中文路径可被 Shell 读取；导出真复制截图并写 Markdown |
| voice::* | whisper JSON 新旧格式、时间戳/时长解析、WAV 校验/切片/重封头、55 秒切段、HMAC/TC3 签名、ASR 密钥配置、云端鉴权实测（ignored） |

> 交互回归 72 项断言记录见 `docs/自动化验收记录.md`（v0.6.0 段）与 `docs/验收截图-v0.6.0/` 6 张截图。

## 合规与隐私

MIT（见 `LICENSE`）；不复制 GPL 代码；默认全部处理在本机完成、不上传数据；仅当你主动把 OCR / 翻译 / 转写引擎切到腾讯云并配置自己的密钥，或选择 MyMemory 翻译时，对应图片或文本才会发送到相应服务（界面会注明）。开机自启可关闭；关闭主窗口隐藏到托盘，托盘「退出」才结束进程。

## 已知限制 / 待真机确认

- 真实 WebView2 窗口中的框选拖拽、对象手柄缩放、中文输入法、下拉菜单点击、倒计时/白闪窗显隐与多屏坐标换算（自动化回归基于模拟 Tauri 环境，不能完全替代真机）。
- 腾讯云 OCR 账号当前实测返回 `FailedOperation.UnOpenError`（未开通），默认走 / 自动回退本机 Windows OCR；开通后可在设置切 `cloud` 或 `auto`。TMT 未开通则回退 MyMemory（文本会发送到第三方，界面有注明）。
- GIF 实际录制依赖内置 `ffmpeg.exe` 与桌面会话；自动化回归用模拟结果验证了页面、参数与入库，真实编码请在真机点一次。
- 多全局热键被其它程序占用时的失败回滚、托盘动态菜单、原生文件对话框、历史库大数量懒加载性能需在真机确认。
- 兼容性：`regionPresets` 坐标为主屏逻辑像素；高 DPI 多显示器混合缩放未充分实测。
- 决策 5（窗口级截图语义/窗口选择器、置顶固定区域小工具窗）本版未包含。
