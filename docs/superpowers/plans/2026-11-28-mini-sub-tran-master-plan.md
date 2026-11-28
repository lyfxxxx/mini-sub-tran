# mini-sub-tran 总体实施路线图与 Agent 自主验证体系

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement each phase plan task-by-task in strict order (Phase 1 → Phase 2 → Phase 3 → Phase 4). Steps inside each phase plan use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 将 `mini-sub-tran` 拆分为 4 个独立可验证的交付阶段，建立“单测 + 门槛用例 + 零外网依赖 Mock 夹具 + 一键验证脚本”的完整体系，确保 AI Coding Agent 能在本地沙箱内自主编写、运行、验证并通过每个阶段的质量红线。

**Architecture:** 采用 Cargo Workspace 将零 GUI 依赖的 Rust 核心库（`crates/core` / `mini-sub-core`）与极薄 Tauri 2 桌面壳（`src-tauri`）、Vue 3 前端展示层（`src/`）彻底隔离；通过纯本地测试替身（FFmpeg 合成测试视频、`127.0.0.1:0` 本地 Mock LLM/ASR/下载服务器、`crates/fake-whisper` 假二进制、前端 `VITE_MOCK_TAURI=1` 契约替身）实现全链路 100% 离线可重复的自动化验证。

**Tech Stack:** Rust (Cargo Workspace, Tokio, SQLite, Reqwest, Serde, Specta), Tauri 2, Vue 3 + TypeScript + Vite + Tailwind CSS + Pinia + `@tanstack/vue-virtual`, Vitest + Vue Test Utils, Playwright, FFmpeg 8+, GitHub Actions.

**Spec:** [2026-11-28-mini-sub-tran-design.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/specs/2026-11-28-mini-sub-tran-design.md)

---

## Global Constraints

- **三端支持**：Windows 10/11 (x64)、macOS (arm64 / x64)、Linux (x64 AppImage / `.deb`)。
- **安装包体量红线**：主桌面安装包严禁静态打入 FFmpeg 或 Whisper 模型，目标 ~10–15 MB（CI 门禁硬上限 `<= 25 MB`）。
- **核心架构隔离红线**：`crates/core`（`mini-sub-core`）严禁依赖 `tauri` 或任何 GUI crate（为未来拆出独立 CLI 留路）。
- **双层 Prompt 与默认关闭思考模式**：用户仅编辑业务提示词，输出 JSON/行号协议由核心拼装锁定；`smart_split` 与纠错节点默认关闭 LLM 思考模式。
- **云端 ASR 门槛**：必须返回至少句级时间戳（`verbose_json` / `srt` / `vtt`），纯文本端点明确拒绝。
- **任务快照与校对层隔离**：全局工作流模板与任务快照严格隔离；手工校对层独立于自动缓存链 `cache[0..N]`，重跑前需提示覆盖。
- **凭证安全**：API Key 绝不写入明文日志、错误消息、字幕缓存或导出文件。
- **环境前置条件（本机检查结果）**：当前开发机已装 `git`、`node v24.11.1`、`ffmpeg 8.1.1`、`ffprobe`；**尚未安装 Rust 工具链（`rustc` / `cargo`）**，执行 Phase 1 前需先安装 `rustup`（MSVC toolchain），Windows PowerShell 中调用 pnpm 统一使用 `pnpm.cmd` 避开脚本执行策略限制。

---

## 阶段拆分总览（4 个独立计划）

每个阶段交付独立可运行、可验收的软件增量，且必须通过该阶段的 **门槛用例（Gate Tests）** 后才允许进入下一阶段：

| 阶段 | 计划文档 | 核心交付物 | 阶段准出门禁（Gate） |
| :--- | :--- | :--- | :--- |
| **Phase 1** | [phase-1-core-media-and-harness.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/plans/2026-11-28-phase-1-core-media-and-harness.md) | Cargo Workspace 骨架、`mini-sub-core` 领域模型、SQLite + 缓存存储、SRT/ASS 样式序列化、FFmpeg 音频/抽帧/字体/硬编/软硬字幕引擎、合成测试夹具与 `scripts/verify.*` 统一门禁脚本 | **G1**：`mini-sub-core` 零 Tauri 依赖校验通过；真 FFmpeg 生成样本 → 抽音频/抽帧/软封装 MKV/硬烧录 MP4（含中文路径与硬编回退）全绿 |
| **Phase 2** | [phase-2-asr-llm-pipeline-cost.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/plans/2026-11-28-phase-2-asr-llm-pipeline-cost.md) | 断点续传+镜像下载器、`fake-whisper` 测试替身、双轨 ASR（云端分片 + 本地 `whisper-cli`）、线性可自定义 LLM 流水线（双层 Prompt/前缀缓存/断句/对齐重试/快照与级联重跑）、三阶段费用/Token/缓存命中率引擎、串行+并发调度器 | **G2**：全离线 Mock 端到端跑通完整流水线（含漏行拆批重试、两轮反思、前缀字节一致命中缓存、任务快照修改局部级联重跑、纯文本 ASR 拒绝、断点续传+SHA-256 校验） |
| **Phase 3** | [phase-3-tauri-shell-and-vue-ui.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/plans/2026-11-28-phase-3-tauri-shell-and-vue-ui.md) | Tauri 2 薄桌面壳、`tauri-specta` 类型同步、事件流与托盘休眠、Vue 3 原生清透极简前端（设置置顶于历史之上、可调主题色+自动对比度、新建态实时费用、处理流程+展开只读详情+重跑、万条虚拟校对表、字幕样式与抽帧实时叠加预览、批量多选一键导出） | **G3**：`tauri-specta` 零漂移校验 + `vue-tsc` + Vitest 单元/组件全绿 + Playwright 无头浏览器跑通全部核心用户旅程与视觉结构断言 |
| **Phase 4** | [phase-4-ci-assets-and-release-gates.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/plans/2026-11-28-phase-4-ci-assets-and-release-gates.md) | 三端 CI 门禁、自托管 `whisper-cli`（Metal/Vulkan/CPU 分包）与静态 `FFmpeg` + `manifest.json` 发布流水线（含 GPLv2+ 合规清单与大陆镜像解析验证）、三端 Tauri 安装包体积门禁、**以及 v1 收官实机真实 LLM 端到端验收套件（`live_e2e`）** | **G4**：manifest 与体积门禁（`<= 25 MB`）全绿；CPU 包零 Vulkan 污染；**L5 实机真实 LLM E2E 跑通并产出可供肉眼复核的硬字幕 MP4 与费用/缓存报告** |

---

## Agent 自主运行测试体系设计（核心设计）

为了让 AI Agent 无需人工点按钮、无需真 API Key、无需外网，在本地沙箱内自主闭环完成 TDD 与门槛验收，并在 v1 收官时无缝接入用户真实 LLM 做实机终验，测试分为 **5 层金字塔**：

```text
                ┌──────────────────────────────────────────────────────┐
                │  L5: 实机真实 LLM 终验 (Opt-in Live E2E, v1 收官)     │  本机真 FFmpeg/硬编/字体 + 用户提供真实 LLM/视频 -> 产出报告与成片
                ├──────────────────────────────────────────────────────┤
                │  L4: 发布与架构门槛 (Gate Scripts)                    │  core零Tauri、specta零漂移、包体积<=25MB、manifest校验
                ├──────────────────────────────────────────────────────┤
                │  L3: 无头 E2E 门槛 (Playwright)                      │  同进程起 Vite(VITE_MOCK_TAURI=1) -> 全流程点击/断言 -> 退出
                ├──────────────────────────────────────────────────────┤
                │  L2: 集成门槛 (Real FFmpeg + Mocks)                  │  本地 127.0.0.1:0 Mock HTTP + fake-whisper + 真 FFmpeg 合成视频
                ├──────────────────────────────────────────────────────┤
                │  L1: 极速单测 (Rust cargo + Vitest)                  │  纯逻辑算法、状态机、Prompt/JSON对齐、费用计算、Vue Store/组件
                └──────────────────────────────────────────────────────┘
```

### 1. 为什么 Agent 能在沙箱内 100% 自主跑通？
1. **零外网依赖**：所有 HTTP 测试（OpenAI LLM、云端 ASR、镜像断点续传下载器）都在测试进程内绑定 `127.0.0.1:0` 随机端口，同进程起停，完全不需要访问公网（符合 Windows 沙箱“同进程可访问本地端口”约束）。
2. **零真实 API Key / 零真实大模型下载**：
   - LLM & 云端 ASR 由 `crates/core/tests/support/mock_http.rs`（基于 `axum` / `tokio::net::TcpListener`）模拟，支持精准故障注入（429 限流、漏行 JSON、无时间戳纯文本、缓存命中字段 `cached_tokens` / `prompt_cache_hit_tokens`、HTTP 50% 断流测试 Range 续传）。
   - 本地 `whisper-cli` 由 `crates/fake-whisper`（200 行以内纯 Rust 编译产物）扮演测试替身：支持校验命令行参数、输出带词级时间戳的标准 JSON、按进度打印 stderr、模拟 Vulkan 加载失败退出码以验证自动回退 CPU，以及响应 SIGTERM/TerminateProcess 取消。
3. **零大体积媒体入库**：`crates/core/tests/support/media_fixture.rs` 在测试开始时调用本机 `ffmpeg` 用 0.3 秒动态合成 2 秒静音/正弦波测试视频（单音轨 MP4、双音轨 MKV、无音轨 MP4、截断损坏文件、假 `.qsv` 文件）放入 `tempfile::TempDir`，测试结束自动清理。
4. **前端不依赖真 Tauri 窗口也能全自动 E2E**：
   - 前端所有后端调用统一走 `src/api/client.ts`；当 `VITE_MOCK_TAURI=1` 时自动注入内存状态机 `src/mocks/tauriMock.ts`（严格实现 `tauri-specta` 生成的类型）。
   - Playwright 通过 `webServer` 配置在**同一条命令内**拉起 Vite、跑完所有 E2E 门槛用例并关闭服务（无需人工启停端口，完全兼容 Windows 沙箱）。

### 2. 统一 Agent 验证入口（`scripts/verify.ps1` & `scripts/verify.sh`）
Agent 每完成一个 Task 或一个 Phase，直接运行单条确定性命令，根据非零退出码和结构化 `[PASS]/[FAIL]` 摘要决定是否通过：

| 模式 | 命令（Windows / Unix） | 运行内容 | 预计耗时 |
| :--- | :--- | :--- | :--- |
| **开发极速单测** | `pwsh scripts/verify.ps1 -Mode fast` / `bash scripts/verify.sh fast` | `cargo test --lib` + `pnpm.cmd test:unit` | ~5–15s |
| **Phase 1 门禁** | `pwsh scripts/verify.ps1 -Phase 1` | 架构依赖门禁（core 零 tauri）+ `cargo fmt/clippy` + Phase 1 单测与真 FFmpeg 门槛用例 | ~15–30s |
| **Phase 2 门禁** | `pwsh scripts/verify.ps1 -Phase 2` | Phase 1 门禁 + `fake-whisper` 编译 + Phase 2 单测与全链路 Mock 流水线门槛用例 | ~20–45s |
| **Phase 3 门禁** | `pwsh scripts/verify.ps1 -Phase 3` | Phase 2 门禁 + `tauri-specta` 零漂移校验 + `vue-tsc` + Vitest 组件测试 + Playwright E2E 门禁 | ~40–90s |
| **全量离线发布门禁** | `pwsh scripts/verify.ps1 -Phase all` | 全部单测 + 全阶段离线门槛（L1–L4）+ manifest 校验 + 前端生产构建 | ~60–120s |
| **v1 实机真实 LLM 终验（L5）** | `pwsh scripts/run-live-e2e.ps1` / `bash scripts/run-live-e2e.sh` | 读取本地 gitignored `.env.live.local`（用户提供真实 LLM 与可选本机视频/ASR），跑完真实全链路并生成硬字幕 MP4 与可视化验收报告（需外网权限，不阻断离线 CI） | ~30–120s |

### 3. 门槛用例（Gate）vs 单测用例（Unit）职责划分
- **单测用例（Unit Tests）**：每个 Task 内部随 TDD 红绿循环编写，测单一纯函数/模块边界（速度 < 1s，零外部进程）。
- **门槛用例（Gate Tests）**：固定放在 `crates/core/tests/gate_*.rs`、`src/__tests__/gate_*.spec.ts` 与 `e2e/gates.spec.ts`，直接映射设计文档中的**不可违背产品红线**（如：中文路径硬字幕烧录、画面底部字幕区像素渲染校验、硬编失败回退、漏行不串轴、Prompt 前缀字节一致命中缓存、纯文本 ASR 强拒绝、断点续传+SHA-256、修改步骤级联重跑+校对覆盖拦截、多语种确定性字幕质量门禁 `subtitle::quality`、万条字幕 DOM 行数上限、浅色主题色对比度自动反转、core 零 tauri 依赖）。任何 PR 或阶段结束时，**只要有一条门槛用例失败即视为未完成**。
- **多语种最终字幕质量评测（覆盖主要语种）**：
  - **离线确定性质量门禁（L1/L2）**：`crates/core/src/subtitle/quality.rs` 按目标语言自适应（`zh-CN` / `zh-TW` / `en` / `ja` / `ko` / `fr` / `de` / `es`）校验时间轴零倒挂零重叠、合理停留时长、单行字数与 CPS 阅读速度、零 LLM 废话/格式泄露、目标文字脚本校验与术语表命中率；
  - **实机多语种黄金评测集（L5 `live_e2e`）**：内置 `assets/eval/golden_multilang.json` 覆盖主要翻译方向（`en→zh-CN`、`ja→zh-CN`、`zh-CN→en`、`en→ja`、`en→ko`、`en→es`），校验同音错字修复率、术语命中率、可读性指标、底部画面字幕区域像素差异（并裁出局部放大图核对无乱码），以及可选的 4 维 LLM-as-a-Judge 评分（对比标准直译 vs 反思精翻）。

---

## Review Focus

本总纲确保以下 5 类跨阶段系统级失效模式均被后续各阶段计划显式钉死在门槛用例中：
1. **跨层契约漂移**：Rust 核心类型改名后前端未同步导致运行时序列化崩溃 → 钉死在 Phase 3 `G3-1`（`tauri-specta` 零漂移校验 + `vue-tsc`）。
2. **核心库 UI 污染**：开发者图省事在 `crates/core` 中引入 `tauri` 导致未来无法拆出 CLI → 钉死在 Phase 1 `G1-1`（`cargo tree` 断言门禁）。
3. **Windows 路径与编码陷阱**：中文目录/空格/冒号路径在 FFmpeg `libass` 滤镜中解析报错 → 钉死在 Phase 1 `G1-4`（真 FFmpeg 中文路径硬字幕烧录门槛用例）。
4. **AI 幻觉破坏字幕同步**：LLM 返回漏行/合并行/markdown 包裹 JSON 导致整片字幕错位 → 钉死在 Phase 2 `G2-3`（对齐拆批重试门槛用例）。
5. **沙箱环境不可测**：测试依赖真实 API Key 或外部下载导致 Agent 无法自主验证 → 钉死在 Phase 1–3 全套离线 Mock 夹具与 `scripts/verify.*` 单命令验证。
