<img src="src-tauri/icons/128x128.png" width="88" align="right" alt="米娜" />

# MINA

**MINA 是一个由模型提供商驱动的桌面对话 Agent。** 在设置里连接云端模型，或连接独立运行的
本机 MIMI / Ollama / LM Studio，即可在同一个窗口里完成流式对话、图片/视频生成与语音回复。
MINA 自己只负责对话与配置，不启动、停止或管理任何本地推理引擎。

简体中文 | [English](README.en.md)

## 核心能力

### 模型提供商

「设置 → 模型提供商」是 MINA 的唯一模型接入入口，可同时保存并切换多个服务：

- 支持 **OpenAI 兼容**与 **Anthropic Messages** 两种协议。
- 内置 **本机 MIMI**、OpenAI、Anthropic、DeepSeek、OpenRouter、Gemini、Ollama、
  LM Studio、硅基流动与自定义模板。
- **本机 MIMI** 默认连接 `http://127.0.0.1:9000/v1`，用于对话界面所连接的、你自己单独
  运行起来的 mimi 服务；MINA 只发 HTTP 请求，不会启动、停止或托管它。
- 可填写 Base URL、API Key、额外请求头，并控制是否发送扩展采样参数；可启用、停用或
  删除提供商。
- 支持测试连接、从 `/models` 拉取模型列表、手动新增和编辑模型。
- 每个模型可配置对话、视觉、工具调用、推理、语音、音频、生图、视频等能力，以及上下文
  窗口和最大输出。
- 可设置 **对话 / 语音 / 图像 / 视频** 四类全局默认角色，分别决定新对话、语音回复与
  朗读、形象照/生图、视频生成优先使用哪个提供商模型。

### 对话页体验

- 流式输出、思考块、Markdown 与代码块；支持图片输入（最多 4 张）及截图粘贴。
- 输入框底部一体化选择模型与思考等级；支持每轮生成参数和身份切换。
- 对话历史收在对话页：搜索、置顶、重命名、删除；首轮对话后自动生成简短标题。
- 会话可归属到工作区，用于整理不同项目或主题的对话。
- 语音回复模式会把最终正文按句合成为语音并连续播放；每条回复也可单独朗读或停止。
- 模型可通过工具调用生成图片、视频与语音；这些生成能力全部走当前配置的提供商模型，
  结果直接出现在对话里。
- 模型还可调用本地工具直接读写你电脑上的文本文件、浏览目录并执行 bash 命令
  （`read_text_file` / `write_text_file` / `list_directory` / `run_shell_command`）：
  小说、报告等成品可直接保存为文件，封面插画由 `generate_images` 生成并可存入作品目录；
  文件与命令都带超时、大小与输出上限等机械边界。

### 身份与声音

- 身份预设只内置 **米娜娘**（`mina-official`），不附带其他示例身份；她与同名默认声音
  首次启动即选中，且不可删除。
- 可编辑、复制、恢复米娜娘的默认设定，也可创建自己的自定义身份与音色。
- 身份可配置 System Prompt、思考覆盖和采样参数；支持为角色保存参考形象照、固定形象
  seed，并通过配置的图像提供商生成定妆照。
- 音色描述会作为语音提供商 TTS 的指令或参数；设置页可直接试听，语音回复、朗读和
  `generate_speech` 共用默认音色。

### omp 编码 Agent

- 首次进入设置页的「编码 Agent」分区时，MINA 会按候选顺序探测
  `~/.local/bin/omp`、`/opt/homebrew/bin/omp`、`/usr/local/bin/omp`、`~/.bun/bin/omp`
  （运行 `--version`），显示版本与路径，也可以手动重新检测。
- 未检测到 omp 时，点击「安装 omp」会运行官方安装器（https://omp.sh/install，安装到
  `~/.local/bin/omp`）；这是一次性动作，仅在用户触发时执行。
- 「检查更新」与「更新」委托给 omp 自带更新器（`omp update --check` / `omp update`），
  输出显示在该分区内；MINA 不做后台自动更新。omp 的更新器会为由其他宿主（例如 Tern）
  托管的安装让路，因此同一二进制在任何时刻只有一个写入者。新版本在下次启动 omp 时生效，
  运行中的会话不受影响。安装、检查更新与更新在 MINA 内应用级互斥，切换页面不会放行
  第二个写入者。
- omp 的模型登录由 omp 自己负责：在终端运行 `omp` 后使用 `/login`，与 MINA 的模型提供商
  设置无关。
- 对话可切换到「code」编码引擎：侧边栏顶部有 Mina / code 切换，两种模式的会话完全独立——
  code 侧边栏按归属项目分组平铺 omp 会话（新对话挂在选中的项目组下），Mina 会话与项目
  无关；omp 以 ACP 子进程（`omp acp`）在选定项目内运行，回复、工具调用与权限请求都在
  对话内渲染，停止按钮取消本轮。两种模式的输入框样式一致，语音与身份为 Mina 专属。
  omp 会话与 MINA 的模型提供商设置无关。
- omp 请求执行敏感操作时，对话内弹出权限对话框，选项由 omp 提供（允许一次、始终允许、
  拒绝等）。

### 设置

设置页只保留与 Provider-backed Agent 相关的七个分区：

- **模型提供商**：服务连接、模型能力与四类全局默认角色。
- **通用**：日间/夜间、界面字号、主题色，以及登录项和菜单栏图标等偏好。
- **对话**：温度、Top P、Top K、Min P、惩罚项、最大输出、思考等级与系统提示。
- **语音**：音色预设、描述、试听和默认音色。
- **身份预设**：默认身份、内置与自定义身份、形象档案。
- **编码 Agent**：omp 探测、一键安装与委托更新。
- **关于**：版本、支持目录与运行环境信息。

默认主题色是米娜紫罗兰 `#7c3aed`；`⌘K` 打开命令面板，`⌘1` 返回对话，`⌘N` 新建对话，
`⌘,` 打开设置。

## 产品边界

MINA 的职责是**作为对话 Agent 连接模型提供商**，因此以下能力不属于 MINA：

- 不启动、停止、安装、更新或管理任何本地推理引擎；
- 不对外部 CLI（如 omp）做后台自动更新，也不托管其模型配置；omp 支持仅限探测、一次性
  安装与委托更新；
- 不提供模型下载中心、权重管理、共享权重或本地模型目录管理；
- 不提供概览、画廊、日志页；
- 不在 MINA 内部托管本机网关或控制接口，也不提供随应用发布的本地 API、CLI 或 MCP。

要使用本机模型，请独立运行 MIMI、Ollama 或 LM Studio，再在 MINA 的「模型提供商」里
添加对应模板。以 MIMI 为例：先启动 mimi，使其监听 `http://127.0.0.1:9000/v1`，然后在
MINA 选择「本机 MIMI」模板并测试连接。对话、语音、图像和视频请求都走同一个 MIMI
网关地址，由 MIMI 自己按模型能力准备对应的辅助引擎。关闭 mimi 后，MINA 的该提供商连接也会失败。

旧版本内部遗留的引擎、下载、概览、画廊、日志、网关或 CLI 相关模块如果仍存在于源码中，
仅用于迁移期间的代码兼容，不再注册为界面、Tauri 命令或对外产品能力。

## 官方形象

<img src="docs/assets/mascot/mina-chibi.jpg" width="120" align="right" alt="米娜娘" />

**米娜娘（MINA）** 是 MINA 对话 Agent 的官方看板猫娘：月光白渐变薰衣草紫长发、左刘海
四角星芒发卡、紫罗兰女仆裙与星芒吊坠。她温柔俏皮，也会认真对接配置好的模型提供商；
知道 MINA 只连接云端或独立运行的本机 mimi，不管理本地引擎。

默认身份与默认声音均为内置 `mina-official`，初始即选中且不可删除；她是身份预设中唯一
内置的角色。主视觉概念图会作为默认形象照并参与相似形象生成。完整设定、三视图、声音指令与
System Prompt 见 [docs/mascot.md](docs/mascot.md)。

<br clear="right" />

## 系统要求

| | |
| --- | --- |
| 芯片 | Apple Silicon（M 系列） |
| 系统 | macOS 12.0 或更高 |
| 模型服务 | 至少配置一个可访问的模型提供商；使用「本机 MIMI」时需另行启动 mimi |

MINA 不附带推理引擎，也不在本地保存或下载模型权重。使用云端服务时，对话内容会按提供商
配置发送到该服务；使用本机 MIMI、Ollama 或 LM Studio 时，请求发往你配置的本机地址。

## 构建与安装

仓库不预设公开下载链接，可从源码构建：

```bash
npm install
make dev       # Tauri 开发窗口
make app       # 生成 release .app，位于 src-tauri/target/release/bundle/macos/MINA.app
make install   # 构建并安装到 /Applications/MINA.app
```

本地构建使用 ad-hoc 签名，未经过 Apple 公证。首次打开若被 Gatekeeper 拦截，可在 Finder
中右键 `MINA.app` →「打开」，或前往「系统设置 → 隐私与安全性」选择「仍要打开」。

## 快速开始

### 连接云端模型

1. 打开「设置 → 模型提供商」，点击「添加提供商」并选择 OpenAI、Anthropic、DeepSeek、
   OpenRouter、Gemini 或硅基流动等模板。
2. 填入 Base URL 与 API Key，保存提供商，然后测试连接或点击「拉取模型」。
3. 在「全局默认角色」中把某个模型设为对话默认模型；也可以回到对话页在输入框底部选择。

### 连接独立运行的本机 MIMI

1. 在 MINA 之外单独启动 mimi，确保其网关监听在 `http://127.0.0.1:9000/v1`。
2. 在 MINA 打开「设置 → 模型提供商」，选择「本机 MIMI」模板；该模板默认不需要 API Key。
3. 保存后测试连接并拉取模型，把所需模型设为对话默认或直接在对话页选择。

MINA 不会替用户启动或停止 mimi。若 mimi 没有运行，连接测试会失败；先启动 mimi 再重试。
Ollama 与 LM Studio 同理：先独立启动服务，再在 MINA 配置对应模板。

## 数据与隐私

| 内容 | 位置 |
| --- | --- |
| 设置、会话历史、工作区、身份与音色 | `~/Library/Application Support/MINA` |
| 模型提供商配置与 API Key | `.../MINA/providers.json`（原子写，权限 `0600`） |
| 米娜娘默认形象照 | `.../MINA/identity-images/mina-key-visual.jpg` |
| 生成的图片 / 视频 / 语音 | `.../MINA/images`、`.../MINA/videos`、`.../MINA/audio` |
| 粘贴与参考图片 | `.../MINA/pasted-images`、`.../MINA/identity-images` |

API Key 由 Rust 后端保存，界面快照只返回是否已配置及脱敏提示，不回传明文。编辑提供商时
留空会保持现有密钥，只有显式开启「清除已存密钥」才会删除。日志与错误消息同样不得包含
完整密钥。

## 开发

```bash
npm install
npm run build
cd src-tauri && cargo test
```

应用层是 Tauri 2：`src/` 是 React + TypeScript + Tailwind 界面，`src-tauri/` 是 Rust
核心（提供商、对话、身份、声音、媒体生成、工作区与设置持久化）。目录、数据流与安全边界
见 [docs/architecture.md](docs/architecture.md)，提供商与角色配置见
[docs/model-settings.md](docs/model-settings.md)，发版流程见 [docs/release.md](docs/release.md)。

## 许可

[MIT](LICENSE) © 2026 wangzhuo
