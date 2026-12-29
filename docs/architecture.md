# 架构

MINA 是一个 **Provider-backed 桌面对话 Agent**，使用 Tauri 2、React 与 Rust 构建。
模型推理全部来自用户在「设置 → 模型提供商」中配置的服务；MINA 自身负责提供商连接、
对话编排、身份与声音、生成工具、本地会话持久化和配置界面。它不启动本地推理引擎，
不下载模型，也不监听本机网关或控制端口。

## 产品表面

顶层只有三个页面：

- **对话**：欢迎空态、消息流、会话历史、工作区、模型/思考选择、身份切换、语音回复、
  图片/视频/语音生成与输入框（支持拖放图片、文件与文字）。
- **资源**：汇总对话生成的图片与视频，提供搜索、筛选、排序、打开、在访达中显示与
  删除；18+ 内容自动打标并默认打码。
- **设置**：模型提供商、通用、对话、语音、身份预设、编码 Agent（omp）、关于七个分区。

顶栏为「对话 / 资源 / 设置」三页签；`⌘K` 打开命令面板，`⌘1` 返回对话，`⌘2` 进入资源，
`⌘N` 新建对话，`⌘,` 打开设置。
旧版本的引擎、模型广场、概览、画廊、日志、本机接口与 CLI 不再出现在
任何导航或产品文档中。

## 层次

| 层 | 位置 | 职责 |
| --- | --- | --- |
| 界面 | `src/` | 对话页、设置页、设计系统、Markdown、模型与思考选择器、切换动画 |
| 外壳 | `src-tauri/src/lib.rs`、`main.rs` | 窗口、托盘、命令注册与事件总线 |
| 状态 | `src-tauri/src/state.rs` | 应用快照、提供商与聊天状态、事件同步 |
| 核心 | `src-tauri/src/providers.rs`、`chat.rs`、`personas.rs`、`voices.rs` 等 | 提供商、对话、身份、声音、媒体生成、工作区与设置 |
| 前端桥 | `src/lib/api.ts`、`src/store.ts` | 类型安全的 Tauri invoke/event 封装与 zustand 状态 |

依赖方向是单向的：界面 → Tauri 命令 → Rust 核心。核心模块不依赖界面，可以在
`cargo test` 里无窗口、无真实网络运行。

## 核心模块

```
src/
  pages/
    Chat.tsx          对话页：消息、历史、工作区、语音/视频模式
    Resources.tsx     资源目录页：搜索筛选排序、打开/显示/删除、18+ 徽标与打码
    Settings.tsx      设置壳与通用/对话/语音/身份/关于分区
    Providers.tsx     模型提供商列表、编辑器、连接测试、默认角色
  components/         消息、Markdown、模型思考选择器、身份/音色编辑器、弹窗
  lib/                Tauri 桥、类型、主题色、默认身份/声音常量、格式化
  store.ts            快照、流式增量、事件与提示
src-tauri/src/
  providers.rs        提供商存储、模板、协议适配、/models、测试与默认角色
  chat.rs             会话线程、消息、SSE 会话循环、工具轮次、标题与持久化
  personas.rs         内置/自定义身份、米娜娘默认值、形象档案与工具
  voices.rs           内置/自定义音色、米娜娘默认音色与语音工具
  omp.rs              omp CLI 探测、一次性安装与委托更新（编码 Agent）
  tts.rs              提供商语音合成、语音回复分句与默认语音解析
  images.rs           提供商图像生成、形象照参考与媒体落盘
  videos.rs           提供商视频生成与结果落盘
  audio.rs            本机 WAV 自动播放队列
  workspaces.rs       工作区列表与对话归属
  settings.rs         设置模型、主题/语音默认值与兼容迁移
  paths.rs            支持目录、媒体目录与配置路径的唯一来源
  state.rs            快照装配、提供商/身份/音色存储与事件
  commands.rs         暴露给前端的 Tauri 命令
```

仓库中可能仍保留旧版本的引擎、下载、网关、概览或 CLI 内部模块以降低迁移风险。它们
不再注册到 `lib.rs` 的 Tauri 命令表、不再被界面导航或调用，也不作为配置/磁盘契约。
新功能不要依赖这些遗留模块。

## 提供商层

模型提供商是 MINA 唯一的模型入口，核心职责集中在 `providers.rs`：

1. **持久化。** `ProviderStore` 读写
   `~/Library/Application Support/MINA/providers.json`。写入使用临时文件替换的原子写，
   文件与临时文件权限固定为 `0600`。
2. **模板。** 内置本机 MIMI、OpenAI、Anthropic、DeepSeek、OpenRouter、Google Gemini、
   Ollama、LM Studio、硅基流动与自定义模板。模板填写默认协议和 Base URL，用户仍可修改
   协议（OpenAI 兼容 / Anthropic Messages）、地址、名称与请求头。
3. **凭据边界。** 持久化结构包含 API Key；`ProviderView` 只暴露 `hasApiKey` 与脱敏
   `apiKeyHint`。编辑时留空保持旧密钥，只有 `clearApiKey` 明确为真才删除；错误信息在返回
   前还需按密钥值脱敏。
4. **协议适配。** OpenAI 兼容与 Anthropic 的鉴权头、URL 拼接、请求体转换、流式事件、
   工具调用和错误形状都在后端归一化。对话、图像、语音、视频和 `/models` 都从解析后的
   `ResolvedModel` 取协议与 Base URL。
5. **模型能力。** 每个提供商模型保存 `capabilities`、`contextWindow` 与
   `maxOutputTokens`。能力包括 `chat`、`vision`、`tool-use`、`reasoning`、`speech`、
   `audio`、`image`、`video`，决定模型能进入哪些入口。
6. **全局默认角色。** `ProviderDefaults` 保存 `chat`、`speech`、`image`、`video` 四类
   `(providerId, modelId)`。停用或删除提供商会清理对应默认项，避免悬空引用。

「本机 MIMI」是一条普通外部提供商记录：默认协议为 OpenAI 兼容，Base URL 为
`http://127.0.0.1:9000/v1`，默认不要求 API Key。它让 MINA 连接用户独立运行在
`127.0.0.1:9000` 的 mimi。对话、语音、图像和视频请求都由同一个 MIMI 网关提供，
MINA 不识别任何本机引擎端口，也不会探测进程、拉起 mimi、停止 mimi 或代替 mimi 监听端口。

## 数据流

1. 启动时 `AppState` 从 `~/Library/Application Support/MINA` 读取设置、提供商、身份、
   音色、会话与工作区；不启动推理引擎，不打开监听端口。
2. 界面通过 `invoke` 读取快照并触发动作；核心在状态变化时发 Tauri 事件，前端 store
   按字段更新，避免无关重绘。
3. 发送消息时，对话层解析当前提供商与模型，由 `providers.rs` 组装请求并读取 SSE；
   正文、思考、工具调用与用量被转换为统一的 `chat://delta`、`chat://tool`、
   `chat://done` 等事件。
4. 需要工具时，对话层在同一轮里执行 `generate_images`、`generate_speech`、视频生成与
   身份/音色工具，再把结果回填为工具消息；媒体请求同样按模型能力与默认角色选择提供商。
5. 生成的图片、视频和语音保存到支持目录的 `images`、`videos`、`audio`，消息只保存
   当前应用生成的文件路径；附件通过 `pasted-images` 与 `identity-images` 管理。
6. 会话、工作区、身份、音色与设置各自原子落盘；身份预设只内置米娜娘，启动时会恢复她
   与默认音色，并在迁移旧数据时移除历史示例身份、保留自定义身份；默认形象照内嵌在应用
   中并同步到 `identity-images/mina-key-visual.jpg`。

## 磁盘布局

| 内容 | 位置 |
| --- | --- |
| 设置 | `~/Library/Application Support/MINA/desktop-settings.json` |
| 模型提供商与 API Key | `.../MINA/providers.json`（原子写，`0600`） |
| 对话历史与活动会话 | `.../MINA/chat-history.json`、`.../MINA/chat-active.json` |
| 工作区 | `.../MINA/workspaces.json` |
| 身份与声音 | `.../MINA/personas.json`、`.../MINA/voices.json` |
| 生成媒体 | `.../MINA/images`、`.../MINA/videos`、`.../MINA/audio` |
| 粘贴图片 / 身份参考图 | `.../MINA/pasted-images`、`.../MINA/identity-images` |
| 内部诊断日志（无日志页） | `~/Library/Logs/MINA` |

这些持久化格式是升级契约；新增字段应提供默认值并继续读取旧文件。提供商凭据只在
`providers.json` 中，不写入设置或聊天历史。

## 安全边界

- **不监听端口。** MINA 是出站 HTTP 客户端；「本机 MIMI」由用户自行运行和暴露。旧版
  网关与控制接口不启动、不注册。
- **密钥只经 Rust 使用。** 前端快照只得到是否配置和脱敏提示；日志、错误与工具结果不得
  输出完整 API Key。额外请求头可能含敏感值，同样不得记录。
- **远端内容不可信。** 提供商 SSE、错误体、工具参数和生成媒体都做大小/数量限制；Markdown
  不执行内联 HTML。媒体文件名由应用生成，不采信远端路径。
- **asset 协议受限于 MINA 与临时目录。** 本地图片通过 Tauri asset scope 读取，作用域是
  `~/Library/Application Support/MINA/**`、`/tmp/**` 与 `/private/tmp/**`。
- **Tauri 命令白名单。** WebView 只能调用 `lib.rs` 注册的命令；遗留模块的命令不注册。
- **外部 CLI 子进程。** 只以绝对路径调用 `/usr/bin/curl`、`/bin/sh` 与探测到的 omp
  二进制；探测只运行 `--version`；更新委托给 `omp update`，不做后台自动更新；命令输出
  截断到 64 KB。安装、检查更新与更新经 `AppState.omp_op` 应用级互斥，切换页面重建组件
  后仍生效；子进程退出后管道最多再宽限 2 秒即中止读取并保留已收集尾部。
- **ACP 桥（`acp.rs`）。** MINA 作为 ACP client 把 `omp acp` 作为子进程拉起，stdio 上跑
  换行分隔的 JSON-RPC 2.0；每个会话一个 omp session，cwd 取会话的工作目录（未绑定项目
  时回退主目录）；client 不广告 fs/terminal 能力（agent 自行读写文件与跑命令）。
  `session/update` 映射到既有 `chat://` 事件通道复用对话渲染；权限请求经 `acp://permission`
  推给前端模态框应答；取消发 `session/cancel`。启动时显式传入 `always-ask` 或 `yolo`，避免
  全局配置覆盖会话选择；`auto` 通过 MINA 私有 `auto_approval.rs` 安装/生成扩展配置，并使用
  当前模型分类器。握手后必须收到 `auto-approval` 命令才继续，否则拒绝启动，防止扩展未加载时
  退化成完全访问。模式切换可通过 `session/resume` 恢复原会话；恢复失败会清除残留并下次新建。
  会话只存内存，应用重启后开新 session。

## 构建与验证

```bash
npm install
npm run build
cd src-tauri && cargo test
make test                     # 前端构建 + Rust 单元测试
make dev                      # Tauri 开发窗口
make app                      # release .app
make install                  # 安装到 /Applications（ad-hoc 签名）
```

`VERSION` 是版本唯一来源；`scripts/check-version.sh` 校验桌面包清单与仍被脚本引用的
遗留清单。发布约定见 [release.md](release.md)，提供商配置见
[model-settings.md](model-settings.md)。
