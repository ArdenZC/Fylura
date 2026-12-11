# Fylura Roadmap

Current delivery truth is in [STATUS](STATUS.md). [ADR-0016](DECISIONS/0016-file-first-four-core-jobs.md) records the product decision, and the [Master Plan](MASTER_DEVELOPMENT_PLAN.md) records the architecture. [#512](https://github.com/ArdenZC/Fylura/issues/512) tracks product delivery, and [#487](https://github.com/ArdenZC/Fylura/issues/487) owns native QA.

## Product capability roadmap

The Owner approved S01–S10 on 2026-12-11 to develop Fylura into a fast, reliable, modern, local-first professional desktop file manager. The stages build on M0–M5, the existing feature inventory in #512 and the platform acceptance in #487. Scope can evolve with evidence of user value.

| Stage | Product outcome and scope |
| --- | --- |
| **S01 — Foundational reliability (active)** | Stabilize native Windows/macOS file operations, system clipboard and cross-app drag/drop, Shell Menu, History/Restore, installation, startup and background residency. Close Global Index access isolation and service/IPC gaps. Reconcile effective #623/#624 changes on the approved v3.42 design. |
| **S02 — Core performance** | Progressive large-folder browsing with full sorting, responsive multi-pane rendering, Copy/Move throughput, thumbnail and preview loading, real end-to-end Global Search latency, Tauri IPC main-thread blocking and background CPU/RSS/handles/I/O. |
| **S03 — Professional search** | Combinable size, date, type and path filters with a visual query builder, wildcards, regex, Boolean queries, full Pinyin and initials, saved conditions, coverage and result explanations. Preserve the Windows Filename-first performance gates. |
| **S04 — Storage analysis and duplicates** | Disk/directory usage, Treemap or equivalent, large-file discovery, duplicate groups and retention choices, progressive folder sizes and reveal/preview/move/safe cleanup from results. Reuse Storage Analyzer, Dedupe, Safe Trash and History. |
| **S05 — Organization and workspaces** | Smart folders, dynamic search collections, cross-folder tags, unified stars/notes/tags, named layouts and locations, and quick workspace switching. Reuse Saved Views, Personal Metadata and workspace persistence with existing source/identity boundaries. |
| **S06 — Professional file operations** | Content/hash comparison, deep folder diffs, explicit sync direction and preview, safe folder synchronization, stronger batch rename rules for files and folders, metadata-driven naming and reusable batch templates. |
| **S07 — Preview, retrieval and interaction** | Common document full-text retrieval, better Office/media/RAW/code/Markdown previews, real format coverage, configurable shortcuts and context commands, focus, keyboard navigation and accessibility. |
| **S08 — Professional workflows** | Better transfer queue and per-item retries, evaluate and implement safe pause/resume and interrupted transfer recovery where practical, linked pane navigation and better cross-folder processing. |
| **S09 — AI and automation** | Lift the 100 direct-entry one-off limit with safe batching and optional recursion. Add naming/tag/classification suggestions, cache and cost controls, cross-file understanding, natural-language search, authorized semantic retrieval and auditable workflows. |
| **S10 — Ecosystem and extensions** | Switchable themes and value/feasibility review of SFTP/WebDAV, account-direct cloud providers and extensions. Keep system Shell independence. Explorer/Finder takeover and OS file association changes require their own product decision. |

### S02 measurement work available alongside S01

1. Reuse the existing Windows 100k Browse and Files multipane profiles. Record first usable sorted page, final enumeration time, frame/interaction latency and memory with 1 and 4 panes on identical data.
2. Reuse #552/#553 Copy/Move profiles for 1 GiB and 100k small files on matched storage. Record cold/warm throughput, time spent on traversal, transfer, verification and journal, and fixture integrity. Add APFS clone/fallback and local/cross-volume pairs when the supported host is available.
3. Keep the 100k/1M search oracle as the backend reference. Pair it with installed-UI input-to-results timing and use #606 for IPC spans, separating queue, handler, SQLite and render time. Use explicitly authorized fixture sources.
4. Reuse existing Preview/thumbnail gates and Zen Zero lifecycle metrics. Capture first visible preview, scrolling/cancellation, idle, foreground, background, wake and shutdown CPU, RSS, handles and I/O on both target platforms. Keep existing limits.

## Product milestones

| Milestone | User outcome and next work | State / preserved boundaries |
| --- | --- | --- |
| **M0 — First use and engineering convergence** | Zero-configuration Files, dormant Managed Library, concise project truth, risk-proportional delivery | M0-A merged #534, #527 closed; M0-B/C merged #535 (`6392e66`), required CI passed. #529 risk routing already merged; no CI redesign |
| **M1 — Complete everyday Files** | Browse → select multiple files → Copy/Move across folders → progress/cancel/errors → view results → History/Restore | Drag/clipboard, tabs/dual panes, Basket, rename, task center and conflicts already have merged implementations (#475/#481/#514/#517/#519/#521). M1 code closeout complete with #536 plus the final result-feedback fix; native #487 remains separately unverified. Do not rewrite the engine |
| **M2 — AI Organize** | One-off supported folder → bounded authorized AI analysis → grouped plan → exceptions → one approval → execution/recovery | [#541](https://github.com/ArdenZC/Fylura/pull/541) merged as `7b6492b`, exact-head required CI passed: V2 one-off source snapshots, metadata-only task consent, grouped review/folder edits, existing batch execution and History/Restore. Direct contents only, 100 entries; no managed root/index. Native GUI stays #487 |
| **M3 — AI Cleanup** | Deterministic findings + AI explanations → grouped risk-aware proposal → Safe Trash → Restore | Code complete: complete Finding groups/categories, whole-group Safe selection, optional Safe AI review, independent Review conditions, qualified batch preview/execution and focused History/Restore. No-key deterministic Safe cleanup works. Keep consent, identity, journals and protected-item gates; native GUI remains #487 |
| **M4 — Search, Zen Zero and real quality** | Explicit Smart Lean authorization, truthful coverage, bounded idle/active resources, realistic long-running workflows | [#545](https://github.com/ArdenZC/Fylura/pull/545) merged as `4960da9`; final PR HEAD `627aa714` exact-head required CI passed, including Windows/macOS Release compiles. Installed-app Settings flow and the full Zen Zero lifecycle/resource matrix remain under #487; resource budgets stay unchanged. Search candidates #495/#497/#510 and #494 remain independently owned. |
| **M5 — Beta acceptance** | Supported Windows and Apple Silicon macOS native tasks, packaging/upgrade/recovery acceptance | Current next phase under #487. Pre-Beta code review corrections are in [PR #546](https://github.com/ArdenZC/Fylura/pull/546): M2 single-file One-off editing, M3 partial Safe Trash selection recovery, and historical Provider provenance. Final exact-head CI and merge state are tracked in #512. Installed-app coverage Settings flow and the remaining Zen Zero lifecycle/resource matrix stay under #487. #270/#446 remain separately scoped; code merge does not authorize platform enablement or Release. |

## Current

### File-first product delivery

Status: **ACTIVE — IMPLEMENTATION**

Use the [delivery record](initiatives/file-first-product-delivery.md). M0 and M1 code are complete: #536 is merged and the final workflow closeout corrects partial/recovery result feedback without changing the engine. M2 completes **one-off AI Organize**: selected folder → bounded authorized metadata AI → grouped proposal/edit → exceptions → one batch execution → History/Restore. M3 completes the ordinary-folder Cleanup workflow on the existing Analysis Finding and Safe Trash/Restore authorities. M4 code delivery is on [#545](https://github.com/ArdenZC/Fylura/pull/545): backend CAS remains authoritative for coverage changes, stale previews are invalidated, failed/partial saves reload durable state, and existing native Smart Lean fixtures cover explicit opt-in, representative included/excluded files, custom rules, moves and revocation. Full installed-app GUI and Zen Zero measurements continue under #487. Proceed directly to **M5 Windows/macOS Beta acceptance**; the 1M FTS optimization stays independent. Reuse SemanticAssessmentV1, Organization Plan and existing mutation/recovery authorities; no Managed Library prerequisite or new architecture study. Native GUI and real filesystem qualification stay in #487 and do not become an unrelated prerequisite for code delivery.

Managed Library stays dormant: #534 already restricts its UI fixture to non-Tauri browser tests with `managed-library-test=1`; no new flag is needed. Startup no longer submits saved scan/search roots to Managed Scan. Preserve databases, roots, Query V2, Saved Views, tags, settings, existing APIs and shared file services. Already-authorized Global Index/Managed AI policy remains separate from opening Files; no new indexing or AI consent is inferred. Re-evaluate dormancy on **2027-01-04**.

**Files parity and connected-storage expansion (Owner decision 2026-11-09)**

**Target:** Fylura Files is the user's everyday alternative to Windows File Explorer / macOS Finder. This expands the product acceptance requirements; it does **not** mean the work is currently code-complete or that Fylura replaces the OS Shell/Finder process. Track one coherent workstream in [#553](https://github.com/ArdenZC/Fylura/issues/553); do not fan out research-only PRs or create a second file-operation engine. Existing #512 inventory and #487 native QA stay authoritative.

| Priority | Delivery package | Acceptance consequence |
| --- | --- | --- |
| **P0-A** | Basic Files parity: launch file in OS default application on double-click/Enter, Open with, creation-time sorting alongside name/type/size/modified, list details/header, ordinary file operations and system clipboard/drag | Until implemented and checked in visible Browse, mark feature gaps OPEN, not done merely because Preview/reveal or hidden Managed Library supports adjacent behavior |
| **P0-performance** | Continue Copy/Move throughput and responsiveness optimization on the merged [#552](https://github.com/ArdenZC/Fylura/pull/552) baseline: Windows 1 GiB and 100k small-file folders, macOS APFS clone/fallback, progress/cancellation and later cross-source transfers | Reuse native paired A/B metrics and controlled disk/device fixtures; keep integrity, identity revalidation, Journal/Restore and source-specific capabilities. Earlier single-run CI Windows 1 GiB 17.47→14.28s, 100k 1404.4→1240.6s; Robocopy 7.12s is a contextual comparator, not a universal gate |
| **P0-B** | Local removable USB/SD/SSD/HDD and already-mounted SMB/NAS/cloud clients: browse/open/mutate under actual source capabilities; mounted provider placeholders, connectivity and removal states | Controlled device/cloud QA verifies disconnect, drive identity reuse, online-only hydration, cross-volume transfers, permission/read-only, conflict, Journal and Restore boundaries; no implicit indexing or mass cloud download |
| **P0-C** | Installed-app native Windows 11 and Apple Silicon macOS end-to-end matrix for the above with real controlled source fixtures | Integrate into existing #487/M5 Beta acceptance; browser mocks and backend filesystem CI are not native GUI qualification |
| **P1** | Direct account connections for cloud providers, beginning with official Google Drive/OneDrive API feasibility and explicit per-account OAuth | Separate optional phase after mounted cloud support; no mandatory paid infrastructure or insecure workarounds |

Keep successful M0–M4 implementations and protected gates intact. Release/Beta claims require the added everyday Files baseline and supported-source reality; do not convert a scope decision into a retrospective PASS.

## Historical W0–W6 implementation record

The following is retained technical history, including original evidence and links. **Every Current/Open/Draft/blocked statement inside this record is historical, not a current task or ordering gate.** The current M0–M5 milestones above supersede the old sequencing; consult live GitHub for old PR/Issue state. Legacy M1/M1.1 below means historical mutation work, not the current Files milestone. Old product name citations remain historical.

<details>
<summary>Historical implementation and qualification evidence (optional)</summary>

## Completed

### G1 — Engineering OS

**COMPLETE.** Project-state, architecture-ownership, technical-debt, workflow and closeout rules are durable.

### M1 / M1.1 — Mutation correctness and portability closeout

**COMPLETE.** Mutation correctness, provider and portability remediation are closed at their reviewed baselines.

### W0 — File Library / Preview specification

**COMPLETE.** W0 froze the Library/Browse product model, identity contracts, Preview Core/Host boundaries, Read/Materialization and WorkScheduler ownership, performance gates and Wave sequencing.

### W1 — File Library / Preview Foundation

**COMPLETE.** Shared runtime foundation delivered.

### W2 — File Library 2.0 Experience

**COMPLETE / CLOSED.** Authority: [W2 initiative](initiatives/W2-file-library-experience.md) and [W2-12 closeout](tasks/W2-12-FILE-LIBRARY-EXPERIENCE-CLOSEOUT-RESULT.md).

### W3 — Preview Platform

**COMPLETE / CLOSED.** Existing Preview Core/Host remains the authority for later experience work.

### W4 — Native Integration

**COMPLETE / CLOSED.** Final closeout: [W4 final current truth](tasks/W4-NATIVE-INTEGRATION-FINAL-CURRENT-TRUTH.md).

### TD-014 — Cleanup Ledger Physical Identity Normalization

**COMPLETE / CLOSED.**

### W5 — Release / Hardening

**COMPLETE / CLOSED.** Technical release qualification and packaging readiness were established; historical manual/native release-path evidence remains explicitly unverified where recorded.

### W6-01 — Product Maturity Audit

**COMPLETE.** Public release was not recommended; maturity work was required.

### W6-02 — First Value & Recovery Maturity

**COMPLETE / MERGED.**

### W6-03 — Product Hierarchy & Progressive Disclosure

**COMPLETE / MERGED.**

### W6-04 — File Library Calm-Surface Review / Bounded Remediation

**COMPLETE / CLOSED.** Production remediation and focused native evidence closed the bounded Filter popover P2 while preserving Query/Library/Browse/Preview authority.

### W6-05 — Whole-Product Native Experience Audit

**COMPLETE / CLOSED.** Accepted result/evidence squash merge: `master@507253589c2bbc9924f643ddd38456e2716138dd` (#199).

Final product audit outcome: **DEGRADED**.

Final matrix: `PASS 45 / FAIL 6 / DEGRADED 7 / UNVERIFIED 22 / total 80`.

Finding severity: `P0=0 / P1=0 / P2=5 / P3=0`.

Final retained evidence ZIP SHA-256: `0659F2BAEF45666D9380C623B179B9513D5643281B21B0B0411824D2EC0EFDA3`.

### W6-06 — Zen Visual System & UX Redesign

**COMPLETE / CLOSED — V26 TARGET DESIGN FROZEN.**

Final freeze squash merge / W6-07 activation baseline: `master@6b435dbf49c609a95a4d95935090825f003e7a5d` (#206).

Final owner freeze score: **93.4 / 100**; retained freeze threshold: **92 / 100**.

Final authority:

- [Final Design Freeze Audit](tasks/W6-06-FINAL-DESIGN-FREEZE-AUDIT.md)
- [Design Freeze Closeout Result](tasks/W6-06-DESIGN-FREEZE-CLOSEOUT-RESULT.md)
- [V26 Freeze Manifest](../design/w6-06/07-V26-FREEZE-MANIFEST.md)
- [W6-07 Implementation Handoff](../design/w6-06/07-W6-07-IMPLEMENTATION-HANDOFF.md)

## Historical current (as recorded)

### Post-#323 Historical Audit Residual & Technical Debt Reconciliation — Owner Gate

Status: **ACTIVE — SPECIFICATION ONLY / OWNER GOVERNANCE; NO PRODUCTION IMPLEMENTATION AUTHORIZED.**

Authority: [initiative](initiatives/post-323-audit-residual-technical-debt-reconciliation.md), [issue #330](https://github.com/ArdenZC/Zen-Canvas/issues/330) and [Owner reconciliation matrix](tasks/POST-323-AUDIT-RESIDUAL-TECH-DEBT-RECONCILIATION-RESULT.md).

Accepted starting point: `master@1619e335468c432da5a5b3a6e246e1ea1c7db32c` / tree `70c1e97eb68a01506a796140277af640a5e0fe60`; merge-after master CI [37722150775](https://github.com/ArdenZC/Zen-Canvas/actions/runs/37722150775) SUCCESS.

Current minimum sequence:

1. Truth/matrix reconciliation.
2. #329 clean-install Onboarding scan-scope persistence — **FIX BEFORE REBASELINE**.
3. #328 transient SQLite lock/unavailable — **FIX BEFORE REBASELINE**.
4. Reconcile historical Global Index zero-source residual against #328 evidence.
5. Freeze [ADR-0012 / #332](DECISIONS/0012-files-authority-and-compatibility-retirement.md) for TD-001 + TD-015 before new File Workspace implementation.
6. Freeze [ADR-0013 / #333](DECISIONS/0013-managed-ai-eligibility-and-queue-authority.md) for TD-006 before AI Eligibility implementation.
7. Activate Post-AI-only Product / Architecture Rebaseline only after the minimum blockers close.

#270 remains a separate macOS compatibility blocker for supported macOS resident/release claims. #283 research remains PAUSED at `INCONCLUSIVE_LOW_DELTA`. Release publication remains deferred.

## Completed Windows Global Index Recovery — #323

**COMPLETE / MERGED / CLOSED.** PR #327 squash-merged as `master@1619e335468c432da5a5b3a6e246e1ea1c7db32c` / tree `70c1e97eb68a01506a796140277af640a5e0fe60`; merge-after master CI 37722150775 is SUCCESS. Scoped Windows Paused/automatic-rebuild recovery is Owner accepted with explicit evidence exceptions; historical native qualification remains INCOMPLETE. #328 and #329 are separate OPEN defects.

## Resident / Interactive Performance Qualification

Status: **COMPLETE / MERGED — owner performance review passed; PR #269 squash-merged to `master@cc8870f63bd83033f3c7b79afa96bf3ce11821f7`; Windows TARGET deviation accepted; macOS resident remains UNVERIFIED / tracked by #270**.

Authority: [Resident / Interactive Performance Qualification initiative](initiatives/resident-interactive-performance-qualification.md) and [activation taskbook](tasks/ZB-RESIDENT-INTERACTIVE-PERFORMANCE-QUALIFICATION-ACTIVATION.md).

The completed foundation sequence is:

1. [ZB-01 — Database Resident Footprint](tasks/ZB-01-DATABASE-RESIDENT-FOOTPRINT-RESULT.md) — **MERGED**.
2. [ZB-02 — Idle Polling Removal](tasks/ZB-02-IDLE-POLLING-REMOVAL-RESULT.md) — **MERGED**.
3. [ZB-03 — Runtime Resource Governance](tasks/ZB-03-RUNTIME-RESOURCE-GOVERNANCE-RESULT.md) — **MERGED**.
4. [ZB-04 — On-Demand UI Runtime](tasks/ZB-04-ON-DEMAND-UI-RUNTIME-RESULT.md) — **MERGED**.
5. [ZB-05 — Native Global Search Runtime](tasks/ZB-05-NATIVE-GLOBAL-SEARCH-RUNTIME-RESULT.md) — **MERGED** through PR #266.
6. [Zero-Burden Cross-Track Audit Remediation](initiatives/zero-burden-cross-track-audit-remediation.md) — **COMPLETE / MERGED** through PR #267 to `master@6d38208741d186988468ec92b632dd3669a03aa5`.
7. **Resident / Interactive Performance Qualification — COMPLETE / MERGED.**
8. **AI Semantic Authority Foundation — CURRENT / OWNER-APPROVED FOR MERGE.**

Qualification established attributable Windows resident-process evidence and credible interactive foreground evidence. The one-CPU traversal repair keeps filesystem work on the scanner worker already carrying background QoS. Owner performance review accepts the remaining Windows <=2x scheduler-interference TARGET deviation without promoting it to HARD; broader production tuning is not supported by the non-monotonic causal matrix. Existing thresholds are not relaxed, historical misses remain in evidence, and no new cross-platform absolute RSS cap is invented. macOS resident startup remains unverified under #270. AI Semantic Authority is next after PR #269 merges.

## Release qualification residuals — W6-10

W6-10A / RC1 remains **COMPLETE / FROZEN**. W6-10B remains **BLOCKED** because B02 SmartScreen and B03 Unknown Publisher/UAC evidence require a valid evidence host. W6-10C remains **DEFERRED / UNVERIFIED — OWNER SKIPPED** without a supported Apple Silicon Mac. Full supported-platform release PASS is **NOT CLAIMED**; RC2 is not authorized; publication remains deferred. See the [W6-10C disposition](tasks/W6-10C-MACOS-RELEASE-QUALIFICATION-DISPOSITION.md) and [W6-10B result](tasks/W6-10B-R2-WINDOWS-RC1-CLEAN-PROFILE-REQUALIFICATION-RESULT.md).

## Historical visual authority — Solid / Calm Demo V2

The owner-approved [Solid / Calm Demo V2 freeze](../design/w6-09/SOLID-CALM-V2-FREEZE-MANIFEST.md) remains canonical for material and presentation. V26 remains a structural, navigation, information-architecture and unsuperseded-interaction reference. Liquid Glass is revoked. This visual authority is independent of the current engineering initiative.

## Later planned maturity sequence

Each later Track requires its own authority.

### W6-08 — Cross-Platform Quick Preview Experience

**COMPLETE through PR #240 — Issue #239.** The bounded improvement of the
existing first-party Preview experience using current `ZenFloatingQuickPreview`
/ Preview Core architecture closed the repository/browser presentation gap.
The typed/folder residual is explicitly **ACCEPTED DEFER** for exact-head native
verification in W6-09. Explorer Preview Handler remains supplementary shell
integration. Browser PASS != Native PASS.

### Residual Product Defect Closure Gate — before W6-09

Before W6-09 starts, each retained W6-05 residual area must have one explicit
owner-reviewed disposition. The gate is a closure/disposition requirement,
not a new remediation Track or an invitation to reopen every historical bug.

| Retained residual area | Required disposition before W6-09 |
| --- | --- |
| Cleanup extended-path rejection | **CLOSED / FIXED** |
| Typed/folder Quick Preview gaps | **ACCEPTED DEFER** — W6-08 implementation and browser/integration evidence close the known presentation/support gap at repository level; exact-head Windows/macOS native Quick Preview UI re-verification is carried into W6-09 Whole-Product Native Regression, where a reproduced Preview defect may receive bounded native correction and re-verification |
| Global Index unavailable/zero-source state | **ACCEPTED DEFER** — exact-head native source/state re-evaluation remains open |
| Organization Plan safe-preview degradation | **ENVIRONMENT-SPECIFIC** — reproduce on supported native fixtures and preserve fail-closed behavior |
| Browse / first-scan recovery friction | **ACCEPTED DEFER** — exact-head native first-launch/restart recovery re-evaluation remains open |

The disposition must link to the evidence and owner decision that supports it;
rediscovery without disposition does not satisfy the gate. The entry
dispositions above are not release waivers. W6-08 is complete through PR #240;
the typed/folder Preview residual remains **ACCEPTED DEFER** for exact-head
native verification: Browser PASS != Native PASS.

### W6-09 — Whole-Product Native Regression

**COMPLETE / CLOSED / MERGED — OWNER WINDOWS NATIVE PRODUCT ACCEPTANCE PASS; SOLID / CALM WINDOWS VISUAL ACCEPTANCE PASS; FULL SUPPORTED-PLATFORM NATIVE PASS NOT CLAIMED — Issue #241 closed; PR #242 squash-merged to `master@164608f90b8233303fefcf9660822daea0ecb857`.**

Accepted production functional baseline: `88fc663392371049fda2d71b85bd4815d073bfe0` / tree `5ca511f055b02bb511bc0873ffc5c2a2d26efadf`. First-entry Browse, admitted ephemeral-session truth, Quick Preview PDF/Markdown/image/pinned behavior and relevant authority boundaries are accepted. Fresh hosted production-head CI 35608830144 is **SUCCESS**.

Production source for the presentation migration is `8fd246476e025636d4606a44d23688865ab89cc2` / tree `475a8d0e0295abbe37b3afa115738fa3602785e7`; fresh hosted CI 35685110417 is **SUCCESS**.

Current Windows native captures are accepted functional/native regression evidence, and Owner Windows exact-head Solid / Calm visual acceptance is **PASS**. The evidence is retained externally at `F:\CargoTarget\w6-09-solid-calm-owner-review-00787888\windows\` with ZIP `F:\CargoTarget\w6-09-solid-calm-owner-review-00787888.zip` and SHA-256 `43236C3E82ACF409261436E598EBE191EA048715CCCB2832C84795C705F0BEF8`. Full supported-platform native PASS is **NOT CLAIMED**. Windows DPI/scaling, Forced Colors, real macOS GUI/Retina, release-path/release-binary acceptance, Narrator/VoiceOver, native Reduced Motion and remaining lifecycle/mutation residuals are explicitly accepted for W6-10. See the [W6-09 closeout result](tasks/W6-09-WHOLE-PRODUCT-NATIVE-REGRESSION-CLOSEOUT-RESULT.md).

W6-09 activation baseline: `master@20781c8dc4dc8f24f0ed7d2ce860f5fd62d35ec9`; tree `2535499a23be61786543bab19c71e35ee7a1d36f`.

### W6-10 — Release Re-entry

**W6-10B BLOCKED — SECURITY PRESENTATION EVIDENCE HOST REQUIRED.** R2 self-state gates passed, but B02 SmartScreen and B03 Unknown Publisher/UAC remain UNVERIFIED on available hosts. **W6-10C is DEFERRED / UNVERIFIED — OWNER SKIPPED** because no real supported Apple Silicon Mac is available; see [`W6-10C-MACOS-RELEASE-QUALIFICATION-DISPOSITION.md`](tasks/W6-10C-MACOS-RELEASE-QUALIFICATION-DISPOSITION.md). No RC2 is authorized. Full supported-platform PASS is not claimed; publication remains deferred.

## Publication disposition

[v0.1.40 publication action](tasks/RELEASE-0.1.40-PUBLICATION-ACTION.md) remains:

> **DEFERRED — PRODUCT MATURITY NOT YET ACCEPTED / DO NOT EXECUTE**

No tag or GitHub Release may be created while this deferral is active.

## Explicit non-goals for maturity work

Do not solve maturity by adding updater infrastructure, OCR/RAG/plugin/agent breadth, another Preview engine, another AI feature, new durable authorities, or weaker AI/filesystem safety gates.

The objective is to make the existing product coherent, attractive, understandable and trustworthy while preserving the engineering strengths already built.

## W6 execution principle

> **Product reconstruction is the mainline. Technical debt blocks W6 only when it threatens correctness, authority, supported-platform evidence, or release gates.**

</details>
