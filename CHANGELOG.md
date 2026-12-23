# 变更记录

## 0.6.1（2026-12-22）

- 移除动态 GIF 图功能：删左侧「GIF 截图」页、设置 GIF 页签、后端 GIF 录制命令与 `gif.rs`、设置 `gif` 字段（旧 config 里的 `gif` 段读取时忽略、保存时清掉，不报错）；已有 `.gif` 文件在历史库/小窗仍可预览、删除、拖出，贴纸仍可导入 GIF 图片。

- 原图标识：未编辑的第一次截屏在预览小窗与右侧历史标「原」，画布改过保存的不标；旧数据只推断整屏/延时/固定区域。
- 画布放大真正撑满窗口，不再露出下方历史预览。
- 序号工具连点连续生成 1、2、3…，不再放一个就切回选择工具。
- 颜色弹框向右展开并钳制窗内，12 色全部可见（主窗+覆盖层）。
- 悬浮标只停靠右侧，悬停不展开，截屏后不弹小窗，只有点击才打开预览。
- 翻译贴图换图/新截屏自动清除，不再粘到新图；译文底加实不再重影。
- 版号升 0.6.1，设置→关于/开发者 显示版本与构建时间；新增「一键编译并换新版」：退出工具后弹出编译窗口自动构建，成功自动换便携版与开始菜单两处 exe（旧版改名留一代）并重新打开，失败保留旧版。

## 0.6.0 增量修复（录音/录屏双路有声 + 声音开关，2026-12-21，自测通过）

需求：录音、录屏都要有声音，系统声音和麦克风声音都必须有，并在「录音转写」里加「打开麦克风」「打开系统声音」两个开关按钮（默认都开；两处共用；都关时拦截并提示至少打开一个）。

### 根因（为什么之前没声音）
- **系统声回环根本没起来**：`wasapi 0.24` 要求「播放设备 + 采集流 `Direction::Capture`」才带 `LOOPBACK` 标志；旧代码初始化传 `Direction::Render`，变成普通播放流，取采集客户端失败 → `system.wav` 无数据。
- **麦克风永远进不了录屏 mp4**：麦克风由隐藏的 WebView 浏览器采集，且停止顺序颠倒（后端先 `mux_session_audio` 合成音轨，前端之后才写 `mic.wav`）；隐藏窗口下浏览器采集也可能被暂停。
- **录音转写原先只有麦克风**：走浏览器 `getUserMedia`，完全不录系统声音。

### 改动
- `src-tauri/src/recording.rs`
  - 统一后端 WASAPI 采集两路：系统声回环（Render 设备 + Capture 流）与麦克风（Capture 设备 + Capture 流），各自写 WAV；回环静音段按墙钟补零，时间轴连续不漂移。
  - 录屏 `start_recording` 新增 `mic` 开关参数，`RecordingStart/Stop` 增加 `micPath / micMessage`；停止时两路音频已收尾后再 `amix` 合入 mp4（系统声+麦克风为一条音轨，分轨文件保留）。
  - 新增 `start_audio_recording(mic, systemAudio)` / `stop_audio_recording()` / `audio_input_level()`：按开关采集，停止时本地重采样混成 16k 单声道 WAV（不依赖 ffmpeg）供 whisper/云端转写，并返回分轨路径与时长。
  - 两个开关都关、或所选声源全部采集失败时直接报错（不留无声文件）；单路失败时另一路继续并在提示里写明；录音设备初始化等待放宽到 6 秒（首次开麦/蓝牙/USB 设备可能慢）。
  - 单测新增：双路混音叠加与重采样、单轨/双轨限幅、空轨拒绝、开关校验；真机 `#[ignore]` 测试：两路真实采集（峰值非零）、双开录音混音 WAV 有声、双开录屏 mp4 内含音轨（均已在本机实测通过）。
- `src-tauri/src/voice/media.rs`：`mux_audio_into_video` 单轨加 `-af apad`、多轨混音后 `apad` 补静音到视频长度，避免音轨较短时 `-shortest` 提前截断画面。
- `src/components/Workbench.vue`：录音转写页顶部新增「声音来源」条与「打开麦克风」「打开系统声音」两个开关按钮（显示已开/已关、`aria-pressed`，选择记在 localStorage，默认都开）；录音改调 `start_audio_recording`，波形由 `audio_input_level` 实时驱动，停止后把混音 WAV 交给本地 whisper；录屏改调 `start_recording { mic, systemAudio }`，删除前端浏览器麦克风采集与结束时写 `mic.wav` 的逻辑。
- `src/styles.css`：开关条与胶囊按钮样式。

### 自测（本会话）
- `bash ../build-gnu.sh test`：**71 passed / 0 failed / 6 ignored**；真机 ignored 另跑通过：`unlocked_audio_capture`（系统声峰值 0.059、麦克风峰值 1.03）、`unlocked_end_to_end`（1.7s 混音 WAV 有声；1.9s mp4 内含音轨，系统声+麦克风 2 条轨合成）。
- CDP 无头 Edge 对真实 `dist`：新增录音转写开关回归 **10/10**；全量 **72/72**、主画布缩放 **12/12**、托盘面板 **7/7** 无回归；截图 `docs/验收截图-增量修复/11-录音转写声音开关.png`、`12-录屏双轨完成.png`。
- 产物：新 exe 已替换 `output/屏幕标注-v0.6.0-修复版-便携版/`，修复版 zip 已重打、`SHA256SUMS-fix.txt` 已更新。
- **待真机点验**：真机点开两个开关，录一段「系统声音+麦克风」和录屏，确认扬声器里的系统声与人声都进了文件。

## 0.6.0 增量修复（修复版，2026-12-21，自测通过、待真机验）

按真机反馈的三项问题逐项只改对应处（本地提交：① `2a92298`、② `3f5c560`、③ 托盘面板提交）：

### ① 长截图自动滚动报「发送滚动消息失败: 不支持访问」
- `capture/autoscroll.rs` 的 `auto_scroll_step` 由 `PostMessageW(WM_MOUSEWHEEL / WM_MOUSEHWHEEL)` 改为 `SendInput` 注入真实滚轮：光标移到前台窗口中心 → `MOUSEEVENTF_WHEEL / HWHEEL` → 光标移回原位（同批输入按序处理）。
- 修正方向：竖向正档位 = 向下（每档 -120）、横向正档位 = 向右（每档 +120）；失败提示带系统错误码与权限说明（目标窗口为管理员权限时需同权限运行）。
- 新增单测：方向换算、虚拟桌面绝对坐标归一化、参数校验、低级鼠标钩子实测注入 `-120 / +240` 且光标还原。

### ② 截屏批注主画布支持滚轮缩放与平移
- `Workbench.vue` / `styles.css`：鼠标在画布上滚轮无级缩放（以鼠标位置为锚点，范围 = 适应窗口 ~ 800%）；右上角缩放条（`−` / 百分比点击回 100% / `+` / `适应`）；快捷键 `+` `-` `0` `1`。
- 放大后画布区可滚动，按住鼠标中键拖动平移；缩放/滚动后标注坐标仍按画布显示矩形换算，落点与点选命中一致；换图/裁剪后自动回到「适应」。

### ③ 托盘面板底部文字/按钮被挤断 + 拖拽提示
- `TrayPanel.vue`：底部提示缩短为一行「点图预览 · 右键删除 · 按住「拖」拖出」，单行显示不折行；「拖出整批」「清空」按钮禁止换行（原来被挤成「拖出整 / 批」「清 / 空」）；预览模式 5 个按钮同样不换行；底部状态提示行允许换行完整显示。
- 按住「拖」/「拖出此图」/「拖出整批」进入系统拖放期间，提示「拖到资源管理器或聊天窗口后松手（Esc 取消）…」常驻显示（不再 2.4 秒自动消失）；拖拽未结束时忽略重复按下（避免并发启动两次 `DoDragDrop`）；结束后显示「已拖出 N 个文件」或失败原因。
- `drag_out.rs`：先释放 COM 对象再 `OleUninitialize()`，避免卸载 OLE 后再 Release。

### 自测（本会话）
- `bash ../build-gnu.sh test`：**67 passed / 0 failed / 4 ignored**（ignored 为需未锁屏桌面/真实联网项）。
- `pnpm build` 通过；无头 Edge + CDP 对真实 `dist`：全量回归 **72/72**、主画布缩放 **12/12**、托盘面板 **7/7**（340×300 下提示与按钮单行不裁字、拖拽提示常驻/防重入/结束提示）。
- 产物：`output/屏幕标注-v0.6.0-修复版-便携版/screen-annotator-v0.6.0-修复版.exe`（SHA-256 见 `output/SHA256SUMS-fix.txt`）；修复版 zip 已重打。
- **真机未验**：长截图真实滚动（需解锁桌面；目标窗口非管理员或同权限）、真实鼠标拖出到资源管理器/聊天窗口、滚动截屏真机拼接；详见 `docs/自动化验收记录.md` 增量修复一节。

## 0.6.0（对象层画布重构 · 历史库工作区 · 设置中心 · 固定区域/多热键 · 延时截图 · OCR 双引擎 · GIF · 决策 5 暂缓）

按已确认的四项决策落地（**决策 1 = A + C**：Windows 系统 OCR + 腾讯云 `GeneralBasicOCR`，默认本地、云端可选/失败自动回退并注明；**决策 2 = A**：翻译优先腾讯云 TMT，失败回退 MyMemory；**决策 3 = a**：`ffmpeg.exe` 随安装包捆绑；**决策 4 = 同意**先做位图层 + 对象层画布重构等 B1 批次）；**决策 5 暂缓**（窗口级截图语义/窗口选择器、置顶固定区域小工具窗等留待本轮预览审核后再研究）。

### 画布重构：位图层 + 对象层（`src/editor/*`、`Workbench.vue`）
- 画布 = 位图底 `baseCanvas`（裁剪/马赛克等破坏性像素操作仍直接改底图）+ 可编辑对象层 `objects`：`rect / ellipse / line / arrow / pen / text / seq / sticker`。
- 对象选中框、8 向缩放手柄、拖动移动、方向键 1px 微移（`Shift` 10px）、`Delete/Backspace` 删除、`Esc` 取消选中/回选择工具；保存 / 复制 PNG / 导出 / 送入历史前后统一 `flattenCanvas()` 烘焙底图 + 对象（不含选中框）。
- 撤销栈升级为三类：对象提交（`objects`）、底图像素（`raster`）、整图替换（`full`，含裁剪/换图）；`Ctrl+Z / Ctrl+Y` 与画布按钮 50 步内撤销重做。
- **序号气泡**（`seq`）：点击画布自动编号（最大编号 + 1）；删除后按对象顺序自动重排剩余编号；气泡文字按底色自动选黑/白对比色；清单记录「序号 N」/「删除序号（其余自动重排）」。
- **贴纸面板**（`StickerPanel.vue` + `src-tauri/src/stickers.rs`）：内置 4 个分类（标记 / 表情 / 箭头 / 气泡），显示当前贴纸原始尺寸；自定义贴纸支持从本机导入 PNG/JPG/WebP/GIF、按分类保存到本机 `stickers/<分类>/` + `stickers.json`，管理态可删除单个自定义贴纸；放置尺寸默认最大边 = 画布宽 × `sticker.defaultScale`（默认 0.25），拖角可缩放。
- **文字样式条**：文字工具激活或选中文字对象时显示——字号 10–120、粗体、描边开关/宽度 0–12/颜色、阴影开关/模糊 0–24/颜色（另带 3 个一键预设：浅底白描边 / 红字白描边 / 描边+阴影）；实时应用到选中文字并重算尺寸，350ms 去抖写入 `textStyle` 设置持久化。

### 历史库工作区（`HistoryPane.vue`）
- 改为左右两栏（窄屏单列）：左侧列表（缩略图、置顶★、尺寸/体积/时间、来源标签：`延时 Ns` / `固定区域·名称` / `GIF Ns Nfps` / `取字` / `本地导入` / `截屏` / `长图`）、全选/逐项勾选、批量删除所选、清空（确认）；右侧大图预览 + 详情（路径/尺寸/体积/时间/来源元数据）+ 操作（重新编辑、复制、置顶/取消置顶、另存副本、从本地添加、打开文件位置、删除）。
- 双击行或「重新编辑」把历史图载入主画布继续标注；`HistoryPane` 仅在历史库页激活时响应 `Delete` 键，避免在画布删除对象时误删历史。
- 后端新增/增强：SQLite `assets` 增加 `pinned/source/meta` 列（幂等迁移，`user_version=2`）；`list_assets` 按 `pinned DESC, created_at DESC` 排序；`set_asset_pinned`、`delete_assets(ids)`、`save_asset_as(id,dest)`、`import_asset(src)`；`save_asset` 增加 `source/meta`；旧 `delete_asset/clear_assets` 保留。
- 原生文件对话框（`dialogs.rs`，Win32 `GetOpenFileNameW / GetSaveFileNameW`）：`pick_image_files(multi)`、`pick_save_path(defaultName, extension)`。

### 主界面快捷入口（截屏批注页头部）
- 「截取整屏」保留；「**延时截图 ▾**」下拉：不延时（立即截取整屏）/ 延时 3 / 5 / 10 秒 / 自定义 1–60 秒「按此延时」；倒计时结束后自动抓屏 → 进画布并入库（`source=delay`，`meta.delaySec`）→ 白闪反馈 → 提示尺寸。
- 「**固定区域 ▾**」下拉：列出全部预设（名称、坐标、显示器、热键），点选即隐藏主窗/托盘并抓取该区域 → 进画布并入库（`source=region`，`meta.preset`）；底部「管理固定区域…」直达设置对应分组。
- 「**取字识别**」：打开覆盖层并直接进入取字模式（`open_overlay({mode:"ocr"})`），拖选文字区域后按 Enter/点「识别文字」→ 裁剪结果回主窗，弹出 OCR 结果面板。

### 覆盖层取字模式 + OCR 双引擎（决策 1 = A + C）+ 翻译（决策 2 = A）
- 覆盖层支持两种模式：默认框选（选区下方完整快捷工具条）与 `mode:"ocr"`（只保留关闭 + 绿色「识别文字」，提示「框选要识别的文字区域 / Enter 确认识别」；确认后调 `crop_frozen` 按物理像素裁剪并把 `overlay-ocr-crop` 发回主窗，不烘焙标注）。
- `ocr_image_base64(dataUrl, engine)`：`settings.ocr.engine` = `win`（默认，Windows 系统 OCR 离线）/ `cloud`（腾讯云通用印刷体 `GeneralBasicOCR`，复用本机 `config.json` 密钥）/ `auto`；`cloud/auto` 云端不可用或失败时**自动回退本机 Windows OCR**，并在结果 `note` 与界面副标题中明确注明（如「腾讯云 OCR 不可用（…），已自动改用本机 Windows OCR」）。结果含 `fullText / blocks / engine / width / height / note`。
- 主窗**文字识别结果**弹窗：逐行输入框校对修改、「重新识别」、「复制全部」、「送入画布（文字对象）」（作为可编辑文字对象落在画布并记录清单）、「保存取字截图到历史」（`source=ocr`，`meta.engine/chars`）。
- 翻译（`translate.rs`）：`settings.translate.engine` 默认 `tencent`（腾讯云 TMT 优先，复用本机密钥），失败/未开通回退 `mymemory` 并在返回 `note` 与面板注明；目标语言由 `settings.translate.target` 配置（英/中/日/韩）。覆盖层翻译功能沿用 v0.5.0。

### 设置中心（七分组）与配置持久化（`settings.rs`）
- 顶部设置齿轮打开 `set-modal`，七个分组 tab：**常规**（数据目录/打开、开机自启、3 个全局热键槽位：框选截屏 / 延时截图 / 直接取字——支持点击按钮后按新组合键录制、状态提示、注册失败回滚与报错）、**截屏**（延时秒数、取屏显示器 cursor/primary、保存到历史库、白闪开关、马赛克默认开关与不透明度 0–0.9）、**标注与贴纸**（贴纸默认缩放 0.05–1、默认文字样式字号/描边/阴影）、**OCR 与翻译**（OCR 引擎 win/cloud/auto、识别语言、翻译引擎 tencent/mymemory、目标语言）、**转写**（沿用原 ASR 与 whisper 配置）、**固定区域**（预设卡片列表：名称/显示器/坐标 x1 y1 x2 y2 与实时尺寸/截取测试/删除；每张卡显示热键、设置热键、清除热键、已注册状态；`＋ 添加预设`）、**GIF**（ffmpeg 环境、默认时长 1–15s / 帧率 5–20fps / 输出宽度 0 或 160–3840）。
- `get_settings / set_settings(patch)` 深合并 + 校验（延时 0–60、不透明度 0–0.9、显示器 cursor/primary、GIF 时长/帧率/宽度、引擎枚举、预设名非空、坐标 x2>x1 / y2>y1 且非负、预设 id 唯一、热键不重复、`shortcuts.overlay` 不可清空），保存后重建托盘与全局热键。另兼容旧 `set_hotkey/get_hotkey_info`。
- 新增多热键命令：`get_action_hotkeys`、`set_action_hotkey(action, hotkey)`（动作 `overlay / delayShot / directOcr / region:<预设id>`；空串清除，overlay 不允许清空；失败回滚并抛错）；热键触发通过事件 `global-hotkey-action` 通知主窗（`delayShot` → 按设置秒数启动倒计时；`directOcr` → 打开取字覆盖层），`overlay` 沿用 `global-hotkey-shot`。
- **固定区域预设**：`regionPresets[{id,name,monitor,x1,y1,x2,y2,hotkey}]`；主窗按钮 / 设置「截取测试」/ `capture_region_preset(id)` / 对应全局热键 / 托盘动态菜单均可触发；结果以 `region-captured` 事件带图回主窗入库。

### 辅助窗口（`aux_windows.rs`、`App.vue`、`capabilities/default.json`）
- **延时倒计时浮窗**（label `countdown`，240×240 透明无边框置顶、不占任务栏、主屏顶部居中）：每秒显示剩余秒数、进度环、文案「秒后截屏」与「取消延时截图」按钮；取消发 `countdown-cancelled` 并提示；倒计时到 0 隐藏后发 `countdown-fire`。`open_countdown({seconds})` / `cancel_countdown`。
- **白闪反馈窗**（label `flash`，全屏透明置顶点击穿透）：`trigger_flash` 显示并播放 `flash-ping` 动画，约 230ms 后自动隐藏（`close_flash`）；可在设置中关闭。

### GIF 截图（`gif.rs`、主窗新增「GIF 截图」页）
- 新增第 5 个侧栏入口「GIF 截图」：录制参数（时长 1–15s、帧率 5–20fps、输出宽度 原始/720/540/480、范围 全屏 / 主屏固定区域预设）、ffmpeg 环境检测与提示、`开始录制 GIF`、结果卡（预览、尺寸/体积/fps/时长、打开所在文件夹、保存到历史库并加入批次 `source=gif`）。
- 后端 `check_gif_env()`、`start_gif_recording({params:{durationSec,fps,width,region?}})`：隐藏主窗与托盘 → ffmpeg `gdigrab` 录小段 mp4（隐藏控制台）→ `palettegen/paletteuse` 两遍编码为循环 GIF → 清理临时 mp4；返回 `{path,dataUrl,width,height,bytes,fps,durationSec}`。
- 打包：`tauri.conf.json` 的 `bundle.resources` 将 `node_modules/ffmpeg-static/ffmpeg.exe` 以 `ffmpeg.exe` 打进 NSIS 安装包（安装后位于程序目录）；便携版目录也随包附带 `ffmpeg.exe`。运行时按 `recording::resolve_ffmpeg` 查找（exe 同目录 / `resources/` / `bin/` / 配置 / 开发依赖）。

### 长截图底部工具条
- 长图拼接完成后底部出现固定毛玻璃工具条 `.long-dock`：「送入画布继续标注」、带工具进画布（画笔 / 矩形 / 文字 / 箭头，进画布后自动选中对应工具）、「保存长图」、「复制长图」、「关闭」；可收起，重新拼接后重新出现。
- 复用 `sendLongToCanvas(toolId?, toolLabel?)`：保存长图 → 进画布 → 入库（`source=long`，`meta.screens/direction`）→ 提示当前工具。

### 验证（本会话可复现）
- 后端：`cd src-tauri && bash ../build-gnu.sh test` → **63 passed / 0 failed / 3 ignored**（新增：设置校验/深合并、OCR 引擎解析与云端失败回退、翻译引擎回退、贴纸存取删、GIF 参数校验与 ffmpeg 参数、历史库 pinned/source/meta 排序/批量删/另存/导入迁移、固定区域与多热键解析等）。
- 前端：`pnpm build`（`vue-tsc --noEmit` + Vite）通过。
- 交互回归：无头 Edge + CDP + 模拟 Tauri IPC/事件，对真实 `dist` 跑 7 个场景 **72 项全过**（A 主窗对象层 29 项、B 历史库 7 项、C 设置中心 11 项、D 延时/全局动作 7 项、E 长截图底部工具条 5 项、F GIF 4 项、G 辅助窗口/覆盖层 9 项），截图归档 `docs/验收截图-v0.6.0/`，完整记录见 `docs/自动化验收记录.md`。
- 打包：`pnpm tauri build --bundles nsis` 成功；`截屏标注工具_0.6.0_x64-setup.exe` 约 29.84 MiB（已内嵌 `ffmpeg.exe`，安装脚本确认包含 `ffmpeg.exe`）；三种产物见 `output/`，SHA-256 写入 `output/SHA256SUMS.txt`。

### 暂缓 / 未包含
- 决策 5 暂缓：窗口级截图语义与窗口选择器、置顶固定区域小工具窗等暂未实现，待本版审核预览后再评估。
- 真实 WebView2 窗口内的鼠标拖拽、中文 IME 输入、真实屏幕框选/倒计时/白闪窗、真实 OCR 语言包与腾讯云 OCR/TMT 联网、真实 GIF 录制、多热键在其它程序前台时的注册/冲突、托盘动态菜单、原生文件对话框等仍需在本机真机点一遍（见验收记录末尾清单）。

## 0.5.0（截图后选区下方快捷工具条 + 本地 OCR 取字 + 翻译）

按参考截图改造框选截屏体验：**截完直接在选区下方弹出小工具条**，可以「小工具快改」；点「完成 / Enter」把带标注的结果送入主画布，再用原有 10 种工具继续编辑（两条路径都保留）。

- **覆盖层快捷工具条**（`src/App.vue`）
  - 选区下方自动出现毛玻璃工具条（贴近屏幕底边时自动翻到选区上方；面板放不下时自动避让，不遮挡工具条）。
  - 工具：移动选区 / 矩形 / 椭圆 / 箭头 / 直线 / 画笔 / 文字 / 马赛克 + 6 色色板；`长截图`、`裁剪`（重新框选范围，原地点击不改动）、`文字识别`、`翻译`、`历史库`、`撤销 / 重做`、`保存并入库`、`关闭`、绿色`完成`。
  - 文字：点击弹出内联输入框（Enter 落字、Esc 取消），落字带黑色描边以保证深浅背景都可读；OCR / 翻译叠加也是同款文字对象。
  - 标注以对象列表保存在内存里（拖动选区时标注一起移动；裁剪重选清空旧标注；撤销重做按快照）；`完成`/`保存` 时按冻结原图物理像素烘焙成 PNG（矢量按比例缩放，马赛克取自原图）。
  - 快捷键：`Enter` 完成进画布、`Esc` 先关面板再取消、`Ctrl+Z / Ctrl+Y` 撤销重做（输入框内不拦截）。
- **本地 OCR（离线）** — `src-tauri/src/ocr.rs`
  - 调用 Windows 自带的 `Windows.Media.Ocr`，不联网、不额外装模型；WinRT 异步结果在命令线程里阻塞取回；大图超过系统上限时等比缩小并把坐标换算回原图。
  - 输出整段文本 + 逐行文本块（含原图像素包围框）；自动清理 Windows OCR 在汉字之间插入的空格（`截 屏 标 注` → `截屏标注`），英文单词间空格保留。
  - 覆盖层 OCR 面板：逐行输入框校对修改、`复制全部`（复制改后内容）、`叠加到选区`（变成文字对象）、`重新识别`；无文字/缺语言包/识别失败都有明确提示。
- **翻译** — `src-tauri/src/translate.rs`、`src-tauri/src/tc3.rs`（TC3-HMAC-SHA256 公共签名）
  - 覆盖层「翻译」：先对选区 OCR，再按目标语言（英 / 中 / 日 / 韩）翻译；译文可改、可复制、可`叠加到截图`。
  - 优先腾讯云机器翻译 TMT（复用 `config.json` 的腾讯云密钥）；账号未开通 TMT 或请求失败时自动回退到免费备用接口 MyMemory，并在面板注明当前引擎与「文本会发送到第三方」。
- **修复：腾讯云 TC3 签名的日期格式**（`voice/cloud_asr.rs`、`tc3.rs`）
  - 原实现日期用 `%Y%m%d`，TC3 规范要求 `YYYY-MM-DD`；云端 ASR 之前在真实请求上会被拒（`InvalidAuthorization`）。改为 `%Y-%m-%d` 后，用本机密钥实测 `SentenceRecognition` 鉴权通过并返回结果（空音频 → 空文本）。
- **配置填入**：本机 `C:\Users\Lei95\Pictures\截屏标注工具\config.json` 已写入腾讯云 `tencentSecretId / tencentSecretKey / tencentRegion=ap-guangzhou`，并把 `asrEngine` 设为 `cloud`（设置里可切回本地 whisper；密钥仍只存本机、不回显）。
- **与主窗接线**（`src/components/Workbench.vue`）
  - 新增 `overlay-saved`（保存后显示主窗、刷新历史、提示路径）、`overlay-action`（`long` → 切长截图页；`history` → 切历史库并刷新）、沿用 `overlay-cropped`（完成/Enter 把烘焙后的 PNG 放进主画布）。
  - 截屏批注页文案补充快捷工具条说明。
- **验证**
  - 后端：`cargo test --lib` **50 passed / 0 failed / 2 ignored**（新增 OCR 本地识别真实样例、OCR 空格清理、TC3 签名、翻译语言/切块/URL 编码/HTML 实体等单测；两项 `#[ignore]` 联网实测均通过：云 ASR 鉴权通过、翻译经备用接口返回 `Hello world`）。
  - 前端：`vue-tsc --noEmit` + `vite build` 通过；无头 Edge + CDP 模拟 Tauri 交互回归 **81 项全过**：工具条位置/按钮/全部标注工具落笔/文字输入/移动选区与标注跟随/撤销重做/裁剪原地与重选/OCR 逐行编辑复制叠加/OCR 空结果与重新识别/翻译入参·复制·叠加/保存事件与物理尺寸/完成烘焙 PNG 像素校验/底边工具条翻面/Enter 完成/Esc 关闭/长截图与历史入口/主窗事件接线与画布落图。
  - 截图核对：`docs/验收截图-v0.5.0/overlay_toolbar.png`、`overlay_ocr.png`。
- **尚未包含（下一批继续）**：序号气泡、贴纸面板/贴纸库、文字描边/阴影可调、延时截图、GIF、固定区域预设/多热键、历史库左右联动/置顶/另存/批量、设置分组、长截图底部工具条、托盘拖出等（见 `docs/新功能比对与实现方案-v0.5.md`，按批次推进）。

## 0.4.5（修复界面重构后的功能回归）

- **根因 1：缺少 `core:window:allow-show` 权限** —— v0.4.3 重写界面时 `capabilities/default.json` 只保留了 `allow-hide / allow-minimize / ...`，漏了 `allow-show`；Tauri v2 下前端 `getCurrentWindow().show()` 会被 ACL 直接拒绝：
  - 框选截屏（按钮 / Alt+A 热键）确认选区后，主窗口无法重新显示，裁剪结果落不进画布 → 表现为「截屏不显示画布」；
  - 录屏（按钮 / 托盘停止）结束后主窗口也回不来；长截图依赖的是 `unminimize` 不受影响。
  - 修复：`capabilities/default.json` 增加 `core:window:allow-show`；新增 `showMainWindow()` 统一唤回主窗（`window.show()/setFocus()` 失败时回退 Rust 命令 `show_main_window`），替换 4 处直接 `w.show()` 调用；新增 Rust 单测 `frontend_used_window_permissions_are_granted` 锁住前端用到的全部窗口/事件权限（后端单测 40 → 41）。
- **根因 2：保存 / 复制按钮在重写模板时被删掉** —— 画布区只剩键盘快捷键（Ctrl+C / Ctrl+S），界面上找不到保存与复制入口。修复：在画布底部恢复可见的「复制 PNG」「保存并入库」两个按钮（无截图时禁用），快捷键说明保留。
- **画布尺寸兜底** —— `.canvas-wrap canvas` 的最大高度由 `calc(100vh - 348px)` 改为 `max(200px, calc(100vh - 348px))`，避免窗口较矮或高 DPI 下画布被压成 0 高而看不见。
- **验证** —— 用无头浏览器 + 模拟 Tauri 命令做了交互回归：初态→接收框选结果（含模拟缺失 show 权限的兜底）→截取整屏→画布显示→矩形标注→文字标注→撤销→保存并入库→复制 PNG→导出《录屏说明》→设置（本地/云端字段切换、保存关闭）→四页切换→录音/视频转文字→录屏开始/停止回主窗→本次录屏说明导出；`pnpm build` 与 `cargo test` 通过。

## 0.4.4（单实例运行：防止重复多开）

- 新增 `tauri-plugin-single-instance = "2"`（v2.5.5），在 `lib.rs` 的 `tauri::Builder` 首位注册单实例插件
- 效果：程序已在运行时再次双击图标 / 快捷方式 / 重复启动，新进程会立即退出，不会多出第二套主窗口、托盘图标和全局热键监听；同时会把已运行的主窗口（若最小化或关闭后缩在托盘里）恢复并唤到前台
- 修正误触双击 / 连点导致同时存在多个实例的问题；「退出」仍通过托盘菜单执行，退出后可以正常重新启动
- 构建：`pnpm build` + `pnpm tauri build --bundles nsis`；后端单测回归 40 项全部通过；版本号统一为 0.4.4，产物为 `截屏标注工具_0.4.4_x64-setup.exe` / `截屏标注工具-v0.4.4-便携版.zip` / `screen-annotator-v0.4.4.exe`

## 0.4.3（界面重构：清透浅色 · 玻璃分层）

> 按已确认的 `design/ui-glass-template.html` 模板改造真工程界面；只改表现层（模板/CSS），保留全部功能、命令调用与事件逻辑。

- **全局视觉底层重写**（`src/styles.css`）
  - 浅色清透主题：背景一层极淡晴窗浅蓝 + 暖白柔光；中性灰阶 + 蓝青单一强调色，去掉深色底与高饱和堆色
  - 材质分层：大卡片实心白底 + 极细轮廓（不再叠玻璃）；侧栏、弹窗、toast 用毛玻璃；顶栏、主按钮、滑块保留克制液态反光
  - 按钮/输入/标签/分段/开关/提示统一规范：次按钮平时近乎透明仅细边，悬停才泛淡蓝光；圆角外大内小（卡片 24 / 分区 16 / 控件 12）
  - 间距锁 4/8/12/16/24；标题 30px 细体 + 区块 14px + 正文 12.5px + 辅助 11.5px 四档；列表编号/时间不再挤压文字
- **工作台重排**（`src/components/Workbench.vue`，模板重写、脚本逻辑保留）
  - 左侧毛玻璃侧栏：截屏批注 / 长截图 / 录音转写 / 历史库 + 批次托盘 + 底部「本机保存 N 张」
  - 顶部液态玻璃顶栏：离线/云端引擎状态（切到腾讯云时显示「腾讯云 ASR 引擎」）、显示器信息、已保存张数、热键、设置齿轮、窗口按钮
  - 截屏批注页：页面标题 + 「截取整屏」次按钮 / 「框选截屏」主按钮；画布卡（撤销重做移到卡头、10 工具、8 色、线宽滑块、空白引导态、底部快捷键与保存状态）；右侧「标记 · 讲解清单」卡（编号 01/02、编辑/合并/删除、底部主按钮「导出《录屏说明》」）
  - 录音转写页：改造成三段卡片（录音转写呼吸环 + 波形 + 分段结果；录屏讲解 + 标记列表/分段转写/导出；录音视频转文字）+ 右侧「转写记录」卡（汇总三类结果 + 一键复制全文）
  - 长截图页：采集与拼接卡（方向分段、使用说明折叠）、长图结果卡（拼缝微调、缩放裁剪、预览、图例、操作）
  - 历史库页：页头操作 + 卡片网格（缩略图/大小/时间/打开/删除）；设置弹窗按引擎分段显示对应字段（本地 whisper 3 步说明 / 腾讯云密钥），开机自启改滑动开关
  - 交互文案修正：画布与录屏的分段导出按钮区分命名（「导出《录屏说明》」/「导出本次录屏说明」）；whisper 路径 placeholder 修正为单反斜杠示例；移除无实际作用的清单「⋯」假按钮；设置里正确的热键/自启控件
- **托盘中转与覆盖层**（`src/components/TrayPanel.vue`、`src/App.vue` 样式）：浮动批次托盘改为浅色毛玻璃卡片；全屏冻结选区层统一为模板蓝，提示条加毛玻璃
- **验证**：`vue-tsc --noEmit` + `vite build` 通过；用无头浏览器在 1180×620 / 960×600 下核对截屏批注、长截图、录音转写、历史库、设置（本地/云端）与填充态截图，排版与对比度正常；后端未改动，仍为 40 项测试全过。

## 0.4.2（借鉴「转录助手」补齐录屏/录音转文字）

> 参考本机 `F:/新建文件夹 (2)/新建文件夹/2026-12-16-23-11-27` 的「转录助手 · 带声录屏版」（app.py / 架构图），只借鉴做法、未复制代码。

- **录屏合成带声 mp4**：`stop_recording` 结束 ffmpeg 后，自动用 ffmpeg 把 `system.wav`（WASAPI 回环）与 `mic.wav` 混音（`amix`）封装进 `video.mp4`（`-c:v copy` 不重编码、`-c:a aac`）；失败保留原无声视频并在提示里说明。导出《录屏说明》附带的视频从此有声音。
- **录音 / 视频转文字（新入口）**：`voice/media.rs::transcribe_media` —— 任意本地 mp4/mov/avi/mkv/webm/wav/mp3/m4a 等先由 ffmpeg 抽成 16k 单声道 16bit WAV（`-vn -ac 1 -ar 16000`），再交所选引擎；无音轨文件给出明确提示。工作台「录音讲解」页顶部新增面板：路径输入 / 「用上次录屏」/「开始转文字」/ 结果只读文本框 + 「复制文字」。
- **转写引擎可选：本地 whisper.cpp（默认，离线） / 腾讯云 ASR（可选）**
  - 云端：新增 `voice/cloud_asr.rs`，实现腾讯云「一句话识别」`SentenceRecognition` 的 TC3-HMAC-SHA256 签名直连（`ureq` + rustls），参数名 `EngSerViceType=16k_zh`、`SourceType=1`、`VoiceFormat=wav`；音频先按 **55 秒**切段（单句上限 60 秒 / 上传大小限制）逐段识别再拼接；WAV 解析/切片/重封头为纯 Rust 实现。
  - 配置：`get_asr_config` / `set_asr_config` 读写 `config.json`（`asrEngine`、`tencentSecretId`、`tencentSecretKey`、`tencentRegion`、`tencentEngineType`）；SecretKey 只写不回显（前端只拿 `hasSecretKey`）；默认 `local`，不填密钥全程离线。
  - 设置弹窗新增：引擎单选（本地 / 腾讯云）、SecretId、SecretKey（留空保持）、Region；切到腾讯云时显示 55 秒切段说明与密钥获取/费用/出网提示。
- **会话转写升级**：`transcribe_session` 优先用带声 `video.mp4` 的音轨（与画面同起点，`micLeadMs` 不再需要），无带声音轨时回退 `mic.wav`；云端引擎按标记区间分别识别（每段内再 55 秒切段），本地引擎仍用 whisper token 级 offsets 切分；`transcribe_session` 新增可选 `engine` 参数。
- **依赖**：`ureq 2`（default-features=false, features=["tls"]）、`sha2 0.10`、`hmac 0.12`（MIT/Apache-2.0，与 MIT 兼容）。
- **测试**：新增 6 项（WAV 解析/切片往返、HMAC-SHA256 对 RFC 4231 向量、TC3 签名格式、片段拼接、引擎解析、ffmpeg 时长解析）→ 后端共 **40 passed**。
- **未验证**：带声 mp4、任意音视频转文字、腾讯云 ASR 真实请求均需你在本机用真实录屏与密钥验收（本环境无音频设备/未联网调用付费接口）。


## 0.4.1（按本机试用反馈修复）

- **whisper 配置更难懂 → 自动探测 + 3 步说明 + 明确“转写才需要”**
  - `check_whisper` 新增 `suggestedBin` / `suggestedModel`：自动在 exe 同目录（含 `whisper/`、`resources/whisper/`、`bin/`、`models/`）、开发目录 `bin/whisper/`、`%USERPROFILE%\whisper.cpp\...` 找 `whisper-cli.exe` 与 `ggml-base.bin` 等模型，找到就由前端自动填入并保存；设置里新增「自动查找常见位置」按钮与 3 步下载/填写说明
  - 设置与文案明确：**录屏、打标记、导出《录屏说明》不需要 whisper**；只有「录音转写 / 分段转写」需要
  - `transcribe_session` 在两个路径留空时也走自动探测
- **导出《录屏说明》一直“等待中” → 分步进度 + 20 秒超时 + 重命令移出主线程**
  - 旧导出弹窗改为三步明细（检查画布 → 保存 PNG → 写入 md），每步都有 20 秒超时并给出人话错误提示，不再无限等待
  - 导出不再走“整条保存+入库+刷新历史”重链路；画布保存后的入库/缩略图改为后台执行
  - `export_session` / `save_canvas_png` / `read_image_base64` / `capture_full_base64` / `save_asset` / `list_assets` 等改为 `#[tauri::command(async)]`（线程池执行），不再阻塞主线程 IPC
- **项目看板与 nodes.json 和 0.4 实际不符 → 同步**
  - 看板由硬编码的 3/12 更新为 11/12：N1–N10、N12 已完成（列出对应 Q1–Q11 交付），仅 N11（真机性能/多屏 DPI/500 张压力）如实保留 pending
  - `nodes.json` 同步：`progress` 11/12，对应节点 status 更新；测试计数从 15/33 更新为 34/34
- 后端测试新增：`test_check_whisper_explicit_path_and_auto_detect`

## 0.4.0（对标融合：Q1–Q11 全部落地）

> 对标 DefuSnap（MIT）与 screen-annotation（GPL-3.0-only，仅参考功能、未复制代码）。所有新功能均为独立实现；无 GPL 依赖。

### Q1 历史库 SQLite + 真实缩略图
- 新增 `store/db.rs`：`rusqlite 0.32 (bundled)`，数据库 `history/history.db`（`assets` 表，`created_at` 索引）
- 保存时生成 320px 等比 JPEG 缩略图（`image` `JpegEncoder` q80）存入 `history/thumbs/`
- 旧 `index.json` 启动时自动迁移并重命名 `index.json.migrated`；超 500 张淘汰最旧；删除/清空同时删文件；启动清理孤儿文件
- 单测 3 项（增删查清+真实缩略图、迁移一次、清空删文件与孤儿清理）

### Q2/Q3 覆盖层框选截屏 + 可配置全局热键
- 新增 `capture/overlay.rs`：光标所在显示器画面冻结到内存（PNG data URL + `RgbaImage`），动态建透明置顶 `overlay` 窗口；命令 `open_overlay` `overlay_payload` `crop_frozen` `close_overlay` `overlay_status`
- `App.vue` 按窗口 label 分流：`main` / `tray` / `overlay`；覆盖层支持拖动框选、移动选区、放大镜像素格、实时像素尺寸、方向键 1px（Shift 10px）、Enter 确认、Esc 取消；确认后 `emitTo("main","overlay-cropped")` 直接进画布
- `platform.rs`：`parse_hotkey` 解析并规范化组合键；`set_hotkey` 通过 `PostThreadMessageW` 让热键线程重注册，冲突回滚旧键并返回错误；配置持久化到 `config.json`；命令 `get_hotkey_status` `get_hotkey_info` `set_hotkey`；前端设置里可录制新热键

### Q4 长截图自动滚动采集
- 新增 `capture/autoscroll.rs`：`auto_scroll_step` 向前台窗口 `PostMessageW(WM_MOUSEWHEEL / WM_MOUSEHWHEEL)`
- `capture/screen.rs` 新增 `files_same`（逐字节比较，去重帧）
- 前端 `startLongCapture` 重写：最小化 → 首屏 → 循环「滚动 → 等待 520ms → 抓帧 → 去重」→ 连续 3 次相同提前结束，上限 12 屏

### Q5 浮动批次托盘
- 新增 `store/batch.rs`：`batch/items/` 独立副本 + `batch.json` 保序 + `batch/thumbs/`；命令 `list_batch` `add_batch_item` `remove_batch_item` `clear_batch`
- `Save` 后自动入批并弹出托盘（`show_tray`，主屏右上角 340×300 置顶无边框）；新增 `components/TrayPanel.vue`（总数/最近 2 张/预览左右切/复制/定位/删除/清空）

### Q6 录屏：屏幕视频 + 系统声 + 麦克风分轨
- 新增 `recording.rs`：`ffmpeg -f gdigrab desktop -c:v libx264 -preset ultrafast -crf 26 -pix_fmt yuv420p` 录 mp4（stdin 发 `q` 优雅停止）；系统声 `wasapi 0.24` loopback 线程写 float32 `system.wav`；麦克风仍由 WebView 采集经 `save_audio_wav_in` 存 `mic.wav`
- 会话目录 `recordings/rec_<ts>/`：`video.mp4` `system.wav` `mic.wav` `session.json`
- 托盘菜单新增「停止录屏」；`stop_recording_and_emit` 广播 `recording-stopped`；前端录屏面板显示时长、三轨路径、结果提示

### Q7 整批拖出（DoDragDrop + CF_HDROP）
- 新增 `drag_out.rs`：自行实现 `IDataObject`（只提供 `CF_HDROP`/`TYMED_HGLOBAL`，`GetData` 返回 `GlobalAlloc` 副本）与 `IDropSource`；`DoDragDrop` 只允许 `DROPEFFECT_COPY`
- 命令 `drag_out_batch`（`ids` 缺省为整批，顺序按 `batch.json`）；`TrayPanel` 增加「拖出整批」/卡片「拖」/预览「拖出此图」按住即拖
- 单测：`pack_hdrop` 产出的 `DROPFILES`+UTF-16 路径可被 `DragQueryFileW` 正确读出（含中文路径）

### Q8/Q9/Q10 录制中标记 → 分段转写 → 《录屏说明》导出
- 新增 `session_notes.rs`：`add_mark`（全帧 PNG + 外扩 48px 的 320px 缩略图 + `timeSec`，落 `marks.json`）；托盘右键「打标记（录制中）」触发并广播 `mark-added`/`tray-toast`
- 标记清单：`list_marks` `update_mark_text` `merge_mark` `delete_mark`；`transcribe_session` 调 `whisper-cli -ojf`，token 级 offsets 按标记时间切分（含 `micLeadMs`=0 偏移；无标记全文归「录屏口述」），识别文字只回填空标记并写 `intro.txt`/`transcript.txt`
- `export_recording_notes`：`exports/录屏说明_<id>/shots/mark_NN.*` + `录屏说明.md`（相对路径、每段起止时间、讲解文字、可选附 `video.mp4`）
- 前端「录屏讲解」面板：标记列表（缩略图/序号/时间/改文字/并入上一条/删除）、「分段转写」「附 video.mp4」「导出《录屏说明》」、打开导出目录、复制 Markdown、Markdown 预览

### Q11 收尾
- 版本号统一为 `0.4.0`（`package.json` / `src-tauri/tauri.conf.json` / `src-tauri/Cargo.toml` / 界面徽标）
- `README.md` 重写、本文件补 0.4.0 段；`docs/P0-P1合并排期.md` 追加执行状态表

### 验证与未验证
- 验证：`cargo test` 33/33 通过；`pnpm build` 通过；release 构建与 NSIS 安装包重打成功
- 未验证（环境无法交互）：覆盖层框选、自动滚动、托盘拖出、真实录屏、whisper 分段转写与导出均未做真人操作；详见 `docs/本机实测清单.md`

## 0.3.0（横向拼接 / 1px 微调 / 缺口高亮 / 长图编辑器 / NSIS 安装包）

### 新增（真实接线，非占位）
- 后端 `capture/longshot.rs`：
  - 横向拼接 `find_overlap_horizontal` + `Direction::Horizontal`；`stitch_with_adjust` 统一竖/横拼接并支持逐拼缝 `adjusts[i]` 手动像素增量（钳制在合法范围）
  - 逐拼缝 `SeamInfo`（坐标 pos、自动重叠 autoOverlap、实际重叠 overlap、疑似 suspect=自动重叠<8px）
  - 缺口检测 `detect_transparent_gaps`（补底前扫描透明未覆盖区，按行带合并为矩形）；疑似漏滚拼缝带 `seam_gap_band`；`fill_gaps` 升级为左/上 + 右/下全向回填 + 深灰兜底
  - `stitch_files` 新参数 `direction` / `adjusts` / `save`（微调预览 `save=false` 不产生中间文件）；解码图按路径缓存，方向键微调响应更快
  - 新增单测 6 项：横向 20 组、手动 1px 微调（竖/横/钳制）、缺口检测与补齐、全向 fill_gaps、两个失败用例（重复网格/空白页）手动微调恢复真值、`save=false` 不落盘
- 前端「长截图」工作台（`Workbench.vue`）：
  - 「竖向 ↓ / 横向 →」拼接方向切换，切换即有结果时自动重拼
  - 拼缝微调栏：上一处/下一处拼缝、±1px / ±10px 按钮、实际/自动/手动增量显示、疑似提示；键盘 `↑`/`←` 加大重叠、`↓`/`→` 减小重叠（1px，Shift 10px）、`[` `]` 切拼缝；防抖 + 请求序号丢弃过期结果
  - 缺口高亮到 UI：透明未覆盖区斜纹框、疑似漏滚红色虚线带、拼缝带（选中蓝色高亮）、图例与缺口统计
  - 长图编辑器：适应宽度 / ± 缩放 / Ctrl+滚轮 / `+` `-` `0`；按住拖动平移；拖框裁剪（实时像素尺寸、确认裁剪写入磁盘并更新结果）
  - 保存长图 / 打开所在文件夹 / 送入画布（微调预览会先落盘再入库）
- NSIS 安装包：`pnpm tauri build --bundles nsis` 成功产出 `截屏标注工具_0.1.0_x64-setup.exe`（6.70MB）

### 验证
- `cargo test` **21/21 通过**；`pnpm build` 通过；NSIS 构建成功；release exe 内嵌新前端（`index-USvHCSld.js`）并冒烟截图确认界面完整、全局热键 ✓

### 未完成 / 待真机
- N7「三类页面各一张成品长图」需用户在真实滚动页面生成确认（台账 N7 保持 pending）
- 历史库仍为 JSON 索引；真机多 DPI/双屏/500 张压力/真实录音转写样本待用户本机验证

## 0.2.1（托盘 / 全局热键 / 框选截屏）

### 新增（真实接线，非占位）
- 系统托盘：`platform::setup_tray` 建托盘图标与菜单（显示主窗口 / 截屏（Alt+A） / 退出）；左键恢复主窗口；关闭主窗口改为隐藏到托盘，托盘「退出」才真正退出（`on_window_event` 拦截 CloseRequested）
- 全局热键：`platform::start_hotkey_listener` 用 Win32 `RegisterHotKey` 注册 `Alt+A`（独立消息线程 `GetMessageW` 收 `WM_HOTKEY`）；注册失败不阻断启动，新增 `get_hotkey_status` 命令，前端状态栏与设置页显示真实注册状态（截图中可见「Alt+A 全局热键 ✓」）
- 热键触发流程：先隐藏主窗口 → 截全屏 → 前端弹出「框选截屏」预览 → 拖动框选确认后裁剪进画布 → 主窗口恢复前台，避免把自身窗口截进图里
- 框选截屏：工具栏新增「框选截屏」按钮，全屏预览弹窗支持拖动框选、实时显示选区自然像素尺寸、取消 / 截取整屏 / 确认框选
- Cargo 依赖：`tauri` 启用 `tray-icon` feature；新增 `windows 0.62`（`Win32_UI_Input_KeyboardAndMouse`、`Win32_UI_WindowsAndMessaging`）

### 验证
- `pnpm build`（vue-tsc + Vite）通过
- `cargo test` 15/15 通过
- release 构建成功并冒烟截图：界面完整，状态栏显示 `Alt+A 全局热键 ✓`
- 便携版 zip 打包并生成 SHA-256 校验值

### 未完成（如实记录）
- NSIS 安装包：NSIS 工具包下载源在本会话网络下 502/超时，未产出安装包（仅便携版）
- 横向拼接、手动 1px 微调、真实录音转写样本、真机多 DPI/双屏/500 张压力仍待用户本机验证
- 开机自启读取 `reg.exe` 在当前自动化沙箱中被安全策略拦截（真实桌面环境不受此限制）

## 0.2.0（全功能版 · 台账 3/12）

### 新增（真实接线，非占位）
- 批注工具全部落地：画笔/直线/矩形/圆/箭头/文字（点击弹窗输入）/马赛克（16px 平均色）/贴画/裁剪；拖动实时预览；撤销与重做各 50 步（含裁剪的尺寸恢复）
- 复制到系统剪贴板：新增 `copy_image_to_clipboard`（临时 PNG → PowerShell STA `Clipboard.SetImage`），不再依赖 WebView 剪贴板权限
- 历史库真实界面：真实缩略图、打开继续标注、单删/清空（confirm 确认并同步删磁盘文件）、500 张淘汰、启动孤儿清理（修复误删 index.json 的 bug）
- 长截图：连续抓屏 8 屏（自动最小化/恢复）+ 手动抓一屏 + `stitch_files` 竖向拼接 + 预览 + 送入画布；20 组拼缝测试通过
- 录音转写：WebAudio 真实采集麦克风 → 重采样 16k WAV → `save_audio_wav` 落盘 → `whisper-cli.exe -oj -of` 子进程转写，兼容 offsets(毫秒)/t0t1(厘秒) 两种 JSON；`check_whisper` 真实检测；未配置时明确提示不伪造
- 导出：`export_session` 把引用截图真实复制到 `shots/` 并写 `录屏说明.md`（相对路径），弹窗展示真实结果与路径，可复制全文；缺图明确提示
- 设置：真实目录显示与打开、whisper 路径、开机自启真写 HKCU Run 注册表项
- 应用内快捷键：Alt+A / Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z / Ctrl+C / Ctrl+S / Esc
- 窗口标题栏按钮（最小化/最大化/关闭）真实可用；新增 `capabilities/default.json` 权限；启动重置 WebView 缩放为 100%
- 应用目录统一由 `app_info.rs` 提供；新增 `read_image_base64`、`open_folder`

### 修复
- `store::db::clean_orphans` 会误删历史索引 `index.json`，已跳过索引文件且只清理图片
- 长截图 3 屏场景测试期望值写错（应为 400-30=370），代码正确
- 验证脚本改为 Per-Monitor DPI 感知，避免高 DPI 下 PrintWindow 截到残缺窗口

### 验证
- `vue-tsc --noEmit && vite build` 通过
- `cargo test` 15/15 通过（含真截屏、真写盘、20 组拼缝、3 屏链、导出复制、转写解析）
- release 构建成功；窗口冒烟截图确认完整界面（1194×658 客户区；本会话虚屏下检测为主屏 1920×1080 报告值）

### 未完成（如实记录）
- 全局热键、系统托盘、框选截屏主流程 UI、横向拼接、手动 1px 微调、NSIS 安装包（下载 nsis-3.13.zip 超时）、SQLite 历史库（当前 JSON 索引）
- 真机三档 DPI/双屏/500 张压力/真实录音转写样本需用户本机执行

## 0.1.0（开发中 · 进度 1/12）

- N1 任务清单、Tauri v2 骨架、截屏/框选命令、批注原型接真工程、真实截屏→马赛克→存图链路、GNU 工具链构建脚本、MIT LICENSE
