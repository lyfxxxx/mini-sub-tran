# mini-sub-tran UI 设计系统与现行界面问题审计

> **文档来源与基准**
> - **原型基准**：[ui-style-explorer.html](file:///c:/Users/89462/.gemini/antigravity/brain/70d68a68-54a7-428a-a1df-34e25ca17511/ui-style-explorer.html)（重点提取已确认采用的 `native` 原生清透风，并在附录保留 `precision` 与 `studio` 两套备选主题色板）
> - **产品规格**：[2026-11-28-mini-sub-tran-design.md](file:///d:/workspace/mini-sub-tran/docs/superpowers/specs/2026-11-28-mini-sub-tran-design.md)
> - **设计准则**：[gemini-frontend-design/SKILL.md](file:///C:/Users/89462/.gemini/config/skills/gemini-frontend-design/SKILL.md)
> - **现行代码与实拍对照**：`src/**`、`tailwind.config.ts`、`index.html` 与 `shots/*.png`（10 张桌面端运行截图）

---

## 1. 概述与视觉方向

### 1.1 定位与开屏原则
`mini-sub-tran` 是一款轻量跨平台桌面双语字幕生成与合成工作台（Tauri 2 + Vue 3）。根据 `gemini-frontend-design` **“工具型应用开屏即工作区（Skip a hero banner when immediacy is the point）”** 原则：
- **零营销横幅**：应用打开直接进入「左栏导航 + 右栏实时工作区」，不设落地页 Banner 或装饰性指标条。
- **高信噪比桌面质感**：在原型的三套风格中，规格书已确立以 **`native`（原生清透风 / macOS Apple 现代桌面质感）** 为主基调——通过柔和面色分层、克制的圆角与极细边框承载多步骤工作流与双栏字幕校对，避免在 Windows / Linux 普通屏上丢失边界，也不抢视频画面与字幕颜色焦点。

### 1.2 核心视觉准则
1. **单屏强调色预算（Accent Budget）**：高饱和强调色 `--accent` 只用于**唯一主 CTA** 与焦点边框；导航选中项、列表选中项必须使用柔和高亮 `--active-bg` + `--active-fg`，Segmented Tabs 使用浮起卡片 `--bg-surface` + `--shadow-tab`。
2. **严格字号纪律**：正文严格收敛为 **3 级核心字号**（`16px / 14px / 13px`）+ **1 级桌面密集工具辅助字号**（`12px`），彻底淘汰 `< 12px` 的 `10px / 11px` 微小文字。
3. **零装饰性 UI 噪音**：移除静态装饰胶囊、内部技术枚举徽章、`ALL CAPS` 微标签与卡片套娃（Nested Card Cages）。
4. **无障碍对比度底线**：所有正文、次级文字、强调色文字与按钮前景均须满足 WCAG 2.1 AA（`>= 4.5:1`）。
5. **显式微动效**：过渡时间控制在 `140ms–220ms`，使用平滑减速曲线 `cubic-bezier(0.22, 1, 0.36, 1)`，严禁 `transition: all`，并强制尊重 `@media (prefers-reduced-motion: reduce)`。

---

## 2. 配色系统与主题 Token

### 2.1 主主题：原生清透风（`native`）浅色 & 深色 Token 表

> 下表将原型 `THEMES.native` 变量映射为生产级 CSS 变量（`src/styles/theme.css`）与 Tailwind 语义色（`tailwind.config.ts`）。

| 语义角色 | 原型变量 | 推荐 CSS 变量 | Light 模式色值 | Dark 模式色值 | 用途与对比度说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **主画布背景** | `--app-bg` | `--bg-app` | `#FFFFFF`（或 `#F5F5F7` 分层） | `#1C1C1E` | 右侧主工作区底色；若主画布用 `#F5F5F7` 衬托白色卡片，则侧边栏须加深或保留独立透明分层，避免与主画布无色差 |
| **左侧边栏** | `--app-sidebar` | `--bg-sidebar` | `#F5F5F7` | `#242426` | 左侧导航与历史任务区底色，与主画布形成清晰面色边界 |
| **卡片/浮层面** | `--app-card` | `--bg-surface` | `#FFFFFF` | `#2C2C2E` | 表单卡片、步骤卡片、表格容器、Segmented Active Tab |
| **柔和次级面** | `--app-subtle` | `--bg-surface-muted` | `#F2F2F7` | `#333336` | 次级按钮底色、表头背景、Segmented Control 外轨、内嵌浅色子区块 |
| **浮起毛玻璃面** | — | `--bg-elevated` | `rgba(255, 255, 255, 0.94)` | `rgba(44, 44, 46, 0.94)` | 弹窗（Modal）、气泡浮层（配合 `backdrop-filter: blur(18px)`） |
| **输入框底色** | `--app-input` | `--bg-input` | `#F9F9FB` | `#1C1C1E` | 浅色下略微压暗以区分纯白卡片；深色下沉入卡片内部形成凹陷感 |
| **主文本** | `--app-fg` | `--text-primary` | `#1D1D1F` | `#F5F5F7` | 标题、正文、输入值、重要数值 |
| **次级文本** | — | `--text-secondary` | `#4B5563` | `#D1D5DB` | 表单 Label、副标题、导航默认项（对比度 `> 7:1`） |
| **弱化辅助文本** | `--app-muted` | `--text-muted` | `#6E6E73` | `#98989D` | 占位符、辅助提示、时间戳、路径；Light 白底对比度 `5.07:1`，Dark `#2C2C2E` 上对比度 `5.07:1`（均满足 AA） |
| **常规细边框** | `--app-border` | `--border-hairline` | `rgba(0, 0, 0, 0.08)` | `rgba(255, 255, 255, 0.10)` | 卡片描边、区域分割线、表单默认边框 |
| **微弱内分割线** | `--app-border-soft` | `--border-soft` | `rgba(0, 0, 0, 0.05)` | `rgba(255, 255, 255, 0.06)` | 卡片内部列表分隔、表格行分隔 |
| **强边框 / 悬停边框** | — | `--border-strong` | `rgba(0, 0, 0, 0.16)` | `rgba(255, 255, 255, 0.18)` | 拖放区虚线框、按钮 Hover 边框、焦点外框 |
| **悬停交互面** | `--app-hover` | `--bg-hover` | `rgba(0, 0, 0, 0.04)` | `rgba(255, 255, 255, 0.07)` | 导航项、列表行、幽灵按钮 Hover 底色 |
| **选中态柔和高亮背景** | `--app-active-bg` | `--active-bg` | `rgba(0, 122, 255, 0.11)` | `rgba(10, 132, 255, 0.20)` | 导航选中项、模板/提供商列表选中项、校对当前行（由用户强调色动态派生） |
| **选中态 / 链接文字色** | `--app-active-fg` | `--active-fg` / `--accent-text` | `#0066D6` | `#64B5FF` | 选中态文字、文字链接按钮（Light 白底对比度 `5.47:1`，Dark 暗底 `7.8:1+`） |
| **品牌强调色** | `--app-accent` | `--accent` | `#007AFF` | `#0A84FF` | 唯一主 CTA 背景、进度条、滑块与复选框 `accent-color`、焦点环 |
| **强调色按钮前景** | `--app-accent-fg` | `--accent-fg` | `#FFFFFF`（动态计算） | `#FFFFFF`（动态计算） | 主 CTA 按钮内部文字与图标，按 WCAG 2.1 `>= 4.5:1` 自动选 `#FFFFFF` 或 `#111827` |

### 2.2 可调强调色与无障碍派生规则

应用支持 6 套内置强调色及任意 Hex 自定义色（定义于 `src/composables/useTheme.ts`）：

| 预设 ID | 名称 | 基准 Hex (`Light`) | 建议 `Dark` 适配值 | 按钮前景 (`--accent-fg`) | 浅色文字链接色 (`--accent-text`) 说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `blue` | 系统蓝（默认） | `#007AFF` | `#0A84FF` | `#FFFFFF` | 需加深至 `#0066D6`（`#007AFF` 白底对比度仅 `4.02:1`） |
| `indigo` | 靛紫 | `#5856D6` | `#5E5CE6` | `#FFFFFF` | `#4A48C4`（白底 `>= 5.8:1`） |
| `emerald` | 翠绿 | `#34C759` | `#30D158` | `#111827` | **必须加深**（`#34C759` 白底仅 `2.2:1`，建议深绿 `#15803D`） |
| `amber` | 琥珀橙 | `#FF9500` | `#FF9F0A` | `#111827` | **必须加深**（`#FF9500` 白底仅 `2.15:1`，建议 `#B45309`） |
| `rose` | 玫瑰红 | `#FF2D55` | `#FF375F` | `#FFFFFF` | 加深至 `#BE123C`（满足 `>= 4.5:1`） |
| `graphite` | 石墨灰 | `#636366` | `#8E8E93` | `#FFFFFF` / `#111827` | Light `#48484A`，Dark `#AEAEB2` |

> **工程强制规则**：`useTheme.ts` 在写入 `--accent` 时，必须同时计算并写入 `--accent-text`（在浅色模式下若原色相对白底对比度 `< 4.5:1`，自动循环降低亮度直至达到 `>= 4.5:1`；深色模式下提高亮度直至达到 `>= 4.5:1`）与 `--active-bg`（11%–20% 透明度）。所有文字链接（`text-accent`）与选中列表项（`--active-fg`）一律消费 `--accent-text`，严禁直接将高亮度 `--accent` 用作白底文字色。

### 2.3 语义状态色（仅用于真实运行状态）

| 状态 | 指示圆点（`8px`） | 浅色模式提示底/字/边 | 深色模式提示底/字/边 |
| :--- | :--- | :--- | :--- |
| **成功 / 就绪 / 已完成** | `#10B981` | `bg-emerald-500/15 text-emerald-700 border-emerald-500/25` | `bg-emerald-500/15 text-emerald-300 border-emerald-500/25` |
| **警告 / 已暂停 / 缺失 / 待重跑** | `#F59E0B` | `bg-amber-500/15 text-amber-700 border-amber-500/25` | `bg-amber-500/15 text-amber-300 border-amber-500/25` |
| **失败 / 错误 / 危险操作** | `#F43F5E` | `bg-rose-500/10 text-rose-700 border-rose-500/25` | `bg-rose-500/15 text-rose-300 border-rose-500/25` |
| **信息 / 待校对** | `#0EA5E9` | `bg-sky-500/15 text-sky-700 border-sky-500/25` | `bg-sky-500/15 text-sky-300 border-sky-500/25` |
| **等待 / 已跳过 / 已取消** | `#9CA3AF` | `bg-surface-muted text-ink-muted border-hairline` | `bg-surface-muted text-ink-muted border-hairline` |

### 2.4 附录：原型另外两套备选主题 Token 速查（取自 `ui-style-explorer.html`）

| Token | `precision` 精密工具风（Light / Dark） | `studio` 暖调纸感风（Light / Dark） |
| :--- | :--- | :--- |
| `--bg-app` | `#f7f8fa` / `#0c0d10` | `#faf8f4` / `#181715` |
| `--bg-sidebar` | `#f1f3f6` / `#111318` | `#f2efe9` / `#1f1d1a` |
| `--bg-surface` | `#ffffff` / `#15181f` | `#fffdf9` / `#25231f` |
| `--bg-surface-muted` | `#f3f4f6` / `#1a1e27` | `#f4f0e8` / `#2d2a25` |
| `--bg-input` | `#ffffff` / `#0e1015` | `#ffffff` / `#191815` |
| `--text-primary` | `#111827` / `#eceff4` | `#26231e` / `#f3efe8` |
| `--text-muted` | `#6b7280` / `#8b93a7` | `#787166` / `#a19a8f` |
| `--border-hairline` | `rgba(17,24,39,0.10)` / `rgba(255,255,255,0.09)` | `rgba(60,50,35,0.11)` / `rgba(245,235,220,0.10)` |
| `--active-bg` | `rgba(79,70,229,0.10)` / `rgba(99,102,241,0.16)` | `rgba(194,65,12,0.10)` / `rgba(217,119,6,0.18)` |
| `--active-fg` | `#4338ca` / `#c7d2fe` | `#b45309` / `#fbbf24` |
| `--accent` | `#4f46e5` / `#6366f1` | `#c2591a` / `#d97706` |
| 圆角（Card / Control / Pill） | `8px / 6px / 6px` | `10px / 7px / 7px` |

---

## 3. 字体与排版规范

### 3.1 字体族纪律（严格最多 2 套字体）
遵循 `gemini-frontend-design` 原则：**项目最多使用 2 套字体族**，数字对齐优先使用 `tabular-nums` 而非将等宽字体滥用于价格/时长：

```css
--font-sans: -apple-system, BlinkMacSystemFont, 'SF Pro Text', 'Segoe UI',
  'PingFang SC', 'Microsoft YaHei', 'Hiragino Sans', sans-serif;
--font-mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
```

- **`--font-sans` + `font-variant-numeric: tabular-nums`**：用于全部 UI 文案、价格（`¥0.1351`）、Token 数量（`430,579`）、百分比（`28.9%`）、视频时长（`48:56`）、字幕时间轴（`00:00.120`）与行号（`#42`）。
- **`--font-mono`**：**严格仅限**本地文件路径、SHA-256 哈希串、Hex 色值输入等技术字符。
- **多语言字体回退**：切换应用语言时，必须同步更新 `document.documentElement.lang`（`zh-CN` / `zh-TW` / `en` / `ja`），确保系统自动选择正确的汉字/假名变体。

### 3.2 严格 3+1 级字号阶梯

淘汰现行代码中的 7 档混乱字号，统一收敛如下：

| 阶梯角色 | 推荐 CSS 变量 / 类 | 尺寸 (`px` / `rem`) | 字重与行高 | 适用场景 |
| :--- | :--- | :--- | :--- | :--- |
| **页面主标题 (`<h1>`)** | 独立豁免档 | `20px` (`1.25rem`) | `font-semibold (600)`, `leading-[1.3]`, `tracking-[-0.02em]` | 独立配置页主标题（工作区顶栏内标题可用 `14px–16px font-semibold`） |
| **正文级 1：区块标题 / KPI** | `--text-heading` | `16px` (`1rem`) | `font-semibold (600)`, `leading-[1.35]` | 卡片分区标题、弹窗标题、费用大数字 |
| **正文级 2：标准正文** | `--text-body` (`text-sm`) | `14px` (`0.875rem`) | `font-normal (400)` / `font-medium (500)`, `leading-[1.5]` | 导航项、表单输入值、步骤名、主按钮、双栏校对原文/译文 |
| **正文级 3：紧凑控件与标签** | `--text-sm` (`text-[13px]`) | `13px` (`0.8125rem`) | `font-normal (400)` / `font-medium (500)`, `leading-[1.45]` | 表单 Label、次级说明、表格表头、Segmented Tabs、徽章文字（保证核心交互区 **无 `< 13px` 文本**） |
| **第 4 紧凑档（密集工具限定）** | `--text-micro` (`text-xs`) | `12px` (`0.75rem`) | `font-normal (400)` / `font-medium (500)`, `leading-[1.4]` | 仅限次要辅助提示、文件路径截断、侧边栏分组标题、历史副行。**全面禁止 `10px` 与 `11px`** |

### 3.3 大小写与行宽约束
- **Sentence case**：所有英文与多语言 UI 标签、表头、分组标题统一使用自然句首大写（Sentence case），**禁止**使用 `uppercase tracking-wider` / `tracking-wide`。
- **行宽控制**：长说明文案与弹窗提示行宽不超过 `65ch`，保证快速扫读舒适度。

---

## 4. 布局、间距、圆角、阴影与动效规范

### 4.1 桌面壳层与空间结构（对照原型）

```text
┌──────────────────────┬──────────────────────────────────────────────────────────┐
│  [ + 新建任务 ]       │  Workspace Header (h-12 / 48px, px-5, border-b hairline) │
│  ──────────────────  ├──────────────────────────────────────────────────────────┤
│  工作区配置           │                                                          │
│  · 工作流模板         │  独立滚动工作区 (flex-1 overflow-y-auto thin-scroll)        │
│  · 模型与引擎         │  · 统一内容容器：常规表单 max-w-5xl (1024px)               │
│  · 应用设置           │  · 宽表/双栏预览工作区：max-w-7xl (1280px) 或自适应撑满     │
│  ──────────────────  │  · 统一页面内边距：p-5 (20px) / p-6 (24px)                 │
│  历史任务 (可滚动)    │                                                          │
└──────────────────────┴──────────────────────────────────────────────────────────┘
```

- **左侧边栏**：固定宽度 `232px`–`240px`（原型 `224px`），内边距 `12px`（`p-3`），右边框 `1px solid var(--border-hairline)`。
- **右侧顶栏（Workspace Header）**：全视图统一固定 `48px`（`h-12`），`px-5`，底部 `1px` 分割线，左侧放当前页面/任务标题与精简状态，右侧放 Segmented Tabs（单任务态）或唯一主操作按钮（设置/模板页）。

### 4.2 间距阶梯（`4px` 基准网格）

| Token / Tailwind | 像素值 | 规范用途 |
| :--- | :--- | :--- |
| `gap-1` / `space-y-1` | `4px` | 图标与紧凑文字、表单内微提示间距 |
| `gap-1.5` / `space-y-1.5` | `6px` | Form Label 与 Input/Select 之间的垂直间距 |
| `gap-2` / `space-y-2` | `8px` | 按钮组内部间距、列表项垂直间距、图标与文字间距 |
| `gap-3` / `space-y-3` | `12px` | 表单字段 Grid 间距、卡片内部区块间距 |
| `p-4` / `gap-4` | `16px` | 标准卡片内边距、双栏 Grid 间距 |
| `p-5` / `space-y-5` | `20px` | 独立配置卡片内边距、页面主区块垂直间距 |
| `p-6` | `24px` | 主工作区外围内边距 |
| `p-8`–`p-10` | `32px–40px` | 拖放区、空状态容器内部呼吸留白 |

### 4.3 圆角体系（`native` 主题）

| 层级 | CSS 变量 | 圆角值 | 适用元素 |
| :--- | :--- | :--- | :--- |
| **窗口 / 弹窗 / 浮层** | `--radius-panel` | `14px` | Modal 对话框、Popover、桌面窗口容器 |
| **卡片容器** | `--radius-card` | `12px`–`14px` | 主内容卡片（原型 `native` 为 `14px`）、拖放区 |
| **标准控件** | `--radius-control` | `10px` | 按钮、输入框、Select、侧边栏导航项、Segmented 外轨 |
| **紧凑内嵌控件** | `--radius-control-sm` | `8px` | 小图标按钮、Segmented 内滑块（外圆角 `10px` − 内边距 `2px`）、表格内编辑框 |
| **状态点 / 真实语义胶囊** | `--radius-pill` | `9999px` | 状态圆点、极少数语义状态提示（禁止用作装饰标签） |

### 4.4 层级与阴影（Elevation）

- **Level 0（画布）**：`box-shadow: none`。
- **Level 1（卡片 `--shadow-card`）**：
  - Light：`0 2px 10px rgba(0, 0, 0, 0.05)` + `1px solid var(--border-hairline)`
  - Dark：`0 4px 14px rgba(0, 0, 0, 0.22)` + `1px solid var(--border-hairline)`
- **Level 2（Segmented 选中滑块 `--shadow-tab`）**：
  - Light：`0 1px 3px rgba(0, 0, 0, 0.10)`
  - Dark：`0 1px 3px rgba(0, 0, 0, 0.35)`
- **Level 3（Modal / Toast）**：`--bg-elevated` + `backdrop-filter: blur(18px)` + 遮罩 `rgba(0, 0, 0, 0.40)`。

### 4.5 动效与滚动条规范
> **权威动效扩展**：完整动效 Token、物理采样 `linear()` 弹簧曲线、微交互原语契约与 `G3-MOTION`（`M-Q1 ~ M-Q6`）门禁见 [motion-design-system.md](./motion-design-system.md)。
- **显式过渡属性**（严禁 `transition: all` / `transition-all`）：
  - 交互色/边框：`transition-[background-color,border-color,color] duration-[160ms] ease-[cubic-bezier(0.22,1,0.36,1)]`
  - 按钮反馈：`transition-[filter,opacity,transform] duration-[150ms] ease-[cubic-bezier(0.22,1,0.36,1)]`
  - 进度条：`transition-[width] duration-[200ms] ease-[cubic-bezier(0.22,1,0.36,1)]`
- **减少动态效果支持**：必须在 `src/styles/theme.css` 全局声明：
  ```css
  @media (prefers-reduced-motion: reduce) {
    *, *::before, *::after {
      animation-duration: 0.01ms !important;
      animation-iteration-count: 1 !important;
      transition-duration: 0.01ms !important;
    }
  }
  ```
- **极细滚动条**（提取自原型 `.thin-scroll`）：宽度 `6px`，透明轨道，滑块 `rgba(128, 128, 128, 0.28)`，`border-radius: 9999px`。

---

## 5. 核心组件规范

### 5.1 按钮系统（Buttons）
- **Primary CTA（`.btn-accent`）**：`bg-[var(--accent)] text-[var(--accent-fg)] rounded-[10px] px-4 py-2 text-[14px] font-medium`。Hover 使用 `brightness(1.06)`（深色）或 `brightness(0.95)`（浅色）；Disabled `opacity: 0.50; cursor: not-allowed`。**每个独立视图同一时刻至多 1 个实心 Primary CTA**。
- **Secondary / Ghost（`.btn-ghost`）**：`bg-transparent border border-[var(--border-hairline)] text-[var(--text-primary)] rounded-[10px] px-3.5 py-2 text-[13px] font-medium hover:bg-[var(--bg-hover)]`。
- **Destructive**：`border border-[var(--border-hairline)] text-rose-600 dark:text-rose-400 hover:bg-rose-500/10`。
- **Icon Button**：固定正方形 `28px × 28px` 或 `32px × 32px`，`rounded-[8px]`，必须包含 `aria-label`。
- **焦点规范**：所有按钮统一 `focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] focus-visible:ring-offset-1`。

### 5.2 左侧导航与历史列表（Sidebar Navigation & History）
- **配置区导航项**：默认态 `text-[var(--text-secondary)]`；Hover `bg-[var(--bg-hover)] text-[var(--text-primary)]`；**Active 态必须使用 `bg-[var(--active-bg)] text-[var(--active-fg)] font-medium`**，禁止整行实心 `--accent`。
- **历史任务条目**：参照原型采用紧凑双行结构，用 **`8px` 实心语义圆点** 替代笨重的文字胶囊，减少视觉噪点：
  - 第一行：任务标题（`truncate text-[13px] font-medium`） + `8px` 状态圆点（Hover 或无障碍读屏通过 `title` / `aria-label` 暴露状态文本）。
  - 第二行：`语言对`（`text-[12px] text-[var(--text-muted)]`） + `时长 / 进度`（`tabular-nums text-[12px] text-[var(--text-muted)]`）。
  - Active 态：`bg-[var(--active-bg)] text-[var(--active-fg)]`，无外加边框。

### 5.3 分段控制器（Segmented Control / Workspace Tabs）
用于「任务详情页（处理流程 / 字幕校对 / 样式与导出）」、「模型与引擎页二级页签」、「外观模式切换」：
- 外轨：`inline-flex p-1 rounded-[10px] bg-[var(--bg-surface-muted)] border border-[var(--border-hairline)] gap-0.5`。
- 默认项：`px-3 py-1 rounded-[8px] text-[13px] font-medium text-[var(--text-muted)] hover:text-[var(--text-primary)]`。
- 选中项：`bg-[var(--bg-surface)] text-[var(--text-primary)] shadow-[var(--shadow-tab)] font-semibold`。

### 5.4 表单控件（Inputs, Selects, Textareas, Sliders）
- 统一输入高度 `36px`（`px-3 py-2 text-[14px]`），紧凑表单内可用 `32px`（`px-2.5 py-1.5 text-[13px]`）。
- 统一底色 `--bg-input`、边框 `1px solid var(--border-hairline)`、圆角 `10px`，聚焦统一 `focus:outline-none focus:border-[var(--accent)]`。
- **`TargetLanguageSelector`**：平时仅渲染单一 `<select>`，**仅当用户选择“自定义语言”时**才平滑展开下方的自定义 `<input>`，避免在 2 列网格中撑高单侧破坏对称。
- **滑块控件**：Label 与当前数值（`tabular-nums`）同行左右两端对齐（`flex justify-between mb-1`），滑块使用 `accent-color: var(--accent)`。

### 5.5 卡片与信息分组（禁止卡片套娃）
- 同一层级的列表项（如「已选媒体文件列表」、「处理流程预览列表」、「工作流节点编辑列表」）优先使用 **`1px` 分割线** 或 **无边框/无阴影的 `--bg-surface-muted` 轻色块** 进行分组，严禁在带阴影描边的 `.clarity-card` 内部再嵌套带边框阴影的卡片。

### 5.6 流水线步骤卡片（Pipeline Step Row）
- 左侧：`20px × 20px` 语义状态圆标（✓ / ● / !） + 序号与步骤名 + 一行有意义的副文案（如 `FFmpeg · 音轨 #1 (AAC)`、`DeepSeek · 6/6 批次`），**不展示 `extract_audio` / `llm_transform` 等内部枚举胶囊**。
- 右侧：`tabular-nums` 耗时 + 费用 + 精简操作按钮（如「配置」、「从此步重跑」）。
- 展开态：在同一卡片内部以 `1px` 顶部分割线展开只读详情与输入/输出对比。

### 5.7 虚拟滚动双栏字幕校对表（Proofread Table）
- **视口自适应高度**：外层容器必须使用 `flex-1 min-h-0 flex flex-col`，滚动区占满剩余空间（禁止写死 `h-[600px]`）。
- **紧凑高密度行高**：`ROW_HEIGHT` 控制在 `56px–68px`（单屏可同时浏览 10–14 条字幕）；原文与译文采用平时无边框（或极轻底色）、Hover/Focus 才显示边框的自适应行内编辑区。
- **流程引导**：右上角提供主流程推进按钮（「下一步：字幕样式 →」）。

### 5.8 字幕样式与视频帧预览（Style Preview & Export）
- **左控右览（或左览右控）独立滚动**：视频帧预览容器在桌面端使用 `lg:sticky lg:top-5` 固定可见，调节右侧参数时画面始终停留在视野内。
- **动态预览缩放**：根据视频实际分辨率与预览容器宽度实时计算缩放比例，禁止硬编码 `0.48`。
- **模板选择单一控件**：只保留 2×2 样式模板卡片网格（或单一下拉框），取消双重控件冗余。
- **导出动作分层**：次级输出（「导出 .SRT / .ASS」、「合成软字幕 MKV / MP4」）置于 2 列幽灵按钮组，唯一主 CTA（「烧录硬字幕视频 (.mp4)」）独占全宽实心强调色。

---

## 6. 当前实现 UI 问题全量审计

经逐一审查 `src/` 全部源码与 `shots/` 下 10 张实机运行截图，按严重程度整理问题清单如下：

### P0 级问题（严重影响视觉层级、可读性或存在功能性缺陷）

1. **选中态大面积滥用实心强调色 `--accent`，同屏多个高饱和蓝块相互抢焦点**
   - **实证代码**：[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L104-L158)、[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L203-L278)、[TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue#L201-L254)、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L272-L280)、[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L721-L775)、[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L796-L804)、[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1046-L1054)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L256-L260)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L839-L847)。
   - **截图实证**：`shots/工作流配置页面.png`、`shots/LLM模型配置.png`、`shots/字幕预览.png` 中，左侧「+ 新建任务」、左侧选中的菜单/历史任务、中部选中的模板/提供商、以及右侧保存按钮**同时呈现 4–5 块刺眼纯蓝**，完全违背原型“柔和选中态 `--active-bg` + `--active-fg`”与单屏至多 1 个实心主 CTA 的设计。

2. **无障碍对比度漏洞、缺失 `--accent-text`，以及浅色面色分层失效**
   - **实证代码**：[useTheme.ts](file:///d:/workspace/mini-sub-tran/src/composables/useTheme.ts#L12-L19)、[useTheme.ts](file:///d:/workspace/mini-sub-tran/src/composables/useTheme.ts#L86-L97)、[useTheme.ts](file:///d:/workspace/mini-sub-tran/src/composables/useTheme.ts#L130-L148)、[theme.css](file:///d:/workspace/mini-sub-tran/src/styles/theme.css#L8-L43)。
   - **具体缺陷**：
     - 未派生 `--accent-text`：当用户选择翠绿（`#34C759`）、琥珀橙（`#FF9500`）或浅色自定义颜色时，[NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue#L521) 与 [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L871) 中的 `text-accent` 链接文字在白底上对比度低至 `2.1:1`，严重不可读。
     - 默认 `#007AFF` 配白字 `#FFFFFF` 对比度仅 `4.02:1`（未达 WCAG AA `4.5:1`）。
     - 深色模式下未将 `--accent` 切换为 `#0A84FF`。
     - 浅色侧边栏 `--bg-sidebar: rgba(246, 246, 248, 0.88)` 与主背景 `--bg-app: #f5f5f7` 几乎无色差；输入框背景 `bg-surface`（`#ffffff`）融在纯白卡片上，表单边界感极弱（见 `shots/新建任务.png`、`shots/云端whisper模型配置.png`）。

3. **宽屏孤岛化 + 缺失固定 Workspace Header + 各页面最大宽度不统一**
   - **实证代码**：[App.vue](file:///d:/workspace/mini-sub-tran/src/App.vue#L41-L69)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L187)（`max-w-4xl`）、[NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue#L349) & [BatchView.vue](file:///d:/workspace/mini-sub-tran/src/views/BatchView.vue#L242)（`max-w-5xl`）、[TaskDetailView.vue](file:///d:/workspace/mini-sub-tran/src/views/TaskDetailView.vue#L111) & [WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L245) & [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L709)（`max-w-6xl`）。
   - **截图实证**：所有 `shots/*.png` 在 1920px+ 宽屏下两侧留出大片空白灰海，而内容被挤压在中间；且切换菜单时容器宽度在 `4xl / 5xl / 6xl` 间来回跳动，缺少原型中固定 `48px` 的顶部 Workspace Header。

4. **云端语音识别页空状态逻辑与界面 Bug**
   - **实证代码**：[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1176-L1183) 与 [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L278-L290)。
   - **截图实证**：`shots/云端whisper模型配置.png` 中左侧没有任何云端 ASR 提供商，右侧却展示空表单且左下角 **「设为当前启用」按钮仍处于渲染可点击状态**（因 `asrDraft.isNew` 初始为 `false` 且条件未判断 `asrDraft.id !== ''`）。

5. **字幕样式页调参时预览画面滑出视口 + 预览缩放比例硬编码**
   - **实证代码**：[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L28)（`const PREVIEW_SCALE = 0.48`）、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L552-L1219)。
   - **截图实证**：`shots/字幕预览.png` 右栏垂直堆叠了 5 张大卡片（模板、布局、主字幕、副字幕），滚动调节「副字幕样式」时左侧视频预览画面已完全滑出视口，无法实现“所见即所得”实时对比；且 `PREVIEW_SCALE = 0.48` 未随视频分辨率（如 720p vs 4K）及容器尺寸动态缩放。

---

### P1 级问题（信息密度失衡、冗余控件、规范红线与交互断层）

6. **任务详情页费用数据双重重复渲染**
   - **实证代码**：[PipelineStepList.vue](file:///d:/workspace/mini-sub-tran/src/components/PipelineStepList.vue#L545-L626)。
   - **截图实证**：`shots/已有任务.png` 首屏顶部同时渲染了「3 张费用汇总卡片（¥1.08 / 430,579 / 28.9%）」和紧随其后的「预估费用与 Token 折叠卡片（¥1.08 / 430,579 tokens / 缓存命中 28.9%）」，完全重复占用近 `180px` 黄金垂直空间。

7. **样式模板双控件冗余 + 导出区 5 按钮平铺成按钮墙**
   - **实证代码**：[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L817-L858)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L696-L751)。
   - **截图实证**：`shots/字幕预览.png` 样式模板卡片内同时放了 `<select>` 下拉框和 4 个胶囊按钮；导出卡片内 5 个按钮平铺折行，缺乏主次分层。

8. **`TargetLanguageSelector` 常驻自定义输入框破坏网格对齐**
   - **实证代码**：[TargetLanguageSelector.vue](file:///d:/workspace/mini-sub-tran/src/components/TargetLanguageSelector.vue#L73-L97)。
   - **截图实证**：`shots/新建任务.png` 与 `shots/应用设置.png` 中，「目标语言」下方常驻第二行输入框，导致左侧「源语言 / 界面语言」下方留白且两列底部不对齐，且在「新建任务」页还挤占了工作流模板的对齐基线。

9. **镜像与代理三列输入框横向高度错位**
   - **实证代码**：[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1619-L1659)。
   - **截图实证**：`shots/引擎与镜像代理配置.png` 中「Hugging Face 镜像地址」因右侧多了一个「一键填入 hf-mirror.com」按钮且三列使用 `space-y-1`，导致中间输入框比左右两列明显高出数像素。

10. **内部技术枚举值、开发期说明与静态装饰胶囊直接暴露给终端用户**
    - **实证代码**：
      - [PipelineStepList.vue](file:///d:/workspace/mini-sub-tran/src/components/PipelineStepList.vue#L738-L740) 与 [WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L458-L460) 直接显示 `extract_audio`、`asr`、`smart_split`、`llm_transform` 胶囊（见 `shots/已有任务.png`、`shots/工作流配置页面.png`）。
      - [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1482-L1485) 直接渲染 `software_libx264` 枚举名（见 `shots/引擎与镜像代理配置.png`）。
      - [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1495-L1504) 占位符暴露开发测试提示「模拟模式可留空；真实下载需填写 64 位 SHA-256」。
      - [SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L77-L81) 左上角静态显示「就绪」装饰胶囊，无实际交互或真实状态联动。

11. **字号层级失控与 `< 13px` 微小文字滥用**
    - **实证代码**：`src/` 混用了 `text-[10px]`、`text-[11px]`、`text-xs`、`text-sm`、`text-base`、`text-lg`、`text-xl` 共 7 档字号；[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L931-L960) 中「计价币种 / 常规输入单价 / 缓存命中单价 / 输出单价」使用 `10px` 字号，且因 `supportsThinking` 复选框混排导致 `shots/LLM模型配置.png` 中文本框与币种下拉框水平错位。

12. **双栏字幕校对表固定高度 `h-[600px]` 且单行过疏**
    - **实证代码**：[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue#L16)（`ROW_HEIGHT = 96`）、[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue#L416)（`h-[600px]`）。
    - **截图实证**：`shots/字幕校对.png` 中 1440p 屏幕下方留出大块空白，而表格仅显示 5.5 行；同时缺少从校对页直接进入「字幕样式与导出」的下一步引导按钮。

13. **应用设置页混用“即时自动保存”与“手动保存按钮”**
    - **实证代码**：[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L124-L154)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L194-L203)。
    - **问题**：切换语言/外观/强调色会立即静默落盘，但修改导出目录、格式、并发数、汇率却必须点击右上角「保存设置」，且没有任何“未保存变更”提示，用户心智模型割裂。

---

### P2 级问题（动效规范、键盘无障碍、国际化与视觉打磨）

14. **违规使用 `transition-all` 且缺失 `prefers-reduced-motion` 支持**
    - **实证代码**：[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1589)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L786)、[theme.css](file:///d:/workspace/mini-sub-tran/src/styles/theme.css)。应改为精确的 `transition-[width]` 并补全 `@media (prefers-reduced-motion: reduce)`。

15. **大量表单控件缺失统一焦点环样式**
    - **实证代码**：[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L824-L863)、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L516-L548)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L329-L381)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L896-L925) 均未配置 `focus:outline-none focus:border-accent` 或 `focus-visible:ring-2`。

16. **存在 `ALL CAPS` 微标签与 `<html lang>` 硬编码**
    - **实证代码**：[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L96)、[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L166)、[ProofreadTable.vue](file:///d:/workspace/mini-sub-tran/src/components/ProofreadTable.vue#L404)、[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L959) 使用了 `uppercase tracking-wider/wide`；[index.html](file:///d:/workspace/mini-sub-tran/index.html#L2) 写死 `lang="en"` 未随 `useI18n` 同步切换。

17. **嵌套卡片套娃**
    - **实证代码**：[NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue#L420-L467)（拖放区卡片内套文件卡片）、[NewTaskView.vue](file:///d:/workspace/mini-sub-tran/src/views/NewTaskView.vue#L564-L607)（流程预览卡片内套带边框步骤卡片）、[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L438-L443)。应改为 `1px` 分割线或无边框浅底列表行。

18. **其余细节打磨项**
    - **中英文混排**：`shots/工作流配置页面.png` 中内置模板副标题与只读节点名（`Smart Split`、`Split long transcripts...`）仍为纯英文，未走 `i18n_key`。
    - **节点行缺少展开箭头**：[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L444-L506) 可展开配置节点行缺少类似 `PipelineStepList` 的折叠指示箭头。
    - **路径截断缺悬浮提示**：[ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1410) 与 [ModelsEnginesView.vue](file:///d:/workspace/mini-sub-tran/src/views/ModelsEnginesView.vue#L1433)（FFmpeg / FFprobe 路径）缺少 `:title` 完整路径提示（对比后两张 Whisper 卡已加 `:title`）。
    - **Toast 永不自动关闭**：[WorkflowPresetsView.vue](file:///d:/workspace/mini-sub-tran/src/views/WorkflowPresetsView.vue#L37)、[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L40)、[PipelineStepList.vue](file:///d:/workspace/mini-sub-tran/src/components/PipelineStepList.vue#L64) 的保存提示没有自动定时器或关闭按钮。
    - **范围符号格式不统一**：[zh-CN.json](file:///d:/workspace/mini-sub-tran/src/locales/zh-CN.json#L266-L268) 中 `estimatedRange` 为 `{min} – {max}`（带空格），`tokenRange` 为 `{min}–{max}`（不带空格）。
    - **新建按钮激活态生硬灰框**：[SidebarNav.vue](file:///d:/workspace/mini-sub-tran/src/components/SidebarNav.vue#L88) 的 `ring-2 ring-hairline-strong` 在纯蓝按钮上形成灰色描边。
    - **样式面板微对齐**：[StylePreviewPanel.vue](file:///d:/workspace/mini-sub-tran/src/components/StylePreviewPanel.vue#L992-L1066) 中颜色选择器与滑块同行垂直基线略偏；[SettingsView.vue](file:///d:/workspace/mini-sub-tran/src/views/SettingsView.vue#L295-L301) 原生 `<input type="color">` 与圆形预设色板风格割裂。

---

## 7. 推荐改造路线图与验收清单

### 7.1 分阶段改造建议
- **Phase A（Token 与色彩层级重构）**：
  1. 升级 `theme.css`、`tailwind.config.ts` 与 `useTheme.ts`：引入 `--bg-input`、`--active-bg`、`--active-fg`、`--accent-text`、`--shadow-tab`，修正浅色侧边栏与主画布色差，确保全部强调色在浅/深模式下满足 `>= 4.5:1`。
  2. 将 `SidebarNav`、`TaskDetailView`、`WorkflowPresetsView`、`ModelsEnginesView`、`SettingsView`、`StylePreviewPanel` 的选中态从实心 `--accent` 替换为 `--active-bg` + `--active-fg`（或 Segmented 浮起卡片）。
- **Phase B（壳层布局、字号阶梯与表单对齐）**：
  1. 在 `App.vue` 建立统一 `48px` Workspace Header 与一致的内容容器宽度，消除切页宽度跳动与宽屏孤岛感。
  2. 全量收敛字号至 `16px / 14px / 13px / 12px` 四档，移除 `text-[10px]` / `text-[11px]` 与 `uppercase tracking-wide`。
  3. 修复 `ModelsEnginesView` 云端 ASR 空状态按钮 Bug、镜像三列对齐问题、`TargetLanguageSelector` 按需展开，以及 `SettingsView` 保存状态统一。
- **Phase C（核心工作流减噪与动效无障碍收口）**：
  1. 精简 `PipelineStepList` 重复费用卡片、隐藏内部技术枚举胶囊、`SidebarNav` 历史项改用语义圆点。
  2. 升级 `ProofreadTable` 为自适应高度 + 紧凑行高（`56–68px`）+ 下一步引导；升级 `StylePreviewPanel` 为 `sticky` 预览帧 + 动态缩放 + 单一模板选择器 + 分层导出按钮。
  3. 清除全部 `transition-all`，补充 `prefers-reduced-motion`、全局焦点环与 `<html lang>` 动态绑定。

### 7.2 交付验收检查清单（对照 `gemini-frontend-design` §5）
- [ ] **单屏强调色克制**：每个视图实心 `--accent` 主 CTA 不超过 1 处；导航与列表选中态使用柔和高亮。
- [ ] **对比度达标**：任意预设强调色与自定义浅/深色下，按钮文字与 `--accent-text` 链接均满足 WCAG 2.1 `>= 4.5:1`（由 `src/__tests__/theme.spec.ts` 覆盖）。
- [ ] **字号与大小写纪律**：核心界面无 `< 12px` 文字，正文严格保持 3+1 级阶梯，数字统一 `tabular-nums`，无 `ALL CAPS` 微标签。
- [ ] **零内部噪音与套娃**：无 `extract_audio` / `llm_transform` / `software_libx264` 等内部枚举胶囊，无嵌套卡片套娃。
- [ ] **动效与测试门禁**：零 `transition-all`，包含 `prefers-reduced-motion`，且 `pnpm.cmd test:unit`、`src/__tests__/gate_components.spec.ts` 与 `e2e/gates.spec.ts` 全量通过。

---

## 8. 可量化门禁指标与豁免规则（G3-UI）

为保证本规范长期可执行、可回归，仓库通过三层自动化门禁（`G3-UI`）进行刚性校验：

### 8.1 静态源码门禁（`scripts/check-ui-standards.mjs` → `pnpm.cmd check:ui`）

| 指标 | 检查范围 | 量化约束 | 说明与修复方向 |
| :--- | :--- | :--- | :--- |
| `UI-Q1` | `src/**/*.{vue,css}` | `< 12px` 字号类计数 `=== 0` | 禁止 `text-[10px]`、`text-[11px]` 及任意 `< 12px` / `< 0.75rem` 字号类，收敛至 `12px / 13px / 14px / 16px`（`<h1>` 独立 `20px`） |
| `UI-Q2` | `src/**/*.{vue,css}` | `transition-all` / `transition: all` 计数 `=== 0` | 改为精确属性过渡（如 `transition-[background-color,border-color,color]` 或 `transition-[width]`） |
| `UI-Q3` | `src/**/*.vue` 模板 | `uppercase` 与 `tracking-wide*` 计数 `=== 0` | 统一使用 Sentence case；合法 Hex 输入框豁免见 §8.4 |
| `UI-Q4` | `src/styles/theme.css` | 必须存在且包含 `@media (prefers-reduced-motion: reduce)` 及全部 12 项核心 Token | 必需 Token：`--bg-app`、`--bg-sidebar`、`--bg-surface`、`--bg-surface-muted`、`--bg-input`、`--bg-hover`、`--active-bg`、`--active-fg`、`--accent-text`、`--border-hairline`、`--border-soft`、`--shadow-tab` |
| `UI-Q5` | `SidebarNav.vue` 及含 `role="tab"` 的 Vue 模板 | `backgroundColor: 'var(--accent)'` 选中填充计数 `=== 0` | 导航与列表改用 `bg-active-bg text-active-fg`，Tab 改用 `bg-surface shadow-tab` |
| `UI-Q6` | `PipelineStepList.vue` / `WorkflowPresetsView.vue` 模板、`src/locales/*.json` | 模板中 `{{ node.kind }}` 计数 `=== 0`；Locale 中 `模拟模式` / `mock mode` 计数 `=== 0` | 使用语义化步骤标题与真实产品提示文案 |

### 8.2 单元测试量化门禁（Vitest）

| 指标 | 测试文件 | 量化约束 |
| :--- | :--- | :--- |
| `UI-Q7` | `src/__tests__/theme.spec.ts` | 全部 6 个 `ACCENT_PRESETS` 与亮/暗极端色（`#FACC15`、`#E5E7EB`、`#FFFFFF`、`#000000`）在 Light（对 `#FFFFFF`）与 Dark（对 `#2C2C2E`）下 `--accent-text` 对比度 `>= 4.5:1` |
| `UI-Q8` | `src/__tests__/ui_gate.spec.ts` | 校验 `runUiStandardsCheck` 对 `UI-Q1 ~ UI-Q6` 违规样本、合规样本、`ui-gate-allow` 豁免及 Windows `\` 路径的精确判定 |

### 8.3 Playwright E2E 运行时量化门禁（`e2e/gates.spec.ts`）

| 指标 | 检查对象 | 量化约束 |
| :--- | :--- | :--- |
| `UI-Q9` | 核心视图主工作区（`main` 内） | 单屏可见 `.btn-accent` 数量 `<= 1` |
| `UI-Q10` | `1280×800` 与 `1920×1080` 视口 | `document.documentElement.scrollWidth <= window.innerWidth`（零水平溢出） |
| `UI-Q11` | 多语言切换与可见文本 | 切换 `zh-CN` / `en-US` / `ja-JP` 时 `<html lang>` 同步更新，且常规可见文本计算字号 `>= 12px` |

### 8.4 显式单行豁免格式（`ui-gate-allow`）

仅允许对技术性十六进制色值输入框的 `uppercase` 样式使用单行显式豁免注释（同行尾或紧邻上一行均可）：

```html
<!-- ui-gate-allow: hex-uppercase -->
<input class="w-24 font-mono uppercase" ... />
```

禁止为 `UI-Q1`（`< 12px` 字号）、`UI-Q2`（`transition-all`）、`UI-Q4`、`UI-Q5`、`UI-Q6` 添加豁免标记。

