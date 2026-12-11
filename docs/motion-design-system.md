# mini-sub-tran UI 动效设计规范（Motion Design System v2.0）

> **文档基准与来源**
> - **代码基线**：`main@394cdc9`（已合入 PR #1 `feat/ui-redesign`、PR #3 `feat/ux-standards`、PR #4 `refactor/ui-layout-v2`、PR #5 `fix/cost-token-estimator`、PR #6 `feat/readiness-asr-onboarding`）
> - **参考输入**：`D:\downloads\mini_sub_tran_ui (3).md`（经工程化评审取其精华、去其糟粕并升级物理采样曲线）
> - **协同基准**：[ui-design-system.md](./ui-design-system.md)（`native` 色彩/字号 + `G3-UI`）、[ui-layout-spec.md](./ui-layout-spec.md)（v2 居中舞台 + `ResizableRightDock`）、[ux-design-system.md](./ux-design-system.md)（`UX-G1 ~ UX-G6`）、[development-workflow.md](./development-workflow.md)（`L1/L2/L3` + `G3-WF`）

---

## 0. `main@394cdc9` 已内置的布局与动效基座（避免重复建设）

后续 Agent 在实施前须先确认以下能力**已在主线落地**，本规范仅做**增量补齐与体验精修**，严禁推倒重来：
1. [src/styles/theme.css](../src/styles/theme.css) 已声明 `--dur-instant (90ms)`、`--dur-fast (150ms)`、`--dur-normal (220ms)`、`--ease-out-expo`、`@media (prefers-reduced-motion: reduce)`、`.dock-resizer`、`.clarity-switch` 与 `details.clarity-details`。
2. [src/components/PipelineStepList.vue](../src/components/PipelineStepList.vue) 已内置 **4 段式交互 Context Meter**（悬停某段其余段降至 `opacity-30`）。
3. 3 处 [src/components/ResizableRightDock.vue](../src/components/ResizableRightDock.vue)（处理流程、字幕样式、工作流模板）已替代旧版行内展开巨型表单。
4. [src/components/StylePreviewPanel.vue](../src/components/StylePreviewPanel.vue) 已落地等比暗房视口、`‹`/`›` 上下句步进、5 张平级 `role="radio"` 导出卡与 3 段轨道切换器。
5. [src/views/NewTaskView.vue](../src/views/NewTaskView.vue) 已落地 `64px` 吸底结算栏与 5+1 就绪度拦截门；[src/views/OnboardingWizard.vue](../src/views/OnboardingWizard.vue) 与 `src/components/config-modules/*`（3 Tab：`engines` / `asr` / `llm`）已替代旧版 `src/components/models/*`。

---

## 1. 设计哲学与四条工程铁律

1. **因果驱动，拒绝装饰性常驻动画**
   - 所有动效必须由用户手势或 5 类 Rust 核心事件（`TaskProgressEvent`、`NodeStatusEvent`、`CostUpdatedEvent`、`ExportProgressEvent`、`DownloadProgressEvent`）触发；无操作时界面保持绝对静止。
   - 运行态脉冲与进度条流光仅在 `running` / `checking` / 下载 / 导出进行中激活，离开运行态瞬间立即停止。
2. **零 JS 物理弹簧触感（CSS `linear()` 物理采样曲线）**
   - 不引入任何第三方动画库或 `requestAnimationFrame` 物理引擎；通过离线求解二阶阻尼谐振方程生成的 **CSS `linear(...)` 多点物理采样弹簧曲线** + `@supports` 渐进回退（仅约 350B CSS），在 100% 走 GPU 合成层、零主线程开销与 `<= 25 MB` 包体积的前提下，还原真实弹簧阻尼手感。
3. **高频编辑、实时预览与拖拽零阻尼（锁定 `UX-G2-1` / `UX-G2-2`）**
   - [ProofreadTable.vue](../src/components/ProofreadTable.vue) 的 `[data-testid="cue-row"]` 及 4 个编辑控件（`cue-start-*`、`cue-end-*`、`cue-source-*`、`cue-target-*`）**严禁**任何 CSS `transition` / `<Transition>`（`transitionDuration === '0s'`），万条字幕真实 DOM `< 80` 行。
   - [StylePreviewPanel.vue](../src/components/StylePreviewPanel.vue) 的实时叠加字幕节点（`preview-primary-line`、`preview-secondary-line`）**严禁** CSS `transition`（`transitionDuration === '0s'`）。
   - [ResizableRightDock.vue](../src/components/ResizableRightDock.vue) 在拖拽调宽期间（`body.is-resizing`）**严禁**对宽度或画布尺寸施加过渡，确保 1:1 跟手。
4. **语义 Token 驱动与无障碍降级**
   - 所有高光、边框与阴影均消费 [theme.css](../src/styles/theme.css) 语义变量，严禁硬编码色值，且强制服从 `@media (prefers-reduced-motion: reduce)`（`UX-G3-1` `<= 1ms`）。

---

## 2. 参考稿评审：取其精华、去其糟粕与物理曲线升级决策台账

### 2.1 取其精华与升级项（采纳）

| 序号 | 方案项 | 现行代码现状（`main@394cdc9`） | 采纳与升级落地方式 |
| :--- | :--- | :--- | :--- |
| **A-01** | **增量 Motion Tokens + 物理采样 `linear()` 弹簧** | `theme.css` 仅有 `instant/fast/normal` 与 `ease-out-expo` | 新增 `src/styles/motion.css` 增量补齐 `--dur-smooth (300ms)`、`--dur-spring (300ms)`、`--dur-ambient (1400ms)`、`--ease-in-out-std`，并用阻尼谐振方程预采样 3 组物理弹簧 `linear(...)`（`snappy` / `soft` / `pop`）+ `@supports` `cubic-bezier` 回退。 |
| **A-02** | **白名单属性 & 零 `transition-all`** | `UI-Q2` 已禁用 `transition-all` | 白名单锁定：`transform`、`opacity`、`clip-path`、`background-color`、`border-color`、`color`、`box-shadow`、`filter`、`grid-template-rows`、`stroke-dashoffset`。过冲型 `linear(...)` **仅用于 `transform`**，严禁用于 `opacity`。 |
| **A-03** | **按压触感 + 深色 Hover + Loading 防抖** | `.btn-accent` 缺 `:active` 缩放、深色 Hover 提亮与 Loading 占位 | `.btn-accent` 补齐 `:active:not(:disabled) { transform: scale(var(--scale-press)); }` 与 `.dark` Hover `brightness(1.06)`；提供 `.interactive-press`；异步测试/提交按钮内文透明占位 + 居中 Spinner 防宽度跳动。 |
| **A-04** | **CSS Grid 手风琴（`0fr → 1fr`）** | 侧栏批量组、费用明细表均为 `v-if` 瞬切 | 抽离 `AccordionPanel.vue`（`220ms`）与单箭头 `.chevron-rotate`（`150ms`），同步升级 `.clarity-switch-track::before` 为 `--ease-spring-snappy`。 |
| **A-05** | **步骤完成 SVG 对勾 + 语义脉冲** | `PipelineStepList.vue` 仅有 `w-2 h-2` 静态圆点；`SidebarNav`/`ModelsEnginesView`/`NewTaskView` 用默认 `animate-pulse` | 运行态/检测态统一使用克制 `.animate-status-pulse`（离开运行态立即移除）；步骤完成态渲染 SVG `.check-path`（`stroke-dashoffset`, `220ms`）+ 圆标 `--ease-spring-pop` 微弹。 |
| **A-06** | **GPU `scaleX()` 进度条 + 单向流光** | 全站 5 处进度条（`StylePreviewPanel`、`BatchView`、`BaseEnginesModule`、`AsrConfigModule`×2）使用 `width` 过渡或无过渡 | 统一改为 `transform: scaleX(ratio)`（`transform-origin: left`）驱动合成层，运行中叠加 `.progress-shimmer`，完成后立即停止。 |
| **A-07** | **全站 5 个模态框统一 `<Transition name="modal">`** | `TaskDetailView`、`PipelineStepList`×2、`BatchView`、`EngineImportModal` 均为 `v-if` 瞬显 | 统一包裹 `<Transition name="modal">`（遮罩 `150ms` + 面板 `scale(0.96) + translateY(4px) → 1`，`200ms <= 220ms`），保留 `useEscapeToClose`、`aria-labelledby` 与 Axe `wcag22aa` 合规。 |
| **A-08** | **贴边右栏与引导向导过渡** | `ResizableRightDock` 开合瞬切、`dock-reset-width-toast` 瞬显；`OnboardingWizard` 5 步瞬切 | `ResizableRightDock` 面板开合加 `dock-panel` 过渡（拖拽 `isResizing` 时禁用过渡）+ 重置提示 `toast-slide`；`OnboardingWizard` 增加切步方向微滑（外层 `overflow-x-hidden` 防溢出）与步骤完成圈 `--ease-spring-pop`。 |

### 2.2 改造适配（纠偏以适配 `main@394cdc9` 与门禁）

| 序号 | 参考稿提案 | 与现行代码/门禁的冲突点 | 改造落地方案 |
| :--- | :--- | :--- | :--- |
| **B-01** | **0–9 垂直滚动数字滚筒** | 拆成 0–9 多列隐藏 DOM 会破坏 `gate_components.spec.ts` `gate 2` 的 `parseDisplayedCostRange(el.text())`，且无法处理 `$0.01–$0.02` 区间与多币种拼接。 | **改造为单文本节点 `NumericTick.vue`**：DOM 中始终只渲染唯一真实文本节点 + `.tabular-nums`，数值变化时触发 `160ms` 轻滑微弹（`translateY(3px) → 0`），`180ms` 高频节流。 |
| **B-02** | **全局 `ToastStack` 替代现有提示** | 独立 `mount(View)` 单测直接断言 5 处视图局部 `ToastBanner` 的 `data-testid`，`App.vue` 已有 `global-notice`。 | **分阶段双轨**：Phase 1 保留全部既有 `ToastBanner` 与 `data-testid`，为其增加 `<Transition name="toast-slide">` 与 **Hover / Focus-within 自动暂停倒计时**；Phase 2 可选扩展跨页堆叠。 |
| **B-03** | **`BatchView` 底部 `dock-up` 悬浮导出条** | 顶栏已有唯一 `.btn-accent`（`batch-export-btn`），底部再弹实心主 CTA 将违反 `UI-Q9`（`main .btn-accent:visible <= 1`）。 | **改造为表格勾选行柔高亮 `bg-active-bg/50` + 顶栏 `batch-export-btn` 内嵌动态计数角标（`badge-pop`）**，并严守 `UX-G6-1`（`1024×680` × 4 语种零溢出）。 |
| **B-04** | **增强版 Context Meter** | `PipelineStepList.vue` 已在 v2 中实现 4 段式交互 Context Meter。 | **不新建冗余 `TokenBreakdownBar.vue`**，直接为既有 Context Meter 增补分段宽度重算过渡（`transition-[width,opacity]`）、KPI `NumericTick` 与明细表 `AccordionPanel`。 |
| **B-05** | **`ProofreadTable` 单元格 120ms 过渡** | `e2e/ux-gates.spec.ts` `ux_g2_1` 硬断言 `cue-row` 及 4 个行内控件 `transitionDuration === 0`！ | **严禁行内过渡**：聚焦外环必须 `0ms` 即时生效；仅对 `proofread-saved-badge` 使用 `<Transition name="badge-pop">`、顶部告警/匹配计数使用 `NumericTick`。 |
| **B-06** | **`StylePreviewPanel` 切帧与精准对比** | 现行已有 `‹`/`›` 步进器 + `<select>` 与 5 平级导出卡；`ux_g2_2` 锁定预览字幕 `0s`。 | 保留既有控件与 `0s` 叠加层；底层视频帧切换增补 `140ms` 交叉淡入防黑闪、`libass` 精准帧淡入 + 「按住对比实时层」按钮；5 平级导出卡附加 `.interactive-press`。 |

### 2.3 去其糟粕（明确剔除 / Non-Goals）

- ❌ **运行时 JS 弹簧物理引擎 / 第三方动画库**：已被 0 JS 运行时的 CSS `linear(...)` 物理采样曲线完整替代，避免包体积增量、主线程占用与测试计时器竞态。
- ❌ **Bencho Wake Slider（速度响应刻度竖条滑块）**：`StylePreviewPanel.vue` 有 10 个滑块，渲染 300–400 个高频重绘刻度 DOM 节点会严重拥挤且破坏 Playwright `.fill('84')` 对原生 `<input type="range">` 的测试契约；改为纯 CSS 美化 `.range-native`。
- ❌ **Web Audio API 合成微音效（Bencho Sounds）**：干扰音视频字幕监听，且持久化开关触碰 Rust `AppSettings` / `src/bindings.ts` 零后端红线。
- ❌ **全界面 `--accent` 变量 `180ms` 颜色缓动**：蓝→橙过渡产生中间脏色、原生控件步调错拍，且破坏 `e2e_sidebar_layout_and_theme_accent` 对 `save-settings-btn` 的即时 `toHaveCSS` 断言；仅对强调色圆点勾选态施加 `--ease-spring-pop`。

---

## 3. 全局动效 Token、物理采样 `linear()` 曲线与 `src/styles/motion.css` 规范

### 3.1 增量 Token 定义（扩展 `theme.css`，禁止重复覆盖）

| Token | 值 | 物理参数 / 说明 | 适用场景 |
| :--- | :--- | :--- | :--- |
| `--dur-instant` *(theme.css 已有)* | `90ms` | 即时触感 | 按钮 `:active` 按压缩放、拖放高亮初态 |
| `--dur-fast` *(theme.css 已有)* | `150ms` | 微交互切换 | Hover 底色、箭头旋转、开关底色、Modal 遮罩淡入 |
| `--dur-normal` *(theme.css 已有)* | `220ms` | 容器显隐 | 手风琴展开、Modal 面板、Toast 滑入、SVG 对勾绘制 |
| `--dur-smooth` *(motion.css 新增)* | `300ms` | 物理弹簧收敛 | 物理弹簧主时长（开关滑块、徽章回弹、Context Meter 重算） |
| `--dur-ambient` *(motion.css 新增)* | `1400ms` | 低频运行态 | 仅限运行态 `.animate-status-pulse` 与 `.progress-shimmer` |
| `--ease-out-expo` *(theme.css 已有)* | `cubic-bezier(0.22, 1, 0.36, 1)` | 指数减速 | 手风琴、列表入场、跨度位移 |
| `--ease-in-out-std` *(motion.css 新增)* | `cubic-bezier(0.4, 0, 0.2, 1)` | 对称过渡 | 脉冲呼吸、流光循环、进度条 `scaleX` |
| `--ease-spring-snappy` *(motion.css 新增)* | 见 §3.2 | `k=420, c=30, m=0.8` ($\zeta=0.818$, `+1.14%`) | `.clarity-switch` 滑块、按钮松手回弹、分段切换 |
| `--ease-spring-soft` *(motion.css 新增)* | 见 §3.2 | `k=280, c=26, m=1.0` ($\zeta=0.777$, `+2.04%`) | Toast 滑入、Modal 面板 `transform`（`200ms`）、右栏面板 |
| `--ease-spring-pop` *(motion.css 新增)* | 见 §3.2 | `k=500, c=24, m=0.8` ($\zeta=0.600$, `+9.21%`) | 完成对勾圈、强调色圆点勾选、计数角标、保存徽章、向导步骤圈 |
| `--shift-xs / sm / md` *(motion.css 新增)* | `4px / 8px / 16px` | 位移尺度 | `xs` 弹窗微移 / `sm` 向导切步 / `md` Toast 与悬浮条 |
| `--scale-press / press-sm / pop` *(motion.css 新增)* | `0.97 / 0.94 / 1.04` | 缩放系数 | 常规按钮按下 / 图标按钮按下 / 完成态微膨 |

### 3.2 CSS `linear(...)` 物理采样曲线与 `@supports` 渐进回退

在 `src/styles/motion.css` 中，先声明 `cubic-bezier` 兜底（兼容旧版 WebKitGTK 与 jsdom），再通过 `@supports (transition-timing-function: linear(0, 1))` 启用经阻尼谐振方程离线求解的真物理弹簧采样点：

```css
:root {
  --dur-smooth: 300ms;
  --dur-ambient: 1400ms;

  --ease-in-out-std: cubic-bezier(0.4, 0, 0.2, 1);
  --ease-spring-snappy: cubic-bezier(0.22, 1.12, 0.36, 1);
  --ease-spring-soft: cubic-bezier(0.22, 1.18, 0.36, 1);
  --ease-spring-pop: cubic-bezier(0.34, 1.56, 0.64, 1);

  --shift-xs: 4px;
  --shift-sm: 8px;
  --shift-md: 16px;

  --scale-press: 0.97;
  --scale-press-sm: 0.94;
  --scale-pop: 1.04;
}

@supports (transition-timing-function: linear(0, 1)) {
  :root {
    /* k=420, c=30, m=0.8 (zeta=0.818, peak +1.14%) */
    --ease-spring-snappy: linear(
      0, 0.0921, 0.2807, 0.482, 0.6563, 0.7901, 0.8841, 0.945,
      0.9812, 1.0005, 1.009, 1.0114, 1.0106, 1.0085, 1
    );
    /* k=280, c=26, m=1.0 (zeta=0.777, peak +2.04%) */
    --ease-spring-soft: linear(
      0, 0.0905, 0.2795, 0.4847, 0.6645, 0.8034, 0.9006, 0.9625,
      0.9978, 1.0148, 1.0204, 1.0198, 1.0163, 1.0121, 1
    );
    /* k=500, c=24, m=0.8 (zeta=0.600, peak +9.21%) */
    --ease-spring-pop: linear(
      0, 0.1093, 0.344, 0.5992, 0.815, 0.967, 1.0547, 1.0908,
      1.0921, 1.0746, 1.0505, 1.0276, 1.0099, 0.9985, 0.9927, 0.991, 1
    );
  }
}
```

> **物理曲线使用铁律**：过冲型 `linear(...)`（`--ease-spring-*`）**仅允许绑定于 `transform`**（`scale`、`translate`、`rotate`）；`opacity` 一律使用 `ease` 或 `--ease-out-expo`（防止 `> 1` 的采样点在透明度通道被钳制造成视觉停滞）。

### 3.3 `motion.css` 标准工具类与 Vue `<Transition>` 契约

- `.interactive-press` / `.interactive-press-sm`：按下 `scale(0.97)` / `scale(0.94)`（`90ms`），松开以 `--ease-spring-snappy`（`220ms`）回弹。
- `.accordion-content` / `.accordion-content[data-open='true']` / `.accordion-inner`：CSS Grid `0fr → 1fr`（`220ms` `--ease-out-expo`）+ `opacity`。
- `.chevron-rotate` / `[data-open='true'] .chevron-rotate`：`transform: rotate(90deg)`（`150ms`）。
- `.check-path` / `[data-checked='true'] .check-path`：`stroke-dasharray: 24; stroke-dashoffset: 24 → 0`（`220ms` `--ease-out-expo` `60ms`）。
- `.animate-status-pulse`：`status-pulse 1.4s var(--ease-in-out-std) infinite`。
- `.progress-track-scale` & `.progress-shimmer`：`transform: scaleX(...)`（`transform-origin: left`）+ 单向轻流光。
- `.range-native`：纯 CSS 美化原生 `<input type="range">` 轨道与 Thumb `:active` 微扩（兼容 `.fill('84')`）。
- `.numeric-tick-bump`：`160ms` 微滑关键帧（仅 `transform` + `opacity`）。
- Vue `<Transition>` 类：`modal`（外层遮罩 `150ms` opacity，内层 `.clarity-panel` / `.clarity-card` `200ms` `--ease-spring-soft`）、`toast-slide`、`badge-pop`（`260ms` `--ease-spring-pop`）、`stage-fade`（**纯 `opacity` `150ms`**，绝不加 `transform`）、`dock-panel`、`wizard-forward` / `wizard-back`、`list-item`。

---

## 4. `main@394cdc9` 8 大场景动效审计与逐组件落地规范

| 场景与对应文件 | `main@394cdc9` 现行状态 | 动效落地规范 | 门禁与红线 |
| :--- | :--- | :--- | :--- |
| **1. 全局壳层与左侧常驻栏**<br>[App.vue](../src/App.vue)<br>[SidebarNav.vue](../src/components/SidebarNav.vue) | 已具备响应式侧栏、`quick-theme-btn`、`sidebar-models-badge`；错误条与通知瞬显；批量折叠 `v-if` 瞬切；运行圆点用 `animate-pulse`。 | 1) `App.vue` 错误条与 `global-notice` 包裹 `toast-slide`；<br>2) `SidebarNav` 批量子列表改用 `AccordionPanel` + 单 `<ChevronRight>` `.chevron-rotate`；<br>3) 运行圆点与就绪检测点改用 `.animate-status-pulse`；<br>4) 导航/历史/主题按钮附加 `.interactive-press`。 | `nav-config-section` 必须在 `nav-history-section` 之上；`UI-Q5` 禁 `--accent` 填底。 |
| **2. 首次引导向导**<br>[OnboardingWizard.vue](../src/views/OnboardingWizard.vue) | 5 步全屏向导（`preset`/`engines`/`asr`/`llm`/`summary`），切步瞬切，步骤圈静态变化。 | 1) 顶部 5 步圆圈完成态施加 `--ease-spring-pop` 微弹；<br>2) 3 张预设卡附加 `.interactive-press`；<br>3) 5 步内容区外包 `overflow-x-hidden` 并按前后方向应用 `wizard-forward`/`wizard-back`（`180ms`）；<br>4) `summary` 检测中改用 `.animate-status-pulse`。 | 严守 `e2e/readiness-onboarding.spec.ts`（`1024×680` 零溢出、Axe `wcag22aa`、`wizard-finish-btn` 点击后 `wizard` 立即卸载）。 |
| **3. 新建任务、就绪度门与吸底结算栏**<br>[NewTaskView.vue](../src/views/NewTaskView.vue)<br>[TargetLanguageSelector.vue](../src/components/TargetLanguageSelector.vue)<br>[CostSummaryPopover.vue](../src/components/CostSummaryPopover.vue) | 已落地就绪度门卡、`64px` 吸底结算栏、`.clarity-switch`；拖放区无内缩；文件表无入场；总费用数字跳变。 | 1) 拖放区 `dragOver` 施加 `scale-[0.992]` 磁吸；<br>2) 吸底结算栏 `cost-total-range` & `cost-total-tokens` 接入 `NumericTick`；<br>3) 就绪度门 `checking` 改用 `.animate-status-pulse`；<br>4) `.clarity-switch-track::before` 全局升级 `--ease-spring-snappy`；<br>5) `CostSummaryPopover` 明细改用 `AccordionPanel` + `NumericTick`。 | **契约 D**：`TargetLanguageSelector` 选 `__custom__` 必须同步渲染输入框并 `emit('')`；**`gate 2`**：`cost-total-range` 单文本节点可正则解析。 |
| **4. 任务详情、贴边右栏与流水线**<br>[TaskDetailView.vue](../src/views/TaskDetailView.vue)<br>[ResizableRightDock.vue](../src/components/ResizableRightDock.vue)<br>[PipelineStepList.vue](../src/components/PipelineStepList.vue) | 已落地 `ResizableRightDock`、4 段 Context Meter 与 `details.clarity-details`；3 Tab 硬切；右栏开合瞬切；3 个弹窗瞬显；步骤圆点静态。 | 1) `TaskDetailView` 3 Tab 接入 `SegmentedControl`（保持窄窗 `whitespace-nowrap`）+ 纯 `opacity` `stage-fade`；<br>2) `ResizableRightDock` 开合增加 `dock-panel` 过渡（`isResizing` 时禁用过渡）+ `dock-reset-width-toast` `toast-slide`；<br>3) `PipelineStepList` 既有 Context Meter 增补宽度平滑重算、KPI 接入 `NumericTick`、明细表接入 `AccordionPanel`；<br>4) 步骤完成态渲染 SVG `.check-path` + `--ease-spring-pop`，运行态用 `.animate-status-pulse`；<br>5) 3 个弹窗包裹 `<Transition name="modal">`。 | **契约 C**：保留 `task-cost-header`、`task-cache-hit-rate`；**`UX-G6-1`**：`1024×680` × 4 语种顶栏 `<= 56px` 且零溢出；**`UX-G1-3`**：Modal 维持 Axe 与 `useEscapeToClose`。 |
| **5. 万条字幕双栏校对**<br>[ProofreadTable.vue](../src/components/ProofreadTable.vue) | 已落地 `quality.rs` 告警、`全部/仅看需关注(N)`、全套快捷键与行内 `0s` 过渡。 | 1) **严格禁动画**：`cue-row` 及 4 个行内控件保持 `transitionDuration === '0s'`（仅 `0ms` 即时 `focus:shadow-[0_0_0_2px_var(--accent-soft)]`）；<br>2) `proofread-saved-badge` 包裹 `<Transition name="badge-pop">`；<br>3) `proofread-quality-summary` 等顶部计数接入 `NumericTick`（保留 `:data-issue-count`）。 | **`UX-G2-1` 红线**：`10,000` 条字幕真实 DOM `< 80` 行，行及 4 个子输入控件 `transitionDuration === 0`。 |
| **6. 样式暗房预览与 5 平级导出**<br>[StylePreviewPanel.vue](../src/components/StylePreviewPanel.vue) | 已落地等比暗房、`‹`/`›` 步进、5 张平级导出卡、3 轨道切换器；10 个滑块为默认原生样式；帧图瞬切；进度条用 `width`。 | 1) 10 个原生 `<input type="range">` 挂载 `.range-native`；<br>2) 底层视频帧切换使用 `140ms` `opacity` 交叉淡入防黑闪；<br>3) `libass` 精准帧淡入（`180ms`）+ 仅在精准帧激活时显示「按住对比实时层」按钮；<br>4) 5 平级导出卡附加 `.interactive-press`；<br>5) 导出进度条改为 `transform: scaleX()` + 运行态 `.progress-shimmer`。 | **`UX-G2-2` 红线**：`preview-primary-line` / `preview-secondary-line` `transitionDuration === '0s'`；**契约 C**：保留 `style-template-select` 与 5 个导出按钮 `data-testid`。 |
| **7. 批量任务队列与导出**<br>[BatchView.vue](../src/views/BatchView.vue) | 顶栏已有唯一 `batch-export-btn`；表格行内进度条用 `width`；勾选行无高亮；弹窗瞬显。 | 1) 表格行内进度条改为 `transform: scaleX()` + 运行态 `.progress-shimmer`；<br>2) 勾选行增加 `bg-active-bg/50` 柔高亮；<br>3) 顶栏 `batch-export-btn` 内嵌动态已选计数角标（`badge-pop`）；<br>4) `batch-export-modal` 包裹 `<Transition name="modal">`；<br>5) 顶部 3 列指标接入 `NumericTick`。 | **`UI-Q9` 红线**：单屏 `.btn-accent <= 1`；**`UX-G6-1`**：`1024×680` × 4 语种顶栏零溢出。 |
| **8. 模板、模块化引擎与设置**<br>[WorkflowPresetsView.vue](../src/views/WorkflowPresetsView.vue)<br>[ModelsEnginesView.vue](../src/views/ModelsEnginesView.vue)<br>`config-modules/*`<br>[SettingsView.vue](../src/views/SettingsView.vue)<br>[ToastBanner.vue](../src/components/ToastBanner.vue) | `WorkflowPresetsView` 已接入右栏；`ModelsEnginesView` 3 Tab 带状态点；`BaseEnginesModule` + `AsrConfigModule` 有 3 处 `width` 进度条；`EngineImportModal` 瞬显；`ToastBanner` 无悬停暂停。 | 1) 横向资源卡与步进器附加 `.interactive-press`；<br>2) `ModelsEnginesView`（3 Tab + 圆点插槽）与 `SettingsView` 接入 `SegmentedControl`；<br>3) `BaseEnginesModule`（FFmpeg）与 `AsrConfigModule`（Whisper CLI & 模型）3 处进度条升级为 `scaleX()` + `.progress-shimmer`；<br>4) `EngineImportModal` 包裹 `<Transition name="modal">`；<br>5) `SettingsView` 强调色圆点勾选态加 `--ease-spring-pop` + 并发数/WCAG 徽章接入 `NumericTick`；<br>6) `ToastBanner` 增加 `<Transition name="toast-slide">` + Hover/Focus-within 暂停计时。 | **契约 A & E**：`ACCENT_PRESETS` 与 `--accent` 即时写入不变；保持 6 个 View 独立 `mount()` 能力。 |

---

## 5. 核心共享动效原语契约（4 个零依赖原语）

1. **`src/components/AccordionPanel.vue`**
   - Props：`open: boolean`、`unmountWhenClosed?: boolean`（默认 `false`）。
   - DOM：`.accordion-content :data-open="open"` > `.accordion-inner` > `<slot />`。
2. **`src/components/SegmentedControl.vue`**
   - Props：`modelValue: string`、`options: Array<{ id: string; label: string; testId?: string; disabled?: boolean; dotClass?: string }>`、`ariaLabel?: string`、`size?: 'sm' | 'md'`。
   - Emits：`update:modelValue(id: string)`。
   - 约束：保留 `role="tablist"`、`role="tab"`、`aria-selected`、`:data-testid="opt.testId"`；选中按钮保留 `bg-surface shadow-tab text-ink font-semibold`（兼容 `gate_components.spec.ts` 与 `UI-Q5`）；支持可选 `dotClass` 渲染左侧状态圆点（适配 `ModelsEnginesView`）；`whitespace-nowrap` 防窄窗折行。
3. **`src/components/NumericTick.vue`**
   - Props：`value: string | number`、`throttleMs?: number`（默认 `180`）。
   - DOM：单文本节点 `<span>{{ displayedValue }}</span>` + `.tabular-nums`，数值变更时短暂触发 `.numeric-tick-bump`，同时 DOM `textContent` 同步精确。
4. **`src/components/ToastBanner.vue`（增强版）**
   - 保持既有 Props（`message`, `tone`, `durationMs`）与 `@close`、`role="status"`、`aria-live="polite"`。
   - 增强：外层包裹 `<Transition name="toast-slide">`，绑定 `@mouseenter` / `@focusin` 暂停消失定时器，`@mouseleave` / `@focusout` 恢复剩余计时。

---

## 6. 可量化动效门禁（`G3-MOTION`：`M-Q1 ~ M-Q6`）

| 门禁编号 | 性质 | 量化约束 | 执行载体（复用或增量） |
| :--- | :--- | :--- | :--- |
| **`M-Q1`** | 静态源码 | `src/styles/motion.css` 存在且声明 `--dur-smooth`、`--dur-ambient`、`--ease-in-out-std`、`--ease-spring-snappy`、`--ease-spring-soft`、`--ease-spring-pop`、`--scale-press` 及 `@supports (transition-timing-function: linear(0, 1))` 块，并在 `src/main.ts` 引入；全仓维持 `transition-all === 0` | 扩展 `scripts/check-ui-standards.mjs`（复用 `UI-Q2`、`UI-Q4`） |
| **`M-Q2`** | 运行时性能 | `ProofreadTable` 加载 `10,000` 条字幕真实 DOM `< 80` 行，行及 4 个子输入框 `transitionDuration === '0s'` | **直接复用** `e2e/ux-gates.spec.ts` `ux_g2_1` |
| **`M-Q3`** | 运行时同步 | `StylePreviewPanel` 预览字幕节点 `transitionDuration === '0s'` | **直接复用** `e2e/ux-gates.spec.ts` `ux_g2_2` |
| **`M-Q4`** | 组件单测 | `NumericTick` 单文本节点契约；`ToastBanner` 悬停/聚焦暂停计时；`AccordionPanel` `data-open`；`SegmentedControl` `role="tablist"` 与 `dotClass` | 新增 `src/__tests__/motion_primitives.spec.ts` |
| **`M-Q5`** | E2E 稳定性 | 5 个 Modal 与向导切步动画时长 `<= 220ms`；`ResizableRightDock` 拖拽 `isResizing` 期间零过渡延迟；Axe `wcag22aa` 零违规；`1024×680` × 4 语种零溢出 | **复用 + 轻扩展** `e2e/ux-gates.spec.ts`、`e2e/gates.spec.ts`、`e2e/readiness-onboarding.spec.ts` |
| **`M-Q6`** | 无障碍降级 | `prefers-reduced-motion: reduce` 下核心交互与向导/原语过渡 `<= 1ms` 且全流程可操作 | **直接复用** `e2e/ux-gates.spec.ts` `ux_g3_1` |
