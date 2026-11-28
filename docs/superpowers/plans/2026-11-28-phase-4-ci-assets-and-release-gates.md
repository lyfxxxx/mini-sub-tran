# Phase 4: 三端 CI/CD、自托管资产清单与发布门槛验证 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 建立完整的 GitHub Actions 三端（Windows / macOS / Linux）持续集成与发布流水线：自动化 PR 门禁、自托管跨平台 `whisper-cli`（Metal / Vulkan / CPU 分包）与静态 `FFmpeg` + `manifest.json` 资产发布（含 GPLv2+ 合规文件与大陆镜像验证），以及三端 Tauri 2 安装包体积红线门禁。

**Architecture:** 将“应用安装包构建（`release-app.yml`）”与“外部重依赖资产构建（`release-assets.yml`）”彻底解耦——资产仅在升级 FFmpeg / `whisper.cpp` 版本时独立发布，主应用发版秒级轻量化出包，且每次发版前运行自动化 `manifest` 校验脚本与二进制依赖/体积门禁。

**Tech Stack:** GitHub Actions (`windows-latest`, `macos-14`, `macos-13`, `ubuntu-22.04`), CMake (`whisper.cpp` Metal/Vulkan/CPU), `tauri-apps/tauri-action`, PowerShell / Bash / Rust manifest verifier.

**Spec:** [2026-11-28-mini-sub-tran-design.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/specs/2026-11-28-mini-sub-tran-design.md)

## Global Constraints

- 主应用安装包体积门禁：Windows `.msi`/`.exe`、macOS `.dmg`、Linux `.AppImage`/`.deb` 必须 `<= 25 MB`（目标 10–15 MB）。
- Windows/Linux 的 `whisper-cli` **CPU 版**严禁动态链接 `vulkan-1.dll` / `libvulkan.so.1`（确保无显卡/无 Vulkan 驱动机器绝不崩溃）。
- 资产 Release 包含静态 `FFmpeg`（带 `libx264`）时，必须附带 `THIRD_PARTY_LICENSES.txt`、GPLv2 协议全文及 FFmpeg 对应版本源码与编译参数说明。
- `manifest.json` 必须通过严格 Schema + SHA-256 + 镜像前缀重写验证。

## Review Focus

以下 5 类发布与分发失效模式由本阶段自动化脚本和 CI 门禁钉死：
1. **安装包体积意外膨胀**：开发误把 FFmpeg 或测试模型塞入 `src-tauri` bundle → 钉死在 Task 3 `G4-3` 安装包体积硬门禁（`<= 25 MB`）。
2. **CPU 版 `whisper-cli` 混入 Vulkan 动态依赖**：无 Vulkan 驱动用户启动本地识别立即崩溃 → 钉死在 Task 2 CI 依赖扫描步骤（Windows `dumpbin /dependents`、Linux `ldd` 断言无 `vulkan`）。
3. **`manifest.json` 哈希或路径错误导致大陆镜像解析失效**：本地验证脚本 `scripts/verify-manifest.mjs`（或 Rust bin）离线校验 Schema、SHA-256、三端目标覆盖率与镜像 URL 改写 → 钉死在 Task 1 `G4-1`。
4. **macOS Gatekeeper / 权限属性缺失**：下载解压后的二进制需确保可执行权限（`chmod +x`）并兼容无签名开源分发的明确引导文档 → 钉死在 Task 2 资产打包脚本与 `README` 说明。
5. **GPLv2+ 许可文件遗漏**：`release-assets.yml` 上传前硬检查 `LICENSES/GPL-2.0.txt` 与 `LICENSES/THIRD_PARTY_LICENSES.md` 存在且非空 → 钉死在 Task 2 `G4-2`。

---

## File Structure

- Create: `scripts/verify-manifest.mjs` — `manifest.json` 契约校验、SHA-256 核对、三端覆盖校验与大陆镜像 URL 改写测试
- Create: `scripts/check-bundle-size.mjs` — 安装包体积硬门禁脚本（默认阈值 25 MB）
- Create: `assets/manifest.example.json` — 标准 `manifest.json` 样例（供离线单测与 CI 模板参考）
- Create: `LICENSES/GPL-2.0.txt` & `LICENSES/THIRD_PARTY_LICENSES.md` — FFmpeg (`libx264`) / `whisper.cpp` 合规声明与源码构建指引
- Create: `.github/workflows/ci.yml` — PR / Push 三端全自动门禁（调用 `scripts/verify.*`）
- Create: `.github/workflows/release-assets.yml` — 自托管 `whisper-cli`（macOS arm64 Metal、macOS x64 CPU、Win/Linux Vulkan + CPU）与静态 FFmpeg 收集/打包、生成校验 `manifest.json` 并附带 GPLv2+ 文件发布至 GitHub Releases
- Create: `.github/workflows/release-app.yml` — 三端 Tauri 2 桌面构建、体积门禁校验与 Release 发布
- Modify: `scripts/verify.ps1` & `scripts/verify.sh` — 接入 `-Phase all`（含 manifest 校验与前端/桌面构建校验）
- Create: `.env.live.example` — 本机实测环境变量模板（实际密钥写在 gitignored 的 `.env.live.local`）
- Create: `assets/eval/golden_multilang.json` — 覆盖主要语种方向的多语种黄金字幕质量评测集（`en→zh-CN`, `ja→zh-CN`, `zh-CN→en`, `en→ja`, `en→ko`, `en→es`）
- Create: `crates/core/tests/live_e2e.rs` — `#[ignore]` 实机真实 LLM + 本机 FFmpeg 全链路 E2E 与多语种字幕质量验收套件（L5）
- Create: `scripts/run-live-e2e.ps1` & `scripts/run-live-e2e.sh` — 一键执行实机真实 LLM E2E 并输出成片、质量评分与验收报告

---

### Task 1: `manifest.json` 契约校验器、体积门禁脚本与合规文件

**Files:**
- Create: `assets/manifest.example.json`
- Create: `scripts/verify-manifest.mjs`
- Create: `scripts/check-bundle-size.mjs`
- Create: `LICENSES/GPL-2.0.txt`
- Create: `LICENSES/THIRD_PARTY_LICENSES.md`
- Create: `src/__tests__/release_scripts.spec.ts`

**Interfaces:**
- Consumes: `crates/core/src/downloader/manifest.rs` 中的 `AssetManifest` JSON 格式
- Produces:
  - `node scripts/verify-manifest.mjs <manifest_path> [--check-files <dir>]`（退出码 0 表示 Schema 完整、覆盖 6 个必选 `whisper-cli` 目标 + 3 平台 FFmpeg、大陆镜像前缀可正确改写）
  - `node scripts/check-bundle-size.mjs <bundle_dir> --max-mb 25`（扫描 `.msi/.exe/.dmg/.AppImage/.deb`，超限即退出码 1）

- [ ] **Step 1: Write failing tests in `src/__tests__/release_scripts.spec.ts`**

```ts
it('verify-manifest rejects missing target or invalid sha256 and accepts valid example', () => {
  // Valid example passes with exit code 0
  // Manifest missing linux-x64-cpu or with 63-char sha256 exits non-zero
});

it('check-bundle-size rejects artifact larger than max-mb limit', () => {
  // Temp fake 26MB .msi fails --max-mb 25; 12MB .msi passes
});
```

- [ ] **Step 2: Run tests to verify failure**
  Run: `pnpm.cmd test:unit src/__tests__/release_scripts.spec.ts`
  Expected: FAIL.

- [ ] **Step 3: Implement `manifest.example.json`, `verify-manifest.mjs`, `check-bundle-size.mjs`, and `LICENSES/*`**

- [ ] **Step 4: Run tests to verify pass & commit**
  Run: `pnpm.cmd test:unit src/__tests__/release_scripts.spec.ts`
  Expected: PASS.
  Commit: `git add assets scripts LICENSES src/__tests__/release_scripts.spec.ts && git commit -m "build(release): add manifest verifier, bundle size gate, and GPLv2+ license docs"`

---

### Task 2: 自托管跨平台二进制资产构建流水线（`release-assets.yml`）

**Files:**
- Create: `.github/workflows/release-assets.yml`

**Interfaces:**
- Produces: 手动触发（`workflow_dispatch`）或打 `assets-v*` tag 时自动执行：
  1. 编译 6 份 `whisper-cli`：`darwin-arm64-metal`、`darwin-x64-cpu`、`windows-x64-vulkan`、`windows-x64-cpu`、`linux-x64-vulkan`、`linux-x64-cpu`；
  2. **CPU 零 Vulkan 依赖硬门禁**：Windows CPU 包用 `dumpbin /dependents`、Linux CPU 包用 `ldd` 断言无 `vulkan` 字样；
  3. 整理三端含 `libass` 与 `libx264` 的静态 `FFmpeg`/`ffprobe` 并通过 `-filters` 断言包含 `ass` 滤镜；
  4. 计算全部资产 SHA-256、生成 `manifest.json`，调用 `node scripts/verify-manifest.mjs --check-files` 通过后再连同 `LICENSES/GPL-2.0.txt` 与 `LICENSES/THIRD_PARTY_LICENSES.md` 一并发布到 GitHub Release。

- [ ] **Step 1: Author `.github/workflows/release-assets.yml`**
- [ ] **Step 2: Validate workflow YAML structure and script invocations locally**
  Run: `node -e "const fs=require('fs'); const t=fs.readFileSync('.github/workflows/release-assets.yml','utf8'); for (const k of ['darwin-arm64-metal','windows-x64-vulkan','windows-x64-cpu','linux-x64-vulkan','linux-x64-cpu','verify-manifest.mjs','GPL-2.0.txt']) { if (!t.includes(k)) throw new Error('Missing '+k); } console.log('OK');"`
  Expected: `OK`.
- [ ] **Step 3: Commit**
  Commit: `git add .github/workflows/release-assets.yml && git commit -m "ci(assets): add cross-platform whisper-cli and FFmpeg self-hosted release workflow"`

---

### Task 3: 三端 PR 门禁（`ci.yml`）、桌面发版流水线（`release-app.yml`）与全量 Agent 门禁收口

**Files:**
- Create: `.github/workflows/ci.yml`
- Create: `.github/workflows/release-app.yml`
- Modify: `scripts/verify.ps1`
- Modify: `scripts/verify.sh`

**Interfaces:**
- Produces:
  - `ci.yml`：在 `ubuntu-22.04`、`macos-14`、`windows-latest` 上安装 FFmpeg + Rust + pnpm，直接执行 `scripts/verify.sh all` / `scripts/verify.ps1 -Phase all`（确保本地 Agent 运行的命令与 CI 门禁 100% 同源！）。
  - `release-app.yml`：打 `v*` tag 时先跑通 `ci.yml` 全部门禁，再三端构建 Tauri 2 安装包，运行 `node scripts/check-bundle-size.mjs --max-mb 25`（`G4-3`），通过后发布至 GitHub Release。

- [ ] **Step 1: Author `.github/workflows/ci.yml` and `.github/workflows/release-app.yml`**
- [ ] **Step 2: Wire `-Phase all` in `scripts/verify.ps1` & `scripts/verify.sh`**
  补齐最终全量门禁：`Phase 3` 全部检查 + `node scripts/verify-manifest.mjs assets/manifest.example.json` + 检查 `LICENSES/GPL-2.0.txt` 非空 + `cargo check --workspace`。
- [ ] **Step 3: Run full Agent verification suite**
  Run: `pwsh scripts/verify.ps1 -Phase all`
  Expected: EXIT 0 — 全部单测、全部阶段门槛（`G1`～`G4`）与构建检查全绿！
- [ ] **Step 4: Commit**
  Commit: `git add -A && git commit -m "ci: add 3-OS verification and Tauri release workflows with size gates"`

- [ ] **Step 5: Publish repository to GitHub & verify CI/CD workflows**
  优先通过已连接的 GitHub 插件或本机 `gh` CLI 创建/关联远端仓库（如 `lyfxxxx/mini-sub-tran`，默认公开或按用户确认可见性），执行 `git push -u origin main`，并校验 GitHub Actions 中 `ci.yml` 三端门禁首次触发运行通过（并在准备发布资产/首版时验证 `release-assets.yml` 与 `release-app.yml`）。

---

### Task 4: 第一版收官实机真实 LLM 端到端与多语种字幕质量验收套件（L5 `live_e2e`）

**Files:**
- Create: `.env.live.example`
- Create: `assets/eval/golden_multilang.json`
- Create: `crates/core/tests/live_e2e.rs`
- Create: `scripts/run-live-e2e.ps1`
- Create: `scripts/run-live-e2e.sh`

**Interfaces:**
- Consumes: `mini-sub-core` 全套真实模块（`probe_media`, `extract_audio`, `CloudAsrClient` / `LocalWhisperEngine`, `PipelineRunner`, `evaluate_subtitle_quality`, `cost::estimator`, `extract_frame`, `render_ass_frame_preview`, `mux_softsub`, `burn_hardsub`）以及本机环境变量 / `.env.live.local`：
  - 必填：`LIVE_LLM_BASE_URL`, `LIVE_LLM_API_KEY`, `LIVE_LLM_MODEL`
  - 可选单价：`LIVE_LLM_PRICE_IN`, `LIVE_LLM_PRICE_CACHED_IN`, `LIVE_LLM_PRICE_OUT`, `LIVE_LLM_CURRENCY`
  - 可选语种筛选与打分开关：`LIVE_EVAL_LANGS`（默认 `en-zh,ja-zh,zh-en,en-ja,en-ko,en-es`，每方向 5–8 句精炼黄金样本，总计仅数千 Token）、`LIVE_ENABLE_LLM_JUDGE=1`（开启四维语义打分与直译 vs 反思对比）
  - 可选真实视频：`LIVE_VIDEO_PATH`（未传时自动用本机 `ffmpeg` 生成 15 秒 1080p 测试视频）
  - 可选 ASR 模式（三选一）：云端 `LIVE_ASR_BASE_URL` + `LIVE_ASR_API_KEY` + `LIVE_ASR_MODEL`；或本机本地 `LIVE_WHISPER_BIN` + `LIVE_WHISPER_MODEL`；或 `LIVE_USE_SEED_TRANSCRIPT=1`（直接跑 `golden_multilang.json` 黄金评测集）
- Produces:
  - `assets/eval/golden_multilang.json`（涵盖 6 个主要语种方向：`en→zh-CN` 技术演讲含术语与预设同音错字、`ja→zh-CN` 日语口语/习语、`zh-CN→en` 中译英教程、`en→ja` / `en→ko` / `en→es` 多目标语验证，每例附参考译文、必含术语清单与错字检查点）
  - `crates/core/tests/live_e2e.rs` 内 2 条 `#[ignore]` 实机终验门槛用例：
    - `live_e2e_real_llm_and_local_ffmpeg_full_pipeline`（全链路 + 硬字幕成片验收）
    - `live_e2e_multilang_subtitle_quality_benchmark`（主要语种质量评测 + 可选 LLM-as-a-Judge 对比）
  - 验收产物目录 `target/live-e2e-artifacts/<timestamp>/`：包含 `output.srt`、`output.ass`、`preview_raw.jpg`、`preview_libass.jpg`、`preview_sub_crop.jpg`（字幕区域局部放大图便于肉眼查乱码）、`output_softsub.mkv`、`output_hardsub.mp4` 与结构化报告 `report.md`

- [ ] **Step 1: Create `.env.live.example`, `assets/eval/golden_multilang.json`, and verify `.env.live.local` is gitignored**
  Run: `git check-ignore .env.live.local`
  Expected: `.env.live.local`（确保真实 API Key 绝不会被意外提交）。

- [ ] **Step 2: Write `crates/core/tests/live_e2e.rs` (`#[ignore]`)**
  显式断言 7 项实机验收门槛：
  1. 真实 LLM 连通测试通过，且非思考模式下跑通「智能断句 → 文本纠错 → 两轮反思翻译」全节点；
  2. 多语种确定性质量门禁（`evaluate_subtitle_quality`）：覆盖 `LIVE_EVAL_LANGS` 中每个主要语种方向，断言时间轴零倒挂零重叠、零 LLM 废话/格式泄露、目标语言文字脚本校验通过、单行字数与 CPS 达标、预设 ASR 同音错字修复率 `>= 80%`、术语表命中率 `>= 90%`；
  3. 当 `LIVE_ENABLE_LLM_JUDGE=1` 时，对输出字幕按**忠实度 / 流畅度 / 字幕简洁度 / 术语一致性** 4 维（1–5 分）打分，并同场对比「标准直译」与「两轮反思精翻」的得分与成本差；
  4. 真实解析并记录各步 `prompt_tokens` / `completion_tokens` / `cached_tokens`（若有）/ 缓存命中率与实际费用，且断言最终报告与日志字符串**不包含** `LIVE_LLM_API_KEY` 明文；
  5. 修改翻译节点提示词触发「从此步重跑」，断言前置音频/ASR/断句缓存命中跳过；
  6. 调用本机真实 FFmpeg + 探测到的本机 CJK 字体 + 硬件编码器（或自动回退 `libx264`）产出 `output.srt`、`output.ass`、`preview_raw.jpg`、`preview_libass.jpg`（校验底部 25% 字幕区域像素显著变化并裁出 `preview_sub_crop.jpg`）、`output_softsub.mkv`（`ffprobe` 含字幕流）与 `output_hardsub.mp4`（`ffprobe` 有效视频流且时长误差 `< 0.5s`）；
  7. 写入 `target/live-e2e-artifacts/<timestamp>/report.md` 汇总各语种质量得分、各步耗时、真实 Token/缓存命中率/费用、硬件编码器、所用字体及成片路径，供用户直接双击验收画面。

- [ ] **Step 3: Create `scripts/run-live-e2e.ps1` & `scripts/run-live-e2e.sh`**
  自动加载 `.env.live.local`（若缺失给出清晰提示并指向 `.env.live.example`），检查必填环境变量后执行 `cargo test -p mini-sub-core --test live_e2e -- --ignored --nocapture` 并打印 `report.md` 与成片目录路径。

- [ ] **Step 4: Compile-check `live_e2e` without running live network calls & verify offline CI unaffected**
  Run: `cargo test -p mini-sub-core --test live_e2e --no-run` 和 `pwsh scripts/verify.ps1 -Phase all`
  Expected: `live_e2e` 编译通过；`verify.ps1 -Phase all` 跳过 `#[ignore]` 实机用例且退出码 0。

- [ ] **Step 5: Commit**
  Commit: `git add .env.live.example assets/eval/golden_multilang.json crates/core/tests/live_e2e.rs scripts/run-live-e2e.ps1 scripts/run-live-e2e.sh && git commit -m "test(e2e): add opt-in real-LLM multi-language quality and local-FFmpeg live E2E suite"`

- [ ] **Step 6: First-release Real-World Sign-Off (v1 交付时由用户提供密钥触发)**
  用户填写 `.env.live.local`（填入真实 LLM 接口/Key/模型及可选测试视频路径）后，执行 `pwsh scripts/run-live-e2e.ps1`（需联网权限），核对 `report.md` 中的多语种字幕质量分、真实耗时/Token/缓存命中率/费用，并直接查看 `preview_sub_crop.jpg` 与播放 `output_hardsub.mp4` 完成 v1 终验！
