# mini-sub-tran UI 布局规范（v2.0）

> **适用范围**：`mini-sub-tran` 全部桌面端视图（`src/App.vue`、`src/views/*.vue`、`src/components/**/*.vue`）  
> **视觉与交互基准**：[ui-layout-v2.html](file:///d:/workspace/mini-sub-tran/docs/prototypes/ui-layout-v2.html)（方案二：无缝统一画布 + `1200px` 居中舞台 + 单元卡片 / 无卡片校对 + Antigravity 贴边可伸缩右栏）  
> **协同规范**：色彩/字号/组件见 [ui-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ui-design-system.md)，交互效率/无障碍/快捷键见 [ux-design-system.md](file:///d:/workspace/mini-sub-tran/docs/ux-design-system.md)

---

## 1. 布局哲学与 6 大核心原则

1. **开屏即工作区，零装饰噪音**：不设落地页 Banner、不设静态指标装饰条、不暴露内部技术枚举名。
2. **无缝统一画布（Seamless Unified Canvas）**：主工作区底色统一使用 `--bg-app`（Light `#FFFFFF` / Dark `#1C1C1E`），仅通过左侧边栏（`--bg-sidebar`）与单层单元卡片（`--bg-surface` + `1px` `--border-hairline` + `--shadow-card`）建立克制层次。
3. **全站统一居中舞台与三线对齐**：所有居中流式内容统一约束在 `.stage-inner`（`max-width: 1200px`、`margin-inline: auto`、`padding-inline: 24px`），并强制 `scrollbar-gutter: stable`，确保顶栏内容、主体卡片与吸底操作栏左右严格三线对齐，切换页面/页签零横向抖动。
4. **单层单元卡片 vs 无卡片通栏工作表**：
   - 除「字幕校对」保持**全高无卡片通栏工作表**外，其余所有页面与子页签一律采用**单层单元卡片**组织信息块；
   - **严禁卡片套卡片**（Nested Card Cages）：卡片内部列表只允许使用 `1px` `--border-soft` 水平分割线（`divide-y`）或结构化表格（`.clarity-table`）。
5. **消灭“左轻右重 / 左长右短”断腿布局**：
   - 少项资源选择器（1–5 项，如工作流模板、LLM 提供商、云端 ASR 提供商）**禁止使用 `4:8` 左侧竖栏**，一律采用**顶部横向资源卡片条**；
   - 表单配置页（如新建任务、应用设置）优先单列居中 + 底部吸底结算栏，禁止人为强拆左右双栏制造死白。
6. **主内容居中 + 辅助检查器右贴边可伸缩**：节点运行详情、节点参数编辑、字幕样式调参等高频上下文面板，统一承载于窗口最右侧的 **`ResizableRightDock`**（满高通底、可拖拽调宽、双击复原、顶栏单入口折叠），严禁在步骤行内纵向展开巨型表单导致流程骨架跳动。

---

## 2. 桌面全局壳层拓扑与滚动所有权

### 2.1 根壳层结构（`src/App.vue`）

```text
┌─────────────────────────┬───────────────────────────────────────────────────────────────┐
│ SidebarNav              │ <main class="flex-1 min-w-0 flex flex-col overflow-hidden">   │
│ w-[212px] xl:w-[236px]  ├───────────────────────────────────────────────────────────────┤
│ h-screen shrink-0       │ [可选] Global Error Banner / Global Notice (shrink-0)         │
│ bg-sidebar border-r     ├───────────────────────────────────────────────────────────────┤
│                         │ Active View Container (flex-1 min-h-0 flex flex-col           │
│ · 品牌顶栏 (h-12/48px)   │                        overflow-hidden)                       │
│   + 浅/深色快捷切换      │   ├─ WorkspaceHeader (h-12 / 48px, shrink-0)                  │
│ · + 新建任务 (.btn-accent)│   ├─ View Body (flex-1 min-h-0 ...)                           │
│ · 工作区配置 (置顶固定)   │   │    ├─ 流式页：.fluid-scroll > .stage-inner                │
│ ─────────────────────── │   │    ├─ 校对页：Toolbar + .stage-inner > 虚拟滚动体           │
│ · 历史任务 (独立滚动)     │   │    └─ 分屏页：中栏(.stage-inner) | Resizer | RightDock     │
│                         │   └─ [可选] Sticky Footer Bar (h-16 / 64px, shrink-0)          │
└─────────────────────────┴───────────────────────────────────────────────────────────────┘
```

### 2.2 滚动所有权规则（强制）

| 层级 | `overflow` 规则 | 原因 |
| :--- | :--- | :--- |
| `html`, `body`, `#app` | `height: 100%; overflow: hidden;` | 桌面应用原生视口锁死，禁止出现浏览器整页双滚动条 |
| `App.vue` `<main>` 及视图外包层 | `flex-1 min-h-0 flex flex-col overflow-hidden` | **严禁在 `App.vue` 外包层设 `overflow-y-auto`**，否则吸底栏与满高贴边右栏均失效 |
| 每个 View 根节点 | `flex-1 min-h-0 flex flex-col overflow-hidden` | 保证 View 独立挂载与嵌入 `App.vue` 行为完全一致 |
| 可滚动内容区域 | `.fluid-scroll`（`overflow-y: auto; scrollbar-gutter: stable;`） | 预留滚动条槽位，切页/切子 Tab 时内容宽度恒定零抖动 |
| 右侧停靠栏滚动体 | `.thin-scroll`（`overflow-y: auto; scrollbar-gutter: stable;`） | 右栏与中栏完全独立滚动，互不干扰 |

---

## 3. 居中舞台、顶栏双模式与尺寸体系

### 3.1 核心布局变量与常量

| 规范项 | 规范值 | 说明 |
| :--- | :--- | :--- |
| 居中舞台上限宽 `--stage-max-w` | `1200px` | 全站唯一舞台上限，大屏居中克制、中屏充分利用 |
| 舞台水平内边距 `.stage-inner` | `24px`（`px-6`） | 与顶栏内容、正文单元卡、吸底栏严格共用 |
| 侧边栏宽度 | `< 1280px: 212px` / `>= 1280px: 236px` | 兼顾 `1024×680` 窄窗零溢出与宽屏舒适阅读 |
| 统一顶栏高度 `WorkspaceHeader` | `48px`（`h-12`，红线 `<= 56px`） | 严格单行不折行，底部 `1px solid var(--border-hairline)` |
| 吸底结算栏高度 | `64px`（`h-16`） | 仅用于「新建字幕任务」，顶部 `1px` 分割线 + `bg-elevated` 毛玻璃 |
| 页面垂直节奏 | `py-5 space-y-5`（`20px`） | 样式预览全高屏采用 `py-4 gap-4`（`16px`）以最大化视口高度 |
| 卡片内边距 | 头部 `px-5 py-3.5`，内容 `p-5`（紧凑工作区 `p-4`） | 遵循 `4px` 基准网格 |
| 标准表单控件高度 | 标准 `36px`，紧凑表内/工具栏 `30px–32px` | 同一表单行内控件高度与基线强制齐平 |
| 根字号纪律 | **`html` 保持默认 `16px`（`1rem = 16px`）** | 严禁设置 `html { font-size: 13px }`，确保 `text-xs` 恒为 `12px`、`text-sm` 恒为 `14px` |

### 3.2 `WorkspaceHeader` 双对齐模式

1. **居中对齐模式（`centered = true`，默认）**
   - **适用视图**：新建任务、批量任务队列、模型与引擎、应用设置。
   - **结构**：外层 `<header>` 占满主工作区全宽并绘制通栏底边 `hairline`；内部标题与操作按钮包裹在 `.stage-inner` 中，与下方单元卡左右边缘像素级对齐。
2. **全宽贴边模式（`centered = false`）**
   - **适用视图**：任务详情、工作流模板（包含贴边 `ResizableRightDock` 的页面）。
   - **结构**：内部采用全宽 `px-4 xl:px-5` 左右两端分布，使最右侧的「右栏展开/收起按钮」自然落于贴边右栏正上方。
3. **标题截断与窄窗让位规则**：
   - 超长文件名必须使用 `truncateMiddleFilename()` 保留头尾及扩展名/集数后缀，并通过 `:title` 暴露完整名称；
   - 次要元数据（语言对、媒体时长）在 `< xl` 视口自动隐藏，右栏开关按钮在 `< xl` 视口隐藏文字标签仅保留图标与 `aria-label` / `:title`。

---

## 4. 卡片边界与视觉层级纪律

### 4.1 全局卡片使用矩阵

| 视图 / 子页签 | 容器策略 | 理由 |
| :--- | :--- | :--- |
| **新建字幕任务** | 单层单元卡 × 3（文件表 / 任务参数 / 处理流程预览）+ 吸底结算栏 | 三段任务配置边界清晰，空态拖放区转有文件表格自然衔接 |
| **批量任务队列** | 单层单元卡 × 2（3 列指标卡 / 结构化任务表卡） | 汇总指标与批量操作表层次分明 |
| **任务详情 · 处理流程** | 中栏单层单元卡 × 2（Context Meter 卡 / 步骤列表卡）+ 贴边右栏 | 费用遥测与流程骨架隔离清晰，详情参数在右栏展开不撑高主干 |
| **任务详情 · 字幕校对** | **全站唯一无卡片全高通栏工作表**（无外框/无阴影，居中于 `.stage-inner`） | 最大化双栏字幕浏览行数与编辑专注度，支持万条虚拟滚动 |
| **任务详情 · 字幕样式与导出** | 中栏单层单元卡 × 2（上 `flex-1` 预览舞台 / 下 `shrink-0` 5 平级导出卡）+ 贴边右栏 | 画面暗房与导出控制区边界明确，且与右侧 8+8 样式栏严格等高 |
| **工作流模板** | 顶部横向模板卡片条 + 中栏单层单元卡 × 2（基础信息 / 节点流水线）+ 贴边右栏 | 消灭少项左竖栏死白，参数编辑移入右栏 |
| **模型与引擎（4 子页签）** | 共享同一 `.stage-inner` 顶部 Segmented Tabs + 各 Tab 单层单元卡（最多 2 张） | 4 页签切换宽度与滚动槽位完全一致，零跳动 |
| **应用设置** | 3 张单列分组单元卡（语言与外观 / 导出与并发 / 任务缓存空间） | 左右扫描动线一致，即时生效与手动保存分区明确 |

### 4.2 严禁项
- **禁止卡片套卡片**：单元卡内部列表（文件行、流程步骤行、设置行、模型表、引擎清单表）只用 `border-soft` 分割线或浅底色块（`bg-surface-muted/60`），不加额外阴影与描边盒。
- **单屏强调色预算（`UI-Q9`）**：任意时刻 `<main>` 可见区域内 `.btn-accent` 实心按钮数量 **`<= 1`**；导航项、模板卡、提供商卡、导出格式单选卡的选中态一律使用 `bg-active-bg` + `text-active-fg`（或 `border-accent` 细边），Segmented Tabs 选中态一律使用 `bg-surface` + `shadow-tab`。

---

## 5. 可拖拽贴边右栏规范（`ResizableRightDock`）

统一用于 **处理流程（节点详情/参数）**、**字幕样式与导出（样式参数）**、**工作流模板（节点参数）** 三处。

### 5.1 几何与尺寸约束

| 参数 | 处理流程 | 字幕样式与导出 | 工作流模板 |
| :--- | :--- | :--- | :--- |
| 默认状态 | 展开（`open = true`） | **默认展开**（`open = true`） | 展开（`open = true`） |
| 默认宽度 `defaultWidth` | `390px` | `400px` | `390px` |
| 最小宽度 `minWidth` | `300px` | `320px` | `300px` |
| 最大宽度 `maxWidth` | `min(580px, floor(viewportW * 0.42))` | `min(580px, floor(viewportW * 0.42))` | `min(580px, floor(viewportW * 0.42))` |
| 持久化键 `storageKey` | `dock-width-pipeline` | `dock-width-style` | `dock-width-presets` |

### 5.2 交互与结构规范
- **贴边通底**：位于视图主体 Flex 容器最右侧，`h-full shrink-0 bg-surface flex flex-col min-h-0 overflow-hidden`；左侧紧贴 `6px` 隐形拖拽热区 `.dock-resizer`（视觉呈现 `1px` `border-hairline`，Hover/拖拽态高亮为 `2px` `--accent`）。
- **拖拽与复原**：支持鼠标/触摸拖拽及键盘方向键微调（`role="separator"`, `aria-orientation="vertical"`, `tabindex="0"`）；拖拽期间 `body.is-resizing` 禁用文本选中；**双击分割线**一键重置为 `defaultWidth` 并弹出轻提示。
- **单入口折叠**：右栏内部不放置重复关闭按钮，完全由顶栏最右侧开关按钮控制（激活态呈现 `--active-bg` / `--active-fg` 柔和高亮，图标在 `PanelRightClose` / `PanelRightOpen` 间切换）。
- **自动联动**：
  - 点击流程步骤行且右栏处于收起态时，自动展开右栏；
  - 样式页右栏开合或拖拽宽度变化时，触发中栏暗房视口 `ResizeObserver` 立即重算原视频画布尺寸；
  - 右栏收起时，中栏内容自动在扩大的工作区中保持 `.stage-inner` 水平居中。
- **内部三段结构**：顶部固定标题栏（`px-5 py-3 border-b border-hairline shrink-0`）+ 中部独立滚动体（`flex-1 min-h-0 thin-scroll px-5 py-4`）+ 可选底部固定动作栏（`px-5 py-3 border-t border-hairline shrink-0`）。

---

## 6. 全站 6 大标准布局模式库

### 模式 A：顶部横向资源选择条（替代 `4:8` 竖分栏）
- **适用**：工作流模板（`grid-cols-2 lg:grid-cols-4 gap-3`）、LLM 提供商与云端 ASR 提供商（`grid-cols-2 lg:grid-cols-3 gap-3`）。
- **结构**：每张资源卡单层浅底圆角 `10px`，第一行「名称（截断）+ 状态/默认胶囊」，第二行「辅助元信息（步数/模型数/模型 ID）」；末尾固定一张 `border-dashed` 虚线 `+ 新增` 卡。

### 模式 B：12 列表单栅格与标签行齐平规范
- 表单统一采用 `grid-cols-12 gap-4`（常规 3 列为 `4:4:4`，名称 + URL 为 `4:8`，API Key + 默认模型为 `8:4`）。
- 若同一行中某列 Label 右侧包含快捷链接（如「编辑模板 →」「一键填入 hf-mirror.com」），该行全部列的 Label 容器必须统一设置 `h-5 flex items-center justify-between mb-1.5`，严禁输入框错位。
- `TargetLanguageSelector` 平时仅占单行 `36px`，仅在选中「自定义语言」时展开自定义输入框。

### 模式 C：扁平流水线步骤列表（`divide-y`）
- 单层外框内每行固定 `px-5 py-3 flex items-center justify-between gap-3`：
  - 左侧：序号或 `8px` 状态圆点 + 第一行「步骤名 + 状态胶囊（运行态附 `%`）」+ 第二行「可读配置/引擎副文案」；
  - 右侧：等宽费用/Token 摘要 + 排序/删除图标按钮（固定前置步骤隐藏）+ 启停拨动开关 + 快捷动作按钮（如「从此步重跑」）。
- 选中行以 `bg-active-bg` 与步骤名 `text-active-fg` 高亮，严禁行内向下展开大段表单。

### 模式 D：4 段式交互 Context Meter 费用遥测卡
- 顶行：左 3 组等宽 KPI（总费用、总 Token、缓存命中率 + 节省金额），右「展开/收起分步明细」按钮。
- 中段：`h-2.5 rounded-full overflow-hidden flex gap-0.5` 4 分段横条（常规输入 `#007AFF`、缓存命中 `#059669`、输出 `#0284C7`、思考 `#D97706`）+ 下方交互图例；悬停任一段/图例时，其余 3 项透明度平滑降至 `0.30`（仅过渡 `opacity`）。
- 数学与无障碍约束：缓存命中从 `prompt_tokens` 扣除、思考 Token 从 `completion_tokens` 扣除，4 段占比之和恒为 `100%`；图例文字使用满足 WCAG AA（`>= 4.5:1`）的语义文字色（`text-ink-secondary`、`text-emerald-700/300`、`text-sky-700/300`、`text-amber-700/300`）。

### 模式 E：原视频等比暗房预览 + 5 平级导出卡
- **等比暗房视口**：外层浅灰暗房居中容器，内层画布通过 `ResizeObserver` 按真实视频分辨率 `(W, H)` 实时计算：
  - `scale = Math.min(availW / W, availH / H)`
  - `frameW = Math.floor(W * scale)`, `frameH = Math.floor(H * scale)`
  - 字幕叠加层按 `frameH / H` 比例缩放字号、边距与描边，**严格零 `transition`**，实现 `16:9`、`9:16`、`4:3`、`21:9`、`1:1` 均不变形且 0ms 实时联动。
- **5 平级单选导出区**：`.SRT` / `.ASS` / `软字幕 MKV` / `软字幕 MP4` / `硬字幕 MP4` 以 `role="radiogroup"` 5 张平级单选卡呈现（`grid-cols-2 sm:grid-cols-3 xl:grid-cols-5 gap-2`），下方一行左为当前格式样式支持/硬件编码器说明胶囊与描述，右为**唯一动态 `.btn-accent` 主按钮**，底部按需显示后台导出任务进度条列表。
- **右侧 8+8 轨道切换**：主/副字幕 8+8 完整控件正上方固定 3 段式轨道切换器（`同时展开 | 仅主字幕 | 仅副字幕`，默认「同时展开」）。

### 模式 F：单列分组设置卡（左侧说明 + 300px 固定控件列）
- 适用于应用设置页：卡片头带生效机制胶囊（`即时生效` / `修改后点击保存`）；卡片内每行使用 `px-5 py-3.5 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4 sm:gap-6`，左侧标题 + 单行说明（行宽 `<= 65ch`），右侧固定 `sm:w-[300px] shrink-0` 控件区。

---

## 7. 全站 6 大视图布局蓝图速查表

| 视图 | 顶栏模式 | 主体结构 | 唯一 `.btn-accent` 归属 |
| :--- | :--- | :--- | :--- |
| **1. 新建字幕任务** | `centered = true`（右侧：选择文件、清空列表） | `.stage-inner` 单列 3 单元卡（媒体拖放/文件表 + 12 列任务参数 + 扁平流程预览）+ `64px` 吸底结算栏 | 吸底栏右侧「开始生成字幕 / 创建批量任务」 |
| **2. 批量任务队列** | `centered = true`（右侧：批量导出 CTA） | `.stage-inner` 单列 2 单元卡（3 列费用指标条 + 6 列结构化批量任务表） | 顶栏右侧「一键批量套用样式并导出 (N)」 |
| **3. 任务详情** | `centered = false`（左：返回批量/中间截断名/状态；右：3 Segmented Tabs + 暂停/继续 + 右栏伸缩按钮） | • **流程**：`.stage-inner`（Context Meter 卡 + 流程步骤卡）\| `RightDock (390px)`<br>• **校对**：无卡片工具栏 + `.stage-inner` 虚拟滚动表（`ROW_HEIGHT = 68`）<br>• **样式**：`.stage-inner`（上暗房预览卡 + 下 5 平级导出卡）\| `RightDock (400px)` | • 流程：「保存流程变更」<br>• 校对：「下一步：字幕样式与导出 →」<br>• 样式：导出区动态主 CTA |
| **4. 工作流模板** | `centered = false`（右：次级「新建模板」+ 右栏伸缩按钮） | `.stage-inner`（横向模板条 + 基础信息卡 + 节点流水线卡）\| `RightDock (390px)` | 仅自定义模板可见的「保存」按钮（内置模板为 `0` 个） |
| **5. 模型与引擎** | `centered = true`（仅标题副标题） | `.stage-inner` 顶部 4 项 Segmented Tabs + 4 个子 Tab（LLM 横条+连接卡+模型表 / 云端 ASR 横条+连接卡或空态 / 本地 Whisper 状态卡+推理卡 / 引擎清单表+镜像代理卡） | 每个子 Tab 仅 1 个「保存配置/设置/镜像与代理」主按钮 |
| **6. 应用设置** | `centered = true`（未保存胶囊 + 保存按钮） | `.stage-inner` 3 张单列单元卡（语言与外观 / 导出与并发 / 任务缓存警示卡） | 顶栏右侧「保存设置」 |

---

## 8. 响应式与窄窗适配矩阵

最小支持窗口为 `980×640`，自动化门禁覆盖 `1024×680`（4 语种）、`1280×800`、`1920×1080`：

| 视口宽度 | 侧边栏宽 | 主工作区宽 | 关键响应式适配规则 |
| :--- | :--- | :--- | :--- |
| **`1024×680`**（窄窗门禁） | `212px` | `812px` | • `TaskDetailView` 顶栏隐藏语言对/时长与右栏开关文字（仅留图标）<br>• 右栏宽度自动上限钳制为 `<= 42%` 视口（约 `320px–340px`）<br>• 样式页 5 导出卡自适应 `grid-cols-2 sm:grid-cols-3`，双语排布自适应 `grid-cols-2`<br>• 所有页面 `scrollWidth <= clientWidth`，顶栏高度恒为 `48px <= 56px` |
| **`1280×800`**（标准笔记本） | `236px` | `1044px` | • 居中页左右各保留 `24px` 边距，内容宽度 `996px`<br>• 样式页中栏约 `644px` + 右栏 `400px`，5 导出卡单行完整铺开 |
| **`1920×1080`+**（宽屏桌面） | `236px` | `1684px` | • 居中页稳定锁定 `max-width: 1200px` 居中，杜绝表单过度拉宽<br>• 分屏页右栏贴窗口最右侧可拖至 `580px`，中栏内容仍在剩余空间居中 |

---

## 9. 布局合规自检清单（交付门禁对照）

- [ ] **壳层与防抖动**：`App.vue` 视图承载层为 `overflow-hidden`，所有流式区使用 `.fluid-scroll`（`scrollbar-gutter: stable`），跨页与子 Tab 切换零横向跳动。
- [ ] **三线对齐**：`NewTask` / `Batch` / `Models` / `Settings` 的顶栏内容、单元卡与吸底栏全部对齐至 `.stage-inner`（`1200px`）。
- [ ] **卡片边界**：除 `ProofreadTable` 为无卡片通栏工作表外，全站统一单层 `.clarity-card`，零卡片套卡片。
- [ ] **右栏统一体验**：3 处 `ResizableRightDock` 贴边满高、可拖宽（`300/320–580px`）、双击复原、顶栏单入口折叠、支持键盘无障碍。
- [ ] **窄窗与多语种**：`1024×680` 下 `zh-CN` / `zh-TW` / `en-US` / `ja-JP` 零水平溢出，顶栏单行 `<= 56px`。
- [ ] **性能与零滞后红线**：`ProofreadTable` 万条字幕 DOM `< 80` 行、行内零 `transition`、原文/译文 `>= 14px`；`StylePreviewPanel` 叠加层零 `transition` 且严格锁定原视频宽高比。
- [ ] **门禁全绿**：`pnpm.cmd check:ui`、`pnpm.cmd check:workflow`、`pnpm.cmd typecheck`、`pnpm.cmd test:unit`、`pnpm.cmd test:e2e`（含 `gates.spec.ts` 与 `ux-gates.spec.ts`）、`pnpm.cmd build` 全部通过。
