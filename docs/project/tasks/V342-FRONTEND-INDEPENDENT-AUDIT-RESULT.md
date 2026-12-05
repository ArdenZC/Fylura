# Fylura v3.42 前端独立审核整改结果

## 基线与范围

- 仓库：`ArdenZC/Fylura`；分支：`fix/v342-frontend-audit`。
- 重新获取的 `origin/master` 与审核基线一致：HEAD `608871f82cefef17f40a742b627c5892222e1a1e`，Tree `4fd7fd1e3dee08259bfb109acc632bcc2b0801f4`。
- 整改源码候选：commit `78e4e4c27b15c0b58fbddabc87137b88efdf74c1`，Tree `31733c2ec89cccfd7b051e5a120a062ac6409f81`。本报告及截图证据随后单独提交；最终 PR SHA/Tree 以 PR head 和 Issue #512 更新记录为准。
- 验收环境：Linux 上真实 Chromium、确定性浏览器 Mock 与仓库现有测试夹具。没有将 Mock 结果表述为 Windows/macOS 原生 GUI 或真实文件系统验收。

## FE-01 至 FE-15

### FE-01 深色主题颜色覆盖 — FIXED

- **复现与原因：** 基线 U4 在深色主题下将左侧导航、文件导航和选中态渲染为浅色底；浅色硬编码覆盖规则未限定主题作用域。
- **处理与位置：** 将仅适用于浅色主题的外壳、主区、文件导航和活动导航覆盖限制在 `:root:not(.dark)`；补上分组复选框混合态颜色。位置：`src/styles/v342-flagship.css`（主题规则约 L3241–3257、混合态 L2050）。
- **验证与证据：** U4 基线和候选各 11 项通过；在相同 Chromium fixture 下测量浅色及深色 computed styles，并保存实际运行截图，见下方 E2。
- **视觉影响：** 浅色侧栏 `rgb(244, 247, 251)`、主区 `rgb(252, 253, 255)`、活动态 `rgb(226, 237, 251)` 保持不变。深色侧栏由基线浅色 `rgb(244, 247, 251)` 转为 `rgba(20, 27, 38, 0.9)`；深色活动态由浅蓝底/深蓝字转为 `rgb(30, 50, 71)` / `rgb(140, 195, 255)`。Quick Preview portal 基线和候选均为 `rgb(34, 41, 50)`。

### FE-02 磁盘剩余空间归属 — FIXED

- **复现与原因：** 原实现按列表顺序选择第一个非零可用空间，当前 Browse 目录可能显示其他卷的容量。
- **处理与位置：** 用路径组件边界匹配当前目录与已知卷/云根，选最深且唯一的匹配；0 字节按真实 0 保留，未知、未匹配或冲突匹配不显示容量。位置：`src/views/fileLibrary/browse/BrowseMode.tsx`（容量投影约 L845–864）、`src/views/fileLibrary/pathSemantics.ts`（`mostSpecificFileLibraryRoot`）。
- **验证与证据：** `tests/fileLibraryPathSemantics.test.ts` 覆盖系统盘、数据盘、零空间、嵌套外置/APFS 根、未知容量、边界和歧义根；`tests/mountedLocations.test.ts` 覆盖挂载位置投影。
- **视觉影响：** 状态栏布局不变；仅容量值改为所属位置的权威值或未知。

### FE-03 面包屑绝对路径语义 — FIXED

- **复现与原因：** 字符串拆分合成面包屑会丢失盘符根、UNC share 和 POSIX `/`，且显示路径可能被误用为导航身份。
- **处理与位置：** 新增平台感知路径解析，保留根和路径组件；相对、设备路径及 `.`/`..` 不合成；仅在当前 pane 路由目标身份吻合时，以真实子项标签追加显示路径。合成目标仍受现有 Browse 准入控制。位置：`src/views/fileLibrary/pathSemantics.ts`、`BrowseMode.tsx`（约 L73–81、L590–648）、`src/views/fileLibrary/workbench/PathBar.tsx`。
- **验证与证据：** `tests/fileLibraryPathSemantics.test.ts` 覆盖 `C:\`、`D:\`、UNC、POSIX 根、`/Volumes`、中文/空格/标点、不可解析路径、路径边界和 append 行为。
- **视觉影响：** 保持原面包屑外观；修正真实目标路径表示，不扩展访问权限。

### FE-04 整理计划统计语义 — FIXED

- **复现与原因：** `materializedCount` 不能代表当前可执行数量；部分加载分组也不能准确累计目标目录与冲突。
- **处理与位置：** 使用后端 `plan.summary.remainingExecutable`，或匹配当前 plan/revision 的 Dry Run 数；仅完整投影后显示目标/冲突聚合。位置：`src/views/organize/organizeModel.ts`（`organizationPlanMetricSummary`）、`OrganizeSuggestionsView.tsx`（Dry Run/摘要投影）。
- **验证与证据：** `tests/organizeAuditSemantics.test.ts` 覆盖不同 revision、匹配 Dry Run、部分加载组和冲突/目标统计。
- **视觉影响：** KPI 与操作栏结构不变，数值来源和可见时机改为真实语义；不再暗示硬编码的零删除是执行保证。

### FE-05 整理分组勾选语义 — FIXED

- **复现与原因：** 用 `acceptedCount > 0 && excludedCount === 0` 表示全选，会把部分纳入显示成全部纳入。
- **处理与位置：** 根据后端决策计数显示 none/partial/all；partial 设置 `aria-checked="mixed"` 与混合态图标；操作及禁用态服从 `groupActions` 能力。位置：`organizeModel.ts`（`organizationGroupInclusionState/Action`）、`OrganizeSuggestionsView.tsx`（约 L879–914）。
- **验证与证据：** `tests/organizeAuditSemantics.test.ts` 覆盖 0/10、3/10、10/10、部分排除、全部保留、阻塞和禁止清除；`tests/organizeIndependentReview.test.tsx`、`tests/organizeV43.test.ts` 覆盖独立审核和现有决策边界。
- **视觉影响：** 沿用现有复选框，仅补充可辨识混合态及正确可操作状态。

### FE-06 分组风险和审核信息 — FIXED

- **复现与原因：** 关键风险、就绪和决策信息仅在 `sr-only` 中，普通用户在计划列表里无法识别需处理项。
- **处理与位置：** 在现有分组副标题可见呈现非就绪状态、风险等级和决策状态；详细原因仍保留于现有详情，不恢复多层胶囊。位置：`OrganizeSuggestionsView.tsx`（`groupStatus`，约 L881–926）。
- **验证与证据：** `tests/organizeIndependentReview.test.tsx`、`tests/organizeV43.test.ts` 与 `tests/organizeAuditSemantics.test.ts`。
- **视觉影响：** 正常分组保持简洁，仅异常/需审核分组增加简短状态文字。

### FE-07 清理安全说明可见性 — FIXED

- **复现与原因：** 安全边界及 Review 文件独立确认指导被移入屏幕阅读器专用文本。
- **处理与位置：** 恢复在现有清理工作流详情中可展开阅读的安全说明和执行前复核/身份校验提示；清理文件仍默认不勾选。位置：`src/views/cleanup/StorageCleanupView.tsx`（`data-cleanup-workflow-details` 约 L1315 起、执行安全提示约 L1340 起）。
- **验证与证据：** `npm run test:browser:cleanup-visibility:real` 覆盖默认/紧凑、单项/多项、断开/就绪状态及 1920×1080、960×720；清理选择与复核行为纳入前端测试套件。
- **视觉影响：** 不增加固定底栏；提示保留在现有可展开工作流区，默认选择不变。

### FE-08 检查器完整路径 — FIXED

- **复现与原因：** 精简位置文案被截断后，tooltip 也显示裁剪值，更多属性未提供完整绝对路径。
- **处理与位置：** 父目录摘要继续精简展示，tooltip 使用原始路径；更多属性增加准确绝对路径，并保留已有类型、隐藏属性、云物化和可用性字段。位置：`src/views/fileLibrary/context/ContextPanel.tsx`（约 L171–185、`BrowseFact` L253）。
- **验证与证据：** `tests/fileLibraryW207ContextPanel.test.ts` 中 UNC 完整路径 tooltip/details 断言及属性投影测试。
- **视觉影响：** 主检查器仍简洁；完整值放在现有详情/tooltip 中。

### FE-09 文件大小统计口径 — FIXED

- **复现与原因：** 对当前加载列表求和会把部分页或过滤结果误当成完整目录容量，且选择文件时可能混淆目录值。
- **处理与位置：** 仅在目录完整、未过滤、无分页且所有直接文件大小有效时计算直接子文件大小；明确标为 `Folder files`。有显式选择时优先选择大小；空目录和零大小返回 0，未知/不完整返回未知。位置：`src/views/fileLibrary/browse/folderSizeSemantics.ts`、`BrowseMode.tsx`（约 L145–164）、`src/views/fileLibrary/status/FileLibraryStatusBar.tsx`（约 L97–103）。
- **验证与证据：** `tests/fileLibraryV340FilesBrowser.test.ts` 覆盖完整/部分页、过滤、空目录、0、未知/非有限大小、目录大小和选择优先级；定向文件测试 12/12 通过。
- **视觉影响：** 状态栏布局不变；统计含义从含糊总量改为明确的直接文件大小。

### FE-10 历史分类与恢复状态 — FIXED

- **复现与原因：** 日志模型没有 `operation_source`，将通用 copy/create 等操作称为 AI 整理缺少依据；恢复生命周期与“已恢复”终态混为一类。
- **处理与位置：** 将类别改为中性的“文件操作”，按 operation type 筛选；恢复筛选表达恢复生命周期，`restored` 仍只表达已恢复终态。位置：`src/views/history/historyModel.ts`（约 L562–591）、`src/views/restore/RestoreView.tsx`（筛选入口约 L471）。
- **验证与证据：** `tests/historyRestoreModel.test.ts` 覆盖通用操作与来源、恢复生命周期/终态、选择复核；历史筛选和恢复测试包含于 `npm run verify:frontend`。
- **视觉影响：** 保持纯日志布局，仅修正文案分类和筛选语义。

### FE-11 路径大小写比较 — FIXED

- **复现与原因：** 对全平台路径统一 `toLowerCase()` 会把大小写不同且合法共存的路径误判为同一路径。
- **处理与位置：** 使用共享绝对路径比较器，规范分隔符/结尾分隔符，仅规范 Windows 盘符，保留组件大小写；文件系统敏感度未知时采取保守比较。位置：`src/views/fileLibrary/navigation/FileLibraryNavigation.tsx`（活动位置比较约 L239–247）、`pathSemantics.ts`（`sameFileLibraryPath`）。
- **验证与证据：** `tests/fileLibraryPathSemantics.test.ts` 覆盖盘符大小写、Windows/macOS 路径组件大小写差异和路径根。
- **视觉影响：** 只纠正活动位置识别，不调整导航样式。

### FE-12 macOS 挂载设备刷新 — VERIFIED

- **复现与原因：** macOS 隐藏手动刷新按钮后，需要确认前台自动发现失败能否恢复。
- **处理与位置：** 现有 mounted-location 投影按前台 5 秒刷新；失败不清除可信状态外的错误信息，后续成功发现清除旧失败并恢复设备列表，因此本轮保留 macOS 设计、不增加 Windows 式刷新按钮。位置：`src/views/fileLibrary/navigation/mountedLocations.ts`（前台定时器约 L213）、`FileLibraryNavigation.tsx`（平台按钮约 L438）。
- **验证与证据：** `tests/mountedLocations.test.ts` 覆盖失败后自动重试恢复、拔插、SMB 断开/重连及多窗格旧响应处理。
- **视觉影响：** 无样式变化。真实 macOS 设备插拔/网络挂载仍在 #487 原生验收范围，不声称本轮已通过原生复验。

### FE-13 测试覆盖退化与 PR #620 失败 — PARTIAL

- **复现与原因：** 已恢复“刷新后项目不再可恢复时，从选择集合移除”的行为回归测试。PR #620 可见记录仅给出 `2264 passed / 1 failed` 和“既有 UNDICI-EHPA 环境告警”，没有失败测试名、堆栈或复现环境，因此无法确定根因，也不能归因于环境。
- **处理与位置：** 增加 Restore UI 行为测试，并保持 Safe Trash、清理授权、整理审核/拒绝、路径和检查器测试。位置：`src/views/restore/RestoreView.tsx`、`tests/restoreMoreFilters.test.tsx`（刷新移除选择）、`tests/historyRestoreModel.test.ts`。
- **验证与证据：** 当前干净基线 `npm test` 通过 2,295/2,295；整改候选完整套件通过 2,308/2,308。PR #620 的单个失败在现有可得记录下无法逐例重放，故不标为已查明。
- **视觉影响：** 无视觉变化；这是行为安全回归测试补齐。

### FE-14 多窗格共享 Portal 生命周期 — FIXED

- **复现与原因：** 多工具栏宿主在工作台节点重挂载后可能引用旧或非所属窗格的节点。
- **处理与位置：** 将查询限制在 pane 所属 workbench；通过 MutationObserver 重新绑定宿主，卸载时断开观察并取消 RAF。位置：`src/views/fileLibrary/FileLibraryWorkspace.tsx`（`useMultiToolbarSlot` 约 L412–441）、`src/views/fileLibrary/browse/BrowseMode.tsx` 的状态栏 slot。
- **验证与证据：** `npm run test:browser:u3` 和 `scripts/runFilesMultiPaneBrowser.mjs` 检查 1–4 窗格、标签/焦点切换、重载、排序、操作目标和状态栏归属；候选 U4 检查覆盖双栏检查器归属及返回行为。
- **视觉影响：** 不改工具栏样式；修复重挂载与宿主归属。

### FE-15 CSS 覆盖层技术债 — PARTIAL

- **复现与原因：** 基线覆盖层约 3,281 行、384 个 `!important`，规模本身确认；本轮未发现能在不影响已有外观的前提下证明可安全删除的大块无效规则。
- **处理与位置：** 只修复 FE-01 主题范围和混合态规则；未重排加载顺序、清零 `!important` 或重写 CSS。候选文件为 3,285 行、384 个 `!important`（相对基线 +4 行）。位置：`src/styles/v342-flagship.css`。
- **验证与证据：** U4 同环境 18 场景截图及 computed-style 对照；`npm run verify:frontend` 的构建通过。
- **视觉影响：** 有意保留所有非目标 CSS 技术债；后续逐条证明等效后再收敛。

## E1 功能与代码验收

| 检查 | 结果 |
|---|---|
| `npm run verify:frontend` | 通过：TypeScript；Vitest 216 个文件、2,308 项；remediation 14 项；性能架构套件 3 个文件、30 项；前端构建 2,262 modules。构建有既存 malformed utility CSS warning，未导致失败。 |
| `npm run test:governance` | 通过。 |
| 文件库 P0-A | `npm run test:browser:files-p0a` 通过。 |
| 多窗格、U3、U4 | `npm run test:browser:u3`、`npm run test:browser:u4` 通过；U4 基线/候选各 11/11 项，候选证据绑定整改源码 SHA。 |
| W2-01、W2-10、W2-11 | 三项浏览器门禁通过；W2-10 覆盖 1600×900 与 980×680、DPR 1/1.25/2；W2-11 覆盖 1600×900 与 980×680，耐久监听 39 个、后续增量 0、活动 timer 1、活动缩略图请求 0、对象 URL 592 创建/592 回收。 |
| Cleanup、响应式 | Cleanup visibility 浏览器回归通过：1920×1080/960×720，默认/紧凑、单项/多项、断开/就绪；W2-01 与 W2-10 响应式检查通过。 |
| 整理、历史、恢复与定向测试 | `organizeAuditSemantics`、独立审核、History/Restore、路径/卷、检查器与文件大小测试通过；`tests/fileLibraryV340FilesBrowser.test.ts` 定向运行 12/12。 |
| `git diff --check`、开发 preflight | `git diff --check` 通过；`npm run dev:preflight -- --plan` 通过。 |
| `npm run test:performance:pr` | **UNVERIFIED**：本环境缺少 Linux 系统开发包 `webkit2gtk-4.1`（无 `webkit2gtk-4.1.pc`），且环境没有仓库规定的 `/usr/local/bin/cloud-agent-packages` 安装 helper 或 `sudo`。Rust 性能门禁未运行成功；不能以 W2-11 浏览器资源门禁替代该统计门禁。 |

## E2 视觉回归证据

基线和候选使用同一 U4 fixture、Chromium、浏览器 Mock、尺寸、语言和交互步骤；两次均完成 18 个截图场景与 11 项断言。`checks.json` 记录源 SHA/Tree、浏览器环境、逐项检查及 computed styles。仓库跟踪六组代表性截图；其余 U4 临时截图未提交。

| 场景 | 基线 | 候选 |
|---|---|---|
| 宽屏浅色检查器 | [查看](evidence/v342-frontend-audit/before/01-inspector-wide-light.png) | [查看](evidence/v342-frontend-audit/after/01-inspector-wide-light.png) |
| 宽屏深色检查器（FE-01） | [查看](evidence/v342-frontend-audit/before/03-inspector-wide-dark.png) | [查看](evidence/v342-frontend-audit/after/03-inspector-wide-dark.png) |
| 紧凑浅色检查器 | [查看](evidence/v342-frontend-audit/before/06-inspector-compact-light.png) | [查看](evidence/v342-frontend-audit/after/06-inspector-compact-light.png) |
| 双栏检查器 | [查看](evidence/v342-frontend-audit/before/11-dual-pane-inspector-light.png) | [查看](evidence/v342-frontend-audit/after/11-dual-pane-inspector-light.png) |
| 中文深色收藏页 | [查看](evidence/v342-frontend-audit/before/12-chinese-favorites-dark.png) | [查看](evidence/v342-frontend-audit/after/12-chinese-favorites-dark.png) |
| 1440 宽度双检查器 | [查看](evidence/v342-frontend-audit/before/16-dual-inspector-1440.png) | [查看](evidence/v342-frontend-audit/after/16-dual-inspector-1440.png) |

样式快照和完整检查清单：基线 [`checks.json`](evidence/v342-frontend-audit/before/checks.json)，候选 [`checks.json`](evidence/v342-frontend-audit/after/checks.json)。截图反映浏览器 Mock，不包含真实 Windows/macOS 原生菜单、Finder/WKWebView 或真实磁盘操作。

## E3 性能与 E4 原生边界

- W2-11 浏览器耐久/资源门禁通过，具体数据见 E1；它不是 Rust 统计门禁的替代品。`webkit2gtk-4.1` 缺失使 `test:performance:pr` 保持 UNVERIFIED。
- Windows/macOS Copy/Paste、多窗格真实文件操作、网络/外置卷、Windows 系统菜单、macOS Finder/WKWebView、Global Index Service、双平台性能和安装卸载继续由 #487 管理。本轮未冒称原生复验通过。
- PR #621 已按 squash merge 合并；合并前的基线及接受依据见下方局部复审记录。合并本身不提升发布资格；**NO_GO** 保持。

## 交付与待办

- 现有产品追踪 Issue：[#512](https://github.com/ArdenZC/Fylura/issues/512)；原生验收权威 Issue：[#487](https://github.com/ArdenZC/Fylura/issues/487)。本次只更新已有 Issue，不新建重复项。
- 独立复审批准后，PR #621 已于 2026-12-05 squash merge。合并前最终 HEAD `bd13085a38a438716deb7a9ee14c4d14816e12c0`、Tree `8ca209732bc3fab5fb385993f1cd33d7579d181f`；未变化的 master 基线为 `608871f82cefef17f40a742b627c5892222e1a1e`。合并提交 `d0111798ce9cae591f8c904779c240ca43ea44fc` 的 Tree 与验收 Tree 相同。PR exact-head CI [47510997743](https://github.com/ArdenZC/Fylura/actions/runs/47510997743) 为 SUCCESS；合并后 CI 及项目状态归档见 `docs/project/STATUS.md`。

## PR #621 固定候选局部复审 R01–R04

本节记录基于复审候选 `4d6f4796a3bbd6605b3212f48e246c233d975165`（Tree `4544ef7c5bad478498298f2749895554f0b4291b`）开展的定向收尾。只处理 R01–R04，没有重开 FE-01～FE-15 全面整改；未改 CSS、布局、颜色、字体、圆角、阴影或信息密度。

### R01 当前目录身份与路径 — FIXED

- BrowseMode 直接使用 `currentWorkbenchBrowsePath()` 校验 pane 的 `pathTargetKey` 与当前导航目标，并取 PathBar 为该目标解析出的完整 `routingHint`。不再用根路径 key 约束子目录，也不把面包屑名称重复拼到完整路径上。已有 Windows、UNC、POSIX 解析、路径准入和文件操作边界保留。
- 浏览器测试 mock 现按每个 Places 请求自身的 session/pathRef 解析当前路径。之前 mock 把 `current` 保存在跨窗格共享的单一状态中，并忽略 `pathRef`，并发请求会让窗格采用另一目标的路径；返回投影现与后端逐请求 current 语义一致。
- U3 组件/浏览器行为回归覆盖根目录、连续进入两级子目录、返回、历史前进/后退、面包屑和跨窗格切换；背景菜单 Copy path 始终与实际当前目录一致。F:/ 与 G:/ 两个窗格切换时路径和容量分别跟随获得焦点的窗格。

### R02 实时卷容量 — FIXED

- 状态栏只投影当前可用挂载的已知容量；零可用空间保留为有效值。断开、设备消失、发现失败、网络离线或权限不足时清空旧容量并显示未知，不退回父挂载或其他磁盘容量。重连后仅使用重新发现的容量。
- 卷模型测试覆盖 0、断开、失败、重连、权限不足和更具体离线挂载；U3 多窗格行为测试覆盖不同卷间切换。状态栏样式不变。

### R03 恢复历史分类 — FIXED

- 后端会在系统回收操作或其恢复状态不确定时记录 `unavailable`、`manual_review`，这些状态不能证明用户实际发起了 Restore。保留现有状态筛选，但把分类名称改为准确中性的“恢复状态 / Restore status”，不再把它表示为已恢复；“文件操作”中性分类和纯日志布局保留，恢复执行安全边界不变。
- History/Restore 定向模型测试覆盖 `not_restored`、`unavailable`、`manual_review` 及其他恢复状态。

### R04 Portal 插槽 — PARTIAL / DEFERRED

- 原多窗格浏览器回归没有明确检查 `useWorkbenchSlot`、`tabCtaSlot`、`moreSlot`。现在回归逐项检查 CTA 和 More 插槽的唯一归属，并覆盖单/多窗格、焦点、标签切换及重载。
- 回归发现真实故障：Browse 重建工具栏宿主后，活动 More Portal 可短暂没有挂载到有效宿主。已在 `FileManagementToolbar` 做局部修复：监听宿主挂载、卸载和 slot 标记变化后重新绑定，并在清理时断开观察。多窗格浏览器回归通过。
- 三处仍有全局 DOM 查询依赖。未发现其余错误挂载、重复挂载或操作目标错误；剩余查询重构登记为 PARTIAL / DEFERRED，本轮不做全局 Portal 重构。

### 本轮验证

| 检查 | 结果 |
|---|---|
| R01–R03 定向模型测试 | `npm test -- tests/mountedLocations.test.ts tests/historyRestoreModel.test.ts` 通过，2 个文件、29 项。 |
| R01 路径、复制和跨窗格行为 | `npm run test:browser:u3` 通过；包含 U3 工作流及独立多窗格回归，验证根/两级子目录/前进后退/上级/面包屑、背景 Copy path、F:/ 与 G:/ 状态栏和操作归属。 |
| Files P0-A | `npm run test:browser:files-p0a` 通过；本机 GUI 和 macOS 原生渲染仍 UNVERIFIED。 |
| U4 | `npm run test:browser:u4` 通过，11 项检查，无浏览器错误。 |
| 前端门禁 | `npm run verify:frontend` 通过：类型检查、216 个测试文件/2,310 项、remediation 14 项、性能架构 3 个文件/30 项及 2,262 modules 构建。构建保留既有 malformed utility CSS warning。 |
| 外部治理与差异 | `npm run test:governance`、`git diff --check` 在本地复审提交前完成。 |

## PR #621 squash merge 归档

- PR #621 已经独立复审批准并 squash merge。基线 `608871f82cefef17f40a742b627c5892222e1a1e` 未变化；已验收 PR HEAD `bd13085a38a438716deb7a9ee14c4d14816e12c0` / Tree `8ca209732bc3fab5fb385993f1cd33d7579d181f`。
- 合并提交：`d0111798ce9cae591f8c904779c240ca43ea44fc`；父提交为上述 master 基线，合并 Tree `8ca209732bc3fab5fb385993f1cd33d7579d181f` 与接受 Tree 完全一致。
- PR exact-head CI [47510997743](https://github.com/ArdenZC/Fylura/actions/runs/47510997743) SUCCESS。合并后 master CI 结果及归档提交见 [项目状态](../STATUS.md#pr-621--v342-frontend-iteration-finalized--2026-12-05)。
- 首次合并后 master CI [47522303841](https://github.com/ArdenZC/Fylura/actions/runs/47522303841) 在 U3 浏览器门禁失败。根因是测试辅助函数只等任意文件行，右窗格仍显示旧 `C:/U3/Left` 行时便继续断言 `G:/OtherRoot`。已将辅助函数改为等待目标目录独有文件及窗格路由提示；不改应用代码。对相同合并 Tree 本地重跑 `npm run test:browser:u3`（包含独立多窗格回归）通过。后续 CI 及归档提交在 `STATUS.md` 记录。
- 已将本轮前端设计定型为 v3.42（产品版本 v1.0.0）。FE-13、FE-14、FE-15 已接受的边界技术债务及 R04 剩余 Portal 查询债务保留延期；后续只因实际缺陷、用户需求或明确性能证据再做定向前端变更。
- Issue #512 继续保持 OPEN，因为仍包含其他未完成工作；#487 继续保持 OPEN，承接 Rust 统计性能、Windows/macOS 原生 GUI、设备、性能与安装生命周期等未完成验收。正式发布保持 **NO_GO**；未创建 Release 或 tag。
