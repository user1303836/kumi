# 开发者指南

[English](../en/DEVELOPER_GUIDE.md) · 简体中文 · [日本語](../ja/DEVELOPER_GUIDE.md)

本仓库的各部分如何组合在一起、如何开发每个部分，以及如何发布。[测试](TESTING.md)列出了所有测试命令以及 CI 运行的内容。

## 布局

| 文件夹 | 内容 |
| --- | --- |
| `crates/kumi` | 原生的 `kumi` 命令和终端应用（`src/tui/`），以及针对模型或真实 Live、需要主动运行的检查（`examples/`） |
| `crates/kumi-agent` | 代理：循环、会话、与 DAW 无关的核心（HISTORY、计划、位置、FOCUS 视图、工作流）、MCP 客户端，以及所有 DAW 的集成共享的部分 |
| `crates/kumi-types` | 每一层都会用到的类型和设置：DAW 配置与用词、代理与工具之间的契约、错误、位置、系统、版本 |
| `crates/kumi-net` | Kumi 访问网络的方式：遵循系统代理和信任的 HTTP 客户端、请求没有得到回应的原因、只访问公开地址的 Web 客户端，以及模型调用的错误 |
| `crates/kumi-media` | 音频（解码、分析、声音匹配、DSP）、语音输入，以及解码媒体的程序（ffmpeg、yt-dlp、whisper.cpp）和视频的画面、字幕与语音 |
| `crates/kumi-store` | SQLite 数据库，存放 Kumi 在会话间保留的数据，由单线程写入、并行读取 |
| `crates/kumi-genexpr` | GenExpr 解释器，用于测试 Kumi 的 Max for Live 构件以及 Hermes 设备构建的限制与输出级验证；即使在测试中也以优化模式构建 |
| `crates/kumi-layout` | 地图布局（t-SNE），对相同点集保持确定性；即使在测试中也以优化模式构建 |
| `crates/kumi-ai` | 模型客户端：各模型提供方的通信、提供方及其模型、登录、Kumi 自己运行的模型（ONNX Runtime）、每轮的用时，以及如何说明一次失败的调用 |
| `crates/kumi-web` | 网页与视频工具：搜索并阅读网页（页面、PDF、GitHub、Max 补丁），以及观看教程视频，获取其中的讲解、画面和声音 |
| `crates/kumi-library` | 制作人的素材库（学习、搜索、预设、Set、偏好）、插件的格式与角色，以及在磁盘上查找采样；每个 DAW 说明自己的素材库在哪里、如何组织 |
| `crates/kumi-listening` | 聆听：一次聆听测量什么、评判及其检查清单、引擎的各轮、聆听模型及其槽位、风格参考和记谱；播放和渲染由各 DAW 负责 |
| `crates/kumi-design` | 基于一组采样的声音设计（cross、fuse、stack、grow），使用固定种子；即使在测试中也以优化模式构建 |
| `crates/kumi-daw` | DAW 的 crate 交给应用和从应用得到的东西：DAW 的 provider（DAW 是什么，以及其桥接的查找、安装、检查和移除）、doctor 的检查项、首次设置中 DAW 的一侧，以及各步骤所用的小型端口（输出、提问和运行程序） |
| `crates/kumi-common` | 共享的运行时工具，以及与原实现兼容的值处理 |
| `crates/kumi-testkit` | 共享测试支持（检出路径、测试夹具、进程内宿主）；仅作为 dev-dependency，不依赖其他 crate |
| `daws/ableton/kumi-daw-ableton` | Live 的主机端：Live 集成（Set 的观察、修改与 HISTORY、渲染与 Kumi Ears、Hands、素材库与手册）、Max for Live 设备构建器，以及 Live 的 provider（`src/app/`：查找、打开和检查 Live，桥接的安装、更新、回滚和移除，doctor、报告和首次设置中 Live 的部分） |
| `daws/ableton/ableton-mcp-server` | 原生 MCP 桥接、分析工作进程、生命周期、设置、迁移和诊断 |
| `daws/ableton/remote-script` | 桥接的 Remote Script，运行在 Live 内部（`ableton_mcp_remote_script.py`、`AbletonMcpBridge/` 入口、Python 测试） |
| `daws/ableton/live-extension` | Kumi 的 Live 扩展，适用于 Live 12.4 及更高版本，基于 Live 的 Extensions SDK（TypeScript，有自己的 `package.json`） |
| `daws/ableton/protocol` | `ableton-live-v1.operations.json`，桥接与 Remote Script 共用的操作注册表 |
| `scripts` | 发布构建器、迁移打包、Mac 辅助程序的构建、隔离测试运行器，以及 `npm run kumi` 和 `npm run setup` 背后的 `native-kumi.mjs` |
| `daws/own/daw-mcp-server` | Kumi 为 REAPER、Renoise 和 SoundCraft 准备的宿主程序（`daw-mcp-server --daw reaper\|renoise\|soundcraft`）：基于 stdio 的 MCP、修改的日志与撤销、聆听任务、离开期间的变化；其他 MCP 客户端也能使用 |
| `daws/own/kumi-daw-own` | 自有桥接集成（REAPER、Renoise、SoundCraft）在主机端共享的部分：通过 Kumi 自有桥接的集成、修改引擎及其撤销、离开期间的变化、聆听、音频转 MIDI 与分离音轨、即时短语、图示与 FOCUS 视图、保留的脚本、按规格交付，以及各桥接借以查找、安装、检查和移除的 provider（`provider`） |
| `daws/reaper/kumi-daw-reaper` | REAPER 的主机端：通过 Kumi 自有桥接的集成、只有 REAPER 才有的工具（条目的变奏、交付、路由）、它的素材库位置，以及它给 provider 的值（`PROVIDER`） |
| `daws/reaper/reaper-kumi` | Kumi 的 REAPER 扩展（`reaper_kumi`），用 `sdk/` 中附带的 REAPER SDK 头文件构建 |
| `daws/own/daw-bridge` | Kumi 自有桥接（REAPER、Renoise、SoundCraft）共用的部分：回环通信（`kumi-daw/1`）、它的握手与认证、发现、查找 DAW、doctor 的检查，以及桥接文件的生命周期 |
| `daws/renoise` | Kumi 的 Renoise 工具（`com.kumi.Bridge.xrnx`，Lua）及其针对 Renoise API 模拟的测试 |
| `daws/renoise/kumi-daw-renoise` | Renoise 的主机端：通过 Kumi 自有桥接的集成、只有 Renoise 才有的工具（行与乐句的变奏、采样映射、切片、整理即兴录音、叠层碎拍）、它的素材库位置，以及它给 provider 的值（`PROVIDER`） |
| `daws/soundcraft/soundcraft-kumi` | 在 SoundCraft 旁运行的 Kumi 桥接（由 Kumi 的宿主程序启动）：SoundCraft 控制通道客户端及录制向量、启动 SoundCraft，以及 `kumi-daw/1` |
| `daws/soundcraft/kumi-daw-soundcraft` | SoundCraft 的主机端（实验性且只读，仅通过 `--daw soundcraft` 访问）：通过 Kumi 自有桥接的集成及其 `Beside` provider |
| `hermes-plugin` | 作为 Hermes Agent 插件的 Kumi：基于 `kumi serve --stdio` 的独立 Python（仅标准库）、针对夹具运行时的测试，以及 `ui/` 中的 Desktop/仪表板 UI 打包（Hermes 目录只单独安装此文件夹） |
| `plugin-formats` | Kumi 内置的插件预设格式目录与布局 |
| `install.sh`、`install.ps1` | 安装程序 |

这些 crate 共用根目录的 Cargo 工作区；没有 npm 工作区。桥接没有 Kumi 也能工作。这些 crate 移植自的 TypeScript 实现保留在 git 标签 `v1.7.6` 上。

文件夹移动后，`scripts/moves.toml` 会记下它的新位置。在移动之前开始的分支可以用 `python3 scripts/dev.py rebase-moves` 跟上（`--merge` 改为合并 main 而不是变基）：git 会跟随移动的文件夹，分支自己的行中的旧路径会被改写，剩下的问题（冲突、留在旧路径的文件、构建错误）会列出来。

## 各部分如何通信

```text
kumi (crates/kumi, crates/kumi-agent)
  │  MCP over stdio: Kumi starts the bridge as a child process
  ▼
bridge (daws/ableton/ableton-mcp-server)
  │  ableton-loopback/v1: authenticated TCP on 127.0.0.1
  ├──► Remote Script inside Live (daws/ableton/remote-script/)
  │  local channel to the Extension Host
  └──► Kumi's Live extension (daws/ableton/live-extension), Live 12.4+

kumi (crates/kumi, crates/kumi-agent)
  │  MCP over stdio: Kumi starts its host for REAPER, Renoise or SoundCraft
  ▼
host (daws/own/daw-mcp-server --daw reaper|renoise|soundcraft)
  │  kumi-daw/1: authenticated TCP on 127.0.0.1 (daws/own/daw-bridge)
  ├──► Kumi's REAPER extension (daws/reaper/reaper-kumi), in REAPER's UserPlugins
  ├──► Kumi's Renoise tool (daws/renoise), in Renoise's Scripts/Tools
  └──► Kumi's SoundCraft bridge (daws/soundcraft/soundcraft-kumi), beside SoundCraft (experimental, read-only)
```

- Kumi 以 `full` 部署策略启动桥接，并附带一个只包含它所用工具的允许列表（`ABLETON_MCP_TOOL_ALLOW`）。模型直接调用少数几个桥接读取工具（`crates/kumi-agent/src/mcp/allowed_tools.rs` 中的 `MODEL_TOOLS`）；其余的由 Kumi 自己的工具调用。
- 桥接的路由器（`daws/ableton/ableton-mcp-server/src/bridge/router.rs`）把每个操作发送给 Remote Script，或者在只有扩展具备该操作时发送给扩展。当 Live 的 Developer Mode 让 Live 不启动扩展时，桥接可以自己启动 Live 的 Extension Host。
- `kumi bridge` 通过桥接的生命周期命令把桥接安装到 Live 中，之后通过 `Remote Scripts/AbletonMcpBridge/bridge-reference.json` 找到它。

## 环境搭建

需要 Rust、Cargo、Python 3.11 或更高版本，以及 git：

```sh
cargo build --release --locked --workspace --bins
cargo run --release -p kumi --
cargo run --release -p kumi -- bridge --allow-dirty   # 需先关闭 Live
```

`npm run setup` 和 `npm run kumi -- ...` 仍然可用：装有 Cargo 时，它们用 Cargo 构建当前检出的代码；否则交给对应版本的已发布原生版。这些命令、Live 扩展和部分测试需要 Node.js，原生应用本身不需要。

检出与已安装的 Kumi 共用 `~/.kumi`（设置、登录信息、对话、桥接的状态）。`--allow-dirty` 允许 `kumi bridge` 从带有未提交修改的检出中安装桥接。在 Windows 上，如果没有开启开发者模式、也没有使用提升权限的 shell，创建符号链接的测试会跳过或失败；CI 的运行器可以创建符号链接。

## 构建、测试与测量

在仓库根目录运行原生检查。隔离运行器会在临时主目录中用 cargo-nextest 运行全部测试，每个测试一个进程：

```sh
npm ci --prefix crates/kumi-agent/tests/support   # 只需一次：部分测试运行的官方 SDK
cargo build --locked --workspace --all-targets
sh scripts/test-isolated.sh                 # PowerShell: ./scripts/test-isolated.ps1
sh scripts/test-isolated.sh -p kumi-daw-ableton -E 'test(/^hands_transport::/)'
python3 -m unittest discover -s scripts/tests -p 'test_*release.py'
```

性能门槛要用优化后的二进制文件运行，并避开覆盖率统计或其他大型构建。启动基准测试之前，先构建同目录中的分析工作进程：

```sh
cargo build --locked --release -p ableton-mcp-server --bins
cargo run --locked --release -p ableton-mcp-server --bin ableton-mcp-benchmark
```

基准程序输出 JSON 测量结果，超出预算时以非零状态退出。它的内存列统计的是被跟踪的 Rust 分配量，并不是分开的 V8 堆、external 和 ArrayBuffer 测量值。调试构建的计时不能作为发布版性能的依据。

其他测试，以及针对模型和真实 Live、需要主动运行的检查，见[测试](TESTING.md)。

## 开发 Kumi

**一个修改类型**（一种拥有自己的 HISTORY 行和撤销的修改）是 `CHANGES`（`daws/ableton/kumi-daw-ableton/src/changes.rs`）中的一个条目。元数据来自 `assets/changes.json`；摘要位于 `changes/summaries.rs` 和 `changes/more_summaries.rs`。每个条目写明 Kumi 的工具、桥接的 preview 和 apply、一个 family（HISTORY 和 NOW 所绘制的一组固定图形之一）、给模型的描述，以及通俗易懂的摘要。如果较旧的桥接会拒绝它，就给它加上 `since`（它适用的第一个桥接版本，定义在 `bridge_version.rs` 中）；如果 Live 没有办法撤回它，就加上 `permanent`。测试会检查每个修改类型：工具唯一、只凭最简的预览也能得出标题、描述绝不要求模型确认，以及所用的桥接工具仅限宿主使用。在提供它之前，先在真实 Live 上运行它及其撤销（`accept_live` 示例）。

**一个动作**（不是对工程的修改、没有可撤销的内容，比如播放）放在 `actions.rs` 的 `ACTIONS` 中，元数据位于 `assets/actions.json`。

修改评估（`eval_changes` 示例）从桥接的工具目录读取工具 schema，因此工具变化时无需重新生成任何东西。

终端应用的设计和基础见[命令、按键与界面](KUMI_TUI.md#设计说明)。

## 开发桥接

桥接的模块位于 `daws/ableton/ableton-mcp-server/src`（模块 `x` 是 `x.rs`，它的组成部分在 `x/` 中）。

| 模块 | 说明 |
| --- | --- |
| `host` | MCP 分发、严格的工具模式、事务、撤销与恢复 |
| `protocol` | 两个协议版本的 MCP 传输处理（`mcp`、`stdio`）；唯一的工具目录（`tool_catalog`：模式、注解、每个工具所需的能力，以及它的部署策略类别）；Live 的操作注册表（`registry`：注册表及其哈希的加载与验证） |
| `live` | Live 类型与适配器，以及模拟器（其组成部分在 `simulator/` 中） |
| `bridge` | 经过认证的回环客户端（`remote_adapter.rs`）、路由器，以及扩展的通道、启动器和文件夹 |
| `transactions` | 批处理、设备状态、Session MIDI 和发现辅助工具 |
| `analysis` | 在隔离的工作进程中进行音频分析（`runner`、`job_worker`）、响度标准、诊断、调性估计与参考对比 |
| `lifecycle` | 配置与密钥（`delivery`）、安装、升级、回滚、设置、迁移与诊断 |
| `project` | 已保存的工程（`als`）、工程快照与差异（`semantic`、`semantic_diff`）、Live 的库数据库（`library_search`、`sqlite_reader`） |
| `follow_actions` | 可选的 [Willington](WILLINGTON_INTEGRATION.md) Follow Actions |

**契约规则。**

- 传输协议是 `ableton-loopback/v1`：规范 JSON（键排序、负零归一化）、请求和响应上的 HMAC-SHA256、有界的帧和集合、序列号，以及每次 Remote Script 启动时都会改变的 epoch。详情见 `daws/ableton/remote-script/README.md`。
- `daws/ableton/protocol/` 中的注册表是唯一的操作列表。宿主和 Remote Script 各自计算它的哈希，两者必须一致，否则 Live 永远不会连接；有一个宿主测试会运行 Remote Script 的哈希计算，确保两者相等。绝不要把操作名称或哈希复制到其他源文件中。
- 修改通过各有专门用途的操作进行，每个操作都有预览、应用和撤销。唯一的例外是 `python.run`（`live_run_python`），它在 Live 的主线程上运行 Python，唯一的回退方式是 Live 的撤销；它有自己的策略类别 `python`，只有 `full` 配置文件允许使用。
- 桥接内部的 `get(ref)` 是基于固定行的有界序列化器，而不是 Live 对象模型的通用读取器；MCP 读取保持各有专门用途。
- Remote Script 在 Live 的主线程上完成它与 Live 打交道的全部工作：它在 Live 的显示刷新周期内（两次刷新之间借助 Live 自己的计时器）、在限定的时间预算内自己处理套接字。它仅有的其他线程用于写入诊断文件和接收实时 UDP。新的 epoch 会使之前的所有引用和游标失效。Remote Script 无法识别的 Live 结构会被报告为不可用，绝不伪造。
- stdout 只承载 MCP 协议。诊断信息输出到 stderr，且不含请求数据。
- 基于进程的操作使用 `AsyncLiveAdapter`；模拟器仍保留同步方法。兼容性改动要针对这两条路径测试。
- 测试绝不需要正在运行的 Live、某个设备、某台特定的机器或仅限本地的材料。每个新操作都要有测试，包括错误输入和恢复。

**MCP 版本。** 桥接同时支持 `2025-11-25`（先 initialize，再发请求）和 `2026-07-28`（每个请求的 `params._meta` 带有协议版本和客户端能力，另有 `server/discover`）；一个进程只使用其中一种。未知版本返回 `-32022`；错误的元数据返回 `-32602`。新版本的结果带有 `resultType: "complete"`，并且也会在 `structuredContent` 中返回 JSON。新版本没有推送：`live_subscribe` 只在旧版本中可用，新版本的客户端需要轮询。客户端元数据绝不会授予对 Live 的访问权限。请见[规范](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)。

## 开发 Live 扩展

`daws/ableton/live-extension` 使用 TypeScript 编写，用 esbuild 打包，有自己的 `package.json`。它基于 Live 的 Extensions SDK 构建，而这个 SDK 的许可证禁止再分发，所以它不在仓库中：请把一份副本放到仓库根目录的 `vendor/ableton-extensions-sdk-1.0.0-beta.1/`（构建会读取其中的 `package 3/dist/index.cjs`）。在 `daws/ableton/live-extension` 中运行 `npm ci`，然后运行 `npm run build`，它会写出 `dist/extension.js` 及其 `.sha256`；两者都要提交。`npm run typecheck` 同样需要 SDK。没有 SDK 时，构建会停止，已提交的包保持不变；`npm test` 会根据校验和检查这个包。关于 Live 如何运行该扩展的测量数据，见[证据](../evidence/live-extension.md)。

## Willington 的文件

[Willington](WILLINGTON_INTEGRATION.md) 的仓库是私有的：Kumi 只带有它的运行时文件，放在 `vendor/willington/` 中，这个文件夹只在 Willington 更新（见下文）时改变。文件旁边还有 Willington 的许可声明（`LICENSE` 或 `LICENSE.md`；Kumi 的 MIT 许可证不涵盖这些文件）和 `release.json`：

```json
{"schema": "kumi-willington-vendor/v1", "version": "0.4.0", "commit": "<Willington 的 40 位提交>",
 "files": {"WillingtonRuntime/__init__.py": "<SHA-256>", "LICENSE": "<SHA-256>"}}
```

`files` 列出文件夹中除它自身以外的每个文件，文件名须是每个平台的检出都能容纳的：只用 ASCII 字母、数字、`.`、`_` 和 `-`，不能是 Windows 设备名或以点结尾，也不能有两个只差大小写的名字。当文件夹里有 `release.json` 没有列出的文件、SHA-256 不符的文件，或者不是 Willington 运行时文件的文件时，`scripts/build-native-release.py` 会拒绝发布：只有 `WillingtonRuntime`、`WillingtonBindings`、`WillingtonDeviceTools`、`WillingtonRackZones` 和 `WillingtonEditing` 中的 `.py`、`.json`、`.md`、`.pyd` 和 `.dylib` 文件才符合，所以源代码、头文件、调试文件和字节码缓存永远不会被发布。`test_native_release.py` 在 CI 中对仓库里的这个文件夹做同样的检查，`.gitattributes` 让这个文件夹逐字节保持原样，并且不做空白检查。

发布会把这些文件放在桥接的 Remote Script 中，即 `AbletonMcpBridge/willington/`，原生库只带本平台的（Windows 上是 `.pyd`，macOS 上是 `.dylib`），总共最多 16 MiB；Linux 的安装包不带。桥接安装时会一并复制这个文件夹，并在 Python 文件旁边放一个 `__pycache__` 阻挡文件，使安装后的文件树保持安装回执所记录的样子。已安装的桥接中有三个文件属于制作人而不属于发布：`willington.json`、跟随动作自检回执（`willington/WillingtonBindings/self-test.json`）以及原生编辑自检回执（`willington/WillingtonEditing/self-test.json`）。它们不影响桥接的安装检查，安装时也会保留下来。只有当 `willington.json` 开启 Willington 后，桥接才会把这个文件夹加入 Python 的路径，并且排在安装在桥接旁边的副本之后。

**更新 Willington。** Willington 的 Bundle 工作流在每个目标平台上构建它的原生库，并把矩阵发行包保留为每次运行的产物。更新使用推送到 Willington `main` 时的一次运行：

1. 找到这次运行：`gh run list -R xonedsp/willington -w Bundle -b main -e push -s success`。
2. 在从 `main` 创建、名为 `willington/<任意名称>` 的分支上，运行 `python3 scripts/vendor-willington.py --run <run>`。它会检查这次运行是推送到 Willington `main` 后成功的 Bundle 运行，并且它的提交在 `main` 上；检查产物与 GitHub 记录的摘要一致、发行包与它的 SHA-256 一致；再取得那个提交上 Willington 的许可声明。只有新文件夹通过发布检查后，它才会替换原来的文件夹，然后打印提交、运行和产物的摘要。
3. 打开一个不修改其他任何内容的拉取请求，写上它打印的内容。`Willington files` 只让仓库所有者从本仓库 `willington/` 分支发出的拉取请求通过，Installer 会在全部六个平台上构建并安装。

审查者用 `python3 scripts/vendor-willington.py --check <run>` 检查一次更新：它从这次运行重新构建文件夹，并逐个文件比较。

这些库由 CI 构建，所以它们的哈希可能与在 Live 中验证过的不同。在发布这次更新的版本之前，请先在 Live 中检查它，并为它的库运行[跟随动作自检](WILLINGTON_INTEGRATION.md#跟随动作自检)。

## 发布

**提交和拉取请求**的标题用通俗的英文说明改了什么（“Kumi: talk to it while it works”），不加 Conventional Commits 前缀。工作在分支上进行，通过拉取请求压缩合并到 `main`（标题末尾须带 `(#N)`，`scripts/release.py` 据此查找每个 PR）。在拉取请求中，绝不要提升版本号或编辑 `CHANGELOG.md`（存在 `## Unreleased` 节时 `release.py` 会拒绝发布）：改为在 PR 正文中写 `Changelog:` 行（内部改动写 `Changelog: none`；归入各桥接标题下的行写 `Changelog (bridge):`、`Changelog (reaper):` 或 `Changelog (renoise):`；SoundCraft 的程序使用普通的 `Changelog:` 行）。如果 Live 扩展变了，重新构建并提交它的包和 `.sha256`。

**一次 Kumi 发布**只需一条命令，可在任意源码副本中运行，`gh` 需以仓库管理员身份登录。等 `main` 上对要发布的提交运行的 CI 通过后再运行：拉取请求不运行测试，所以 `main` 的运行是对改动的第一次测试，在它通过之前 `--go` 会拒绝发布：

```sh
python3 scripts/release.py          # 试运行：显示版本、CHANGELOG 条目、发布说明和各项检查
python3 scripts/release.py --go     # 正式发布
```

- **发布内容**读取自上一个标签以来的 `main`：每个已合并拉取请求的 `Changelog:` 行，按原文使用（“none” 不添加任何内容）。如果拉取请求修改了桥接，而没有修改 Kumi 的 crate 或安装程序，它的行会放在桥接的标题下；同时修改两者的拉取请求，请把关于桥接的行写成 `Changelog (bridge):`。试运行会显示每一行放在哪里。
- **What's new**：Kumi 内置 `CHANGELOG.md`，更新后第一次启动时，把一个版本的列表项显示为 **What's new**（最多五条，从最新版本开始；其余见 `/changelog`）。段落（例如附带桥接和测试环境的说明）不会显示，所以每一行 `Changelog:` 就是用户在那里读到的一条：写他们会注意到的变化，重要的放在前面。
- **桥接**在拉取请求修改了 Live 加载的内容时获得新版本：`daws/ableton/ableton-mcp-server`、主机链接的 `crates/kumi-common`、`daws/ableton/remote-script`、`daws/ableton/protocol`、`daws/ableton/live-extension` 或 `vendor/willington`（测试和 Markdown 除外）。`Cargo.lock` 中主机的依赖变化时，试运行会提示，这时用 `--bridge` 给桥接一个新版本。
- **REAPER 的扩展和 Renoise 的工具**也按同样的方式获得新版本：拉取请求修改了该 DAW 加载的内容时（`daws/reaper/reaper-kumi` 及其链接的 `daws/own/daw-bridge` 部分，或 `daws/renoise/com.kumi.Bridge.xrnx`）。`--reaper` 和 `--renoise` 无论如何都给它新版本，`--no-reaper` 和 `--no-renoise` 保持原版本；`--no-bridge` 只针对 Live。写成 `Changelog (reaper):` 或 `Changelog (renoise):` 的行会放到它的标题下。使用 `--go` 时，`daws/reaper/reaper-kumi/Cargo.toml` 和 `Cargo.lock`、工具的 `payload/version.lua` 和 `manifest.xml` 中的版本会前进，三个 `KUMI_GUIDE.md` 中各自的 ships-with 行也会前进。上一个版本没有的桥接按它自己的版本发布，它那一行已经写着本次版本。`scripts/daws.toml` 为发布和打包脚本列出这些桥接：在那里添加的 DAW 会有自己的标志、标题和 ships-with 行。那里的 `program`（SoundCraft 的 `soundcraft-kumi`）则都没有：它随 `kumi` 一起放在旁边发布，并与 Kumi 的 crate 一起在其 `Cargo.toml` 和 `Cargo.lock` 中采用 Kumi 的版本。
- **版本**是下一个补丁版本；`--minor` 或 `--version X.Y.Z` 可以选择其他版本。
- **加上 `--go`**，它会在 `release/vX.Y.Z` 上提交 “Kumi X.Y.Z: the changelog, READMEs and versions”：根目录的 `package.json`、显示版本的程序（`kumi`、`daw-mcp-server` 和 `soundcraft-kumi`）的 Cargo 清单以及 `Cargo.lock` 中的版本（打包测试会确保这些相等；它们下面的 crate 保留各自的版本号，由 `kumi` 在启动时把版本交给它们），桥接变化时还有桥接的版本；三个 README 中当前状态（Status）的那一行；三个 `KUMI_CHANGES.md` 中“桥接版本”（Bridge versions）下说明随附哪个桥接的那一行；以及 `CHANGELOG.md` 中的 `## X.Y.Z — date` 条目。然后它打开拉取请求 “Kumi X.Y.Z”，不等其 CI（它只修改版本和说明，`main` 的 CI 也会在它上面运行），用管理员绕过将其合并为 “Kumi X.Y.Z (#PR)”，给合并提交打上标签 `vX.Y.Z` 并推送，再创建带发布说明的草稿发布（`--summary` 可以在说明开头加一句话）。
- **标签触发的 Installer 运行**会为 macOS、Linux 和 Windows 的 Intel 与 ARM 构建原生发行包，测试安装和迁移，附加各平台的发行包（`.tar.gz` 和 `.tar.xz`）和清单以及兼容用的 `kumi.tar.gz`、`kumi-release.json`、`SHA256SUMS` 和安装程序，并在说明由 `release.py` 撰写（说明以 `<!-- kumi:release-notes -->` 结尾）且两个安装程序都已附加时发布该版本。只有在此之后，安装程序、`kumi update` 和更新检查才能看到它。其他草稿，例如手动推送、说明“待补充”的标签，在有人发布之前一直是草稿。
- **Discord**：发布版本的那次运行随后会把说明发到公告频道，使用仓库机密 `DISCORD_RELEASES_WEBHOOK` 中的 Webhook（`scripts/discord_release.py`）。没有该机密时不会发帖，发帖失败也不会让发布失败。已发布版本的说明也可以通过“Release notes to Discord”工作流手动发帖。

**在本地准备原生发布**，需从一个干净的提交开始：

```sh
python3 scripts/build-hands.py              # 仅限 macOS；通用、临时签名的辅助程序，输出到 target/hands/
MACOSX_DEPLOYMENT_TARGET=13.0 python3 scripts/build-native-release.py --target aarch64-apple-darwin --out release/native/aarch64-apple-darwin
python3 -m unittest discover -s scripts/tests -p test_native_release.py
```

使用本机的 Rust 目标三元组；在 Apple Silicon 的 Mac 上，`--target x86_64-apple-darwin` 可以交叉构建 Intel 的发行包。构建器会运行锁定的 release 构建，并把桥接产物绑定到提交、Cargo 锁文件、构建方法和精确的文件哈希。`--profile ci-release` 省去 release 配置的全程序优化，以便更快地构建，从不用于发布；发布的发行包始终使用默认的 `release`。Mac 发行包需要 `target/hands/` 中当前的辅助程序；其他发行包不包含它。服务器和分析工作进程必须一起发布。`--binaries-dir` 选项会打包已有的二进制文件，但不能证明它们是用 release 优化构建的。

聚合步骤会保留现有 Node 24 安装所使用的清单：

```sh
python3 scripts/build-migration-release.py release/native/*/kumi-release.json --node 24.21.0 --out release/installer
export KUMI_LEGACY_APP="$(python3 scripts/fetch-legacy-release.py)"
KUMI_NATIVE_RELEASES="$PWD/release/installer" python3 -m unittest discover -s scripts/tests -p test_migration_release.py
```

请使用发布工作流实际选定的 Node 24 版本。迁移测试会运行最后一个 JavaScript 版本 Kumi 1.7.5：`fetch-legacy-release.py` 下载它已发布的发行包，检查其 SHA-256，解包并打印所在文件夹。请用 Node 24 并设置这两个变量来运行，确保每个测试都会运行。

全新安装选择原生目标平台，不下载 Node。现有的 Node 24 安装会在 `kumi update` 时得到一个小型兼容引导程序（`scripts/migration/kumi.mjs`，每个发行包都把它附带为 `apps/kumi/bin/kumi.mjs`），它只下载并解包本平台的原生发行包。托管的 Node 会保留，供回滚和可选的 YouTube 挑战处理使用。在 Windows 上，原生版首次启动时会替换旧启动器；仍在运行旧启动器的 cmd 会从新启动器的填充行处继续并退出。更早的 Node 主版本可能需要使用相同 `KUMI_HOME` 重新运行安装程序。

**桥接**没有单独的发布：它随每个 Kumi 版本一起发布。[分发](DISTRIBUTION_POLICY.md)介绍了一个发布版本包含什么，以及如何检查。

## 文档

`docs/en` 中的每篇文档在 `docs/ja` 和 `docs/zh-CN` 中都有日文和中文版本，README 也有 `README.ja.md` 和 `README.zh-CN.md`。对其中一种语言的修改，要在同一个拉取请求中同步到全部三种语言。桥接的文档（它的 README，以及 `scripts/build-native-release.py` 的 `DOCUMENTS` 中列出的十四篇 `docs/en` 页面）会随桥接一起打包，所以它们的名称是固定的，链接也必须能够解析；打包测试会检查它们（见[测试](TESTING.md#文档)）。

## 前人的工作

桥接最初是在其他 Ableton MCP 服务器的基础上开始的：[bschoepke/ableton-live-mcp](https://github.com/bschoepke/ableton-live-mcp)、[uisato/ableton-mcp-extended](https://github.com/uisato/ableton-mcp-extended)、[Simon-Kansara/ableton-live-mcp-server](https://github.com/Simon-Kansara/ableton-live-mcp-server)、[jasper-zheng/ableton-sdk-mcp](https://github.com/jasper-zheng/ableton-sdk-mcp) 和 [ahujasid/ableton-mcp](https://github.com/ahujasid/ableton-mcp)。
