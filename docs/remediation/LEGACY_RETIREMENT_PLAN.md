# Legacy Retirement Plan

This is the migration ledger for compatibility paths that still have production callers. A path is not deleted merely because the current V4.3 page no longer uses it directly; its deletion condition must be satisfied and verified in the same change.

| Legacy component | Current callers | Current authority | Reason it still exists | Migration required | Deletion condition | Risk |
| --- | --- | --- | --- | --- | --- | --- |
| Legacy token aliases in `src/styles.css` | No remaining production caller. | Semantic `--zc-*` tokens and shared primitives. | Phase 5 removed the definitions and migrated the callers. | Keep dynamic, portal and native states covered by their owners. | Source retirement complete. TD-007 still requires the supported native visual matrix. | Silent color, radius, shadow and motion changes remain possible outside sampled states. |

## Retired in this remediation

| Legacy component | Evidence and replacement |
| --- | --- |
| `src/store/useStorageCleanupStore.ts` | No production imports remained. `StorageCleanupView` renders only durable Analysis Run/Finding/Evidence/Decision projections, and Overview consumes backend health snapshots. The dedicated legacy-store tests were removed with the store; durable cleanup contract and Overview health tests remain. |

## Pre-release phase 1

Scope starts at #660 (`5a06d26a`). The [165-ID handoff](../project/research/FYLURA_P0_P1_FINDINGS_2026-12-30.md) remains a historical snapshot. The risk screen included 51 rows with P0 in the priority field, including candidates and mixed levels. This section records changes to the affected paths only.

| Change | Production call path and exit condition | Regression evidence |
| --- | --- | --- |
| R01 · TD-004 closed | No production caller of `syncPreviews`. Its only constructor `createOperationPreviews` was private to that dead path. Queue state now uses backend Operation Preview results. Confirmation, validation, journal and restore are unchanged. | `tests/operationQueueCallbacks.test.ts` projects a partial authoritative result. `tests/appArchitecture.test.ts` guards both removals. |
| R02 · retired | #417 remains paused. The five `library_shadow` files had no runtime callers beyond module registration. Removed the slot, builder, snapshot reader and their tests. `library_identity`, SourceUID, RootEpoch, Query V2, LibrarySelectionV1 and personal metadata remain. | Library, identity, schema and migration tests stay with the live owners. |
| R03 · retired | No production callers of the #380 P3-A generation staging, seal, abort or recovery code. Removed the repository, registration and its private tests. Active generation isolation, checkpoints, publication, FTS and restart logic remain in Global Index. | `global_index/repository.rs`, schema generation checks, migration tests and search fixtures remain. |
| R04 A–C, E · X-8 safely retired | Startup checks only the current profile in `app_data.rs`. No old process probe, SQLite copy, old Run/LaunchAgent migration, old credential read, copy or removal. SQLite backup is confined to the FTS benchmark dependency. The current autostart and Fylura credential flows remain. | Startup fixtures preserve both databases and reject orphaned WAL, SHM, rollback journals and invalid file types. `path_filter.rs` protects old application data in storage analysis. Injected credential tests cover current settings, pending changes, compensation and redaction. |
| R04 D · incomplete | `windows/installer-hooks.nsh` still checks the separate Zen Canvas service name and the shared Preview Handler identity. Checking the current service alone misses a legacy installation. The legacy uninstall string also recognizes an earlier Fylura launcher. | Before removal, establish old installation disposition and equivalent service and COM detection. Test an occupied identity, foreign handler, ACL denial, upgrade, rollback and uninstall on isolated Windows installs. |
| R05 · code unified, TD-003 pending native acceptance | Both targets use the same Rust notify listener. Neither old mode could recover independently from listener failure. Removed the renderer queue, raw change and warning events, mode capability, both environment overrides and three renderer mutation commands. Backend admission, SQLite reconciliation, scan, classification and dedupe remain. | `watcher.rs`, `db/queries/scan.rs`, `tests/fsWatcherBackend.test.ts` and the command matrix cover the remaining path. Managed roots come from enabled scan folders. Custom search roots never grant File Library mutation access. |

### R00 · priority safety changes

Rechecked against merged #660. The external review labels its source `8dcfc50c`. Its working copy expanded from 22 to 26 topics during this work. Its impact percentages are unverified. Topic numbers and severity labels cannot be added to the 165 historical IDs as independent defects. We matched 56 existing IDs by exact token and reviewed the following overlaps. S and T labels come from the external review. R-1 through R-5 in that review are separate from the R01–R05 retirement steps above.

| Topic | Finding and disposition | Boundaries and remaining acceptance |
| --- | --- | --- |
| R00-01 · S-1 | The old writer copied the extended prefix into CF_HDROP. Export validates Win32-equivalent components and checks the original ticket, volume and file ID. A repeated external cut reuses the first ticket. Only matching successful move logs can consume the original publisher and sequence under an exclusive clipboard open. | `system_clipboard_windows.rs` tests Unicode Shell parsing and UNC/long name conversion. `system_clipboard_ownership_tests.rs` guards same-name replacement. Test Explorer in both directions, a real share, long names, partial moves and clipboard replacement during execution. A changed or busy clipboard is preserved. |
| R00-02 · S-2, local activation in T-4 | V-2 covered scan metadata. The preview, extraction and fallback activation gates still rejected local provider entries. Reuse the Cloud Files probe and retained no-recall handles, reject unknown tags and revalidate native identity. Prior U-2 dispatch checks and consent remain. | `cloud_metadata.rs`, `read_gate.rs` and `physical.rs` cover offline state, changed handles and permission boundaries. Verify local, evicted, denied and changing OneDrive items on a real provider. X-2 rename, Places, R-2 dedupe and storage analysis remain separate. |
| R00-03 · T-1 overlaps W-2 and X-7 | A process token alone could select another account after elevation. A protected executable checks the interactive shell SID before HKCU changes. Cleanup repeats that check and verifies ownership of both roots and every removal target. Windows opens descendants relative to pinned directories, compares inventory file IDs and deletes by handle. SQLite and its sidecars stay reserved through credential removal. Ambiguous ownership, redirected entries, multiple file links and changed inventories stop cleanup. Safe Trash stays outside the removal set. | `uninstall/windows_cleanup.rs` and `uninstall/windows_owner.rs` enforce F3. Isolated tests cover rename attempts, late links, a newly appearing profile, locks, mock credentials and retry. Installer order has a separate contract test. Sign in as the data owner to restore Explorer and startup settings. No loading or writing other profiles. Missing or damaged executables require repair. Offline profiles, over-the-shoulder elevation, failed upgrade and recovery still need installed acceptance. |
| R00-04 · T-2 | Confirmed the missed admission check and single-component editor. The claimed unconditional Windows Journal read does not match this base. `fs_safety/identity.rs` already verifies a no-recall handle around hashing. Now the backend accounts for every direct entry, blocks links and unavailable items from AI and execution, rejects missing regular entries and rechecks identity before journal hashing. Manual and model templates share segment validation. | `one_off_tests.rs` exercises stale identity, offline transition, nested edits, execution and restore. Recheck actual provider hydration and links on both platforms. Retain the existing journal and directory proof. |

At phase 1 handoff, later work included S-3/T-3 with V-1, S-4, S-5, T-5, R-1, R-2, R-4 and R-5. Route R-3 query plans and W-1/X-5 storage work to the database phase. No closure is implied for these topics or for areas outside the four R00 scopes.

### Defect disposition and remaining proof

- **N55 · fixed for the reproduced outage.** A subprocess with a healthy baseline holds SQLite busy through both admission and gap persistence and exits without running destructors. On reopen, even equal revisions need coverage. `watcher_recovers_after_process_exit_before_the_first_durable_write` verifies zero new scan runs at startup and discovery without another event when the existing scheduler is explicitly invoked. A transient file that vanished while offline cannot be reconstructed.
- **F1 · cold start.** ADR-0016 keeps Managed Library dormant. Normal exit records `watcher_shutdown_gap`. Recovery fences an unmarked interruption with `watcher_session_gap`. Replacing a listener records `watcher_reload_gap`. The same pending gap retains its revision and retry budget unless an active scan must be fenced. Startup registers listeners without submitting saved or pending roots to Managed Scan. Unproven coverage blocks Dedupe eligibility until reconciliation. Settings reload and resume use the existing admission and backoff checks. Measure wake costs on large roots.
- **F2 and F4 · registration and recovery.** Only a live worker holds proof of successful per-root registration. Each failed registration gets two delayed retries. Successful siblings remain active. A manual snapshot can complete while the root remains pending. The existing settings reload retries registration and schedules reconciliation after coverage returns. Startup errors emit a support code and leave the root degraded. A fault-injected test opens an ordinary directory and lists its file with the Files backend during a recovery failure. Installed UI acceptance remains pending.
- **N56 · partial.** Exact unchanged batches, including an unknown missing path, can preserve eligibility. Real changes, gaps and competing writes remain conservative. Per-group validity remains open.
- **Y-6, N05, N30 · partial, pending native acceptance.** Reload replaces a finished worker even for the same roots. Resume in `main.rs` attempts independent recovery steps. Test listener loss, repeated suspend/resume failures, shutdown under load and physical disconnect/remount on both installed platforms. A worker that exits still needs a reload. Do not infer physical volume identity from a reused path (N96).
- **V-2 · partial.** Scanner and watcher guard redirected or unavailable roots and cloud metadata. Test permission revocation, local and offline placeholders and a real provider on supported systems. Preserve N53 same-root rename checks, N60 single-observation identity and N102 bounded projection refresh under continuous events.
- **X-6/N52 and X-7 · outstanding.** Keep service ownership and access checks, loaded-account checks and credential cleanup preflight. Test failed cleanup and upgrade rollback. Offline accounts and atomic recovery across the filesystem and credential vault remain unresolved. No live credentials or installer state are required for the source tests.
- **Y-4/N44, N45 and N11 · existing protections retained.** Keep lock ordering, pending transaction recovery and dispatch revalidation. Real vault interruption and recovery still need a disposable native profile. Legacy data, Safe Trash, journal records, protocol identifiers and active `ZC_` names stay protected. Any one-time offline data transfer requires separate authorization.

### Handoff

Phase 2 should verify native watcher and installer behavior, profile restart work, and address remaining root-identity and dedupe scope questions before closing the linked issues. Phase 3 owns inventory of dormant generation tables, triggers, FTS structures, shadow artifacts and historical migrations. Preserve active identity data and Schema 52 checks until a separately authorized migration has rollback, future-version and recovery evidence. No change to the live schema or release decision is implied.

### Phase 2 integration after #662

`b8702b58` and `6dbf0caa` have the same Git tree. Replay only the `4d2f10b5..33f23a55` delta on the squash in `33fe5da4`. The NSIS ownership, short path clipboard and dual WAL reader changes stay intact. Never replay this base into phase 3.

- Q-2 at `25011d46` removes both unused feedback commands and the automatic learning writer. The historical data and narrow database correction/confirmation methods remain. Neither the legacy toggle nor malformed enabled learning rows can supply rules or prompt hints. Confirmations and corrections use one write snapshot.
- Q-1 at `a2360165` moves the unmounted direct-provider batch writer to test-only code. Explicit requests report admission and skip reasons. The persistent worker still owns completion. Inspector detail and plan share a policy-checked semantic projection. A verified manual correction can supply a review target even without a usable provider result. Changes to its classified version require review. Query filter metadata remains separate from advisory semantic detail. No synchronization between stores or new schema.
- Integration exposed a Windows fixture treating the Unix slash as a volume root and an existing-job refresh regression. The tests use their actual root and require a refresh for work already underway. Windows targeted run before the final debug field check passed 306 with 6 ignored. Frontend typecheck, 2,904 tests, production build, governance and 169 final contract tests passed. npm audit reported zero vulnerabilities. Rust audits completed with pre-existing warnings.
- Keep native cloud and removable-media evidence, installed application and Apple Silicon recovery open in [#487](https://github.com/ArdenZC/Fylura/issues/487). No real account, credential store or development database used for destructive validation. No merge authorization.

## Pre-release phase 2

The authorized base is reviewed [#662](https://github.com/ArdenZC/Fylura/pull/662) head `4d2f10b5231c59ecf0f2b927d52e9eee47d8b081`. The last product change is [c05a7698](https://github.com/ArdenZC/Fylura/commit/c05a76985f587811aa28f31da17c28185cb158b7) on [codex/phase2-product-convergence](https://github.com/ArdenZC/Fylura/tree/codex/phase2-product-convergence). Compare the actual phase 1 merge with that base before proposing this branch against master. RELEASE=NO_GO.

The following findings extend the [numbered handoff](../project/research/FYLURA_P0_P1_FINDINGS_2026-12-30.md) and the Owner's 8dcfc50c audit. IDs overlap. These are scope-specific dispositions, with no change to historical findings, severity counts or release evidence.

### Runtime and authority

| Scope | Production change | Limits and evidence |
| --- | --- | --- |
| F5, N55, N56 | SQLite plus live WatcherCoverage and configured physical roots gate Dedupe start, scope, publication, reads, duplicate review, Analysis decisions and cleanup. Same-revision runtime failures can downgrade the UI. A stale healthy message cannot clear them. | A forced SQLite write failure and dead listener leave ordinary Files usable. A successful scan alone cannot certify coverage. Listener recovery and reconciliation restore eligibility. N56 remains partial. Only an unchanged exact batch that still owns the invalidation can restore it. Real changes, gaps and competing writes retain global invalidation. |
| R06, N96 | Enabled settings bind volume, native directory ID and creation time in the existing settings row. The renderer cannot submit this evidence. Preserve it through unrelated edits and rollback. Check it at registration, scan, watcher writes, reconciliation and Dedupe. | A replaced or unproven root needs verification. Verify the intended device and folder before disabling and re-enabling it. Unproven legacy rows and existing files stay intact. SourceUID and RootEpoch still identify observations. No cold-start scan, auto-enrollment or new table. Remount evidence remains outstanding. |
| R-2 with phase 1 S-2 | Dedupe and Analysis use the local-only library observation for file identity. Content reads keep the native open checks. | Offline, unknown-tag and link protections stay in place. No real OneDrive availability or failure percentage was established. |
| R07, N10, N14, TD-006 | Four classification entry points and plan analysis use one repository admission path. Cancellation synchronizes only rows it changed. No-op scope policy changes return early. The worker tests eligibility before looking up credentials, sleeps on idle wakeups and checks policy, source and readability before dispatch and publication. | Metadata classification remains advisory. Reopen tests cover interrupted, ineligible and valid jobs. Canceled jobs and disabled memberships resist manual retry. A changed file and an 8,192-unrelated-job fixture cover identity and write scope. A global user cancellation still targets all pending and running jobs. Real ACL changes and external providers remain unverified. |
| R08, U-5 | Three unregistered rule command wrappers are gone. V2 catalog and intent revisions fence execution and analysis admission. Distinguish index lag from missing consent. Preserve the actual admission count and blocker on replay. | Orchestration completion authorizes no file operation. Index publication applies current policy without replaying the plan. Existing bounded case variants already handled mp4. Added mixed-case tests including mp3, jsonl and ipynb. No new index. |
| R-5 | The existing coordinator defers a failed claim with per-cause retry deadlines. Other due intents can progress. An unreadable claim remains stored and flagged. A malformed Saved View no longer discards valid siblings. | Restart uses the existing frozen cause. Unsupported views remain stored and are omitted with a diagnostic, never converted into a wider query. A database read failure still propagates. |
| R09, TD-001, TD-015 | FileLibraryWorkspace and its pane owners read Query V2 and LibrarySelectionV1. Mounted stats, scan and job projections replace the umbrella store. Recent items request one modified-descending page, resolve IDs before Browse and select after admission. | Affected flows include app bootstrap, search handoff, scanner, rules and proposals, background indexing, execution, restore and cleanup. Journal completion refreshes mounted consumers. The Inspector, filters, content and Saved Views now live with File Library. Duplicate review lives with Cleanup. |
| R10, TD-005, N66 | Plan revisions own durable edits. The Operation Queue keeps the current preview name and never writes a second decision. Dry-run fingerprints bind the nearest verified target parent, its depth and physical volume and directory ID. | Unknown volume evidence stays conservative. Tests cover replacing a parent, Windows namespaces, plan conflicts, rename and recovery. Execution still requires backend revalidation, confirmation, journal and History. External drives and UNC shares need native proof. |

### Retirement measurements

Counts compare Git blobs from `4d2f10b5` and `c05a7698`. Source covers TS, TSX, JS, CSS and Rust under `src/` and `src-tauri/src/` plus `src-tauri/build.rs`. Exclude separate test files and test directories. The production line estimate also subtracts inline Rust items tagged for tests by token span. Physical counts include comments and blank lines. Moves are not deletions.

| Measure | Before | After |
| --- | ---: | ---: |
| Production source files | 816 | 806 |
| Frontend physical lines | 120,249 | 117,612 |
| Rust source lines including inline tests | 257,726 | 258,166 |
| Inline test spans excluded | 72,420 | 72,691 |
| Estimated production lines | 305,555 | 303,087 |
| Zustand definitions in src/store | 18 | 17 |
| Commands in build.rs | 250 | 248 |
| File Library store imports / decision store imports | 16 / 1 | 0 / 0 |
| Vault export / legacy content hook consumers | 1 / 1 | 0 / 0 |
| getPagedFiles / searchFiles consumers | 3 / 0 | 0 / 0 |
| Managed AI enqueue implementations / durable queues | 2 / 1 | 1 / 1 |
| Automation coordinators / additional polling loops | 1 / 0 | 1 / 0 |

- Vault had 15 files and 3,740 lines. Nine modules moved. Six files totaling 1,371 lines retired, including the page, legacy list, local collection model and styles. The two retired stores comprised 545 lines, four obsolete Organize components 410 lines and the retired AI adapter 181 lines. These are gross counts before replacements.
- Removed `get_paged_files` and `search_files` from command generation, registration, capability, facades, browser mocks and the permission matrix. Rust repository probes remain for migration, search, preview and Dedupe tests. Keep the existing scan-scope translation until rules, plans and settings all supply durable root/session IDs. Keep the copy-review dialog while Cleanup needs it.
- Through the product commit, 157 paths changed with +2,245 / −4,564 including tests and tools. Frontend source +361 / −2,998. Rust and build source +1,142 / −485 including separate Rust test modules +219 / −2. Frontend tests +626 / −1,028. Tool scripts +116 / −49. Capability and permission matrix each removed two lines. The four project and retirement documents are separate handoff edits.
- Keep one-off Organize, AI and deterministic Cleanup, manual and authorized automatic rules, content search, labels, notes, favorites, personal views, themes, multi-pane Files, Global Search and recovery. Broader product removal requires the Owner's decision. No schema, FTS, migration, CI routing, Search Window grant or user data change.

### Local Windows verification

| Tested commit | Evidence |
| --- | --- |
| `c75e4991` | Focused Rust library tests with desktop-runtime and performance-test-tauri passed 476, ignored 9. Includes watcher and scan recovery, Dedupe, Query V2, selection, queue and provider policy, rules, organization, journal, restore and Windows fixtures. Chromium UX-04, U4 and W2-06 passed. The performance architecture command passed with 50 behavior checks. |
| `be1693cd` | The subsequent R-5 changes passed 45 focused automation and Saved View tests. Rust formatting, desktop-runtime Clippy across all targets with warnings denied, and six migration, rollback and reopen tests passed. Chromium W2-07 passed at 1600×900 and 980×680 after updating the test-only entry, accessible names and wide inspector default. |
| `c05a7698` | TypeScript, production frontend build and the full Vitest suite passed, 2,903 tests in 262 files. Additional Rust Analysis, Dedupe worker, AI cleanup, search activation and index wake tests passed 84, ignored 1. Rust sources match `be1693cd`. No totals across overlapping filters. |

The initial Windows checkout converted hashbang and frozen research inputs to CRLF. Verification used the exact LF blobs in the isolated worktree without changing those files in Git. The original ignored performance and contention fixtures stayed ignored. Browser runs used the browser mock. Native file fixtures were isolated. No installed release, human accessibility or hosted CI result is inferred.

[Issue #487](https://github.com/ArdenZC/Fylura/issues/487) retains UNVERIFIED installed Windows and Apple Silicon coverage, including real cloud residency and no-download behavior, ACL revocation, native search launch, watcher outage and restart, removable volume identity, UNC and cross-volume execution, journal recovery and assistive technology. Keep [#637](https://github.com/ArdenZC/Fylura/pull/637) for macOS SIGBUS diagnostics. Phase 3 owns W-1 GC, X-5 indexes and structural migration work. Review the remaining TD-001 and TD-015 conditions in [TECH_DEBT](../project/TECH_DEBT.md).

## Pre-release phase 3

### Integration after #662

The original evidence below belongs to the earlier candidates. The integrated branch uses phase 2 at d2c918bc. It replays only the database changes in 33f23a55..2a7afbfd and excludes the identical WAL reader test already in b8702b58. The resulting storage budget test file matches 2a7afbfd exactly. Requalify the database paths with the new semantic projection and rule admission. Defer the Draft against master until the actual phase 2 merge.

### Original candidate and integration order

The Windows candidate on `codex/phase3-database-governance` depends on phase 2 [33f23a55](https://github.com/ArdenZC/Fylura/commit/33f23a5550b466b1de9e580a5839a10c63aff1c7). The desktop now binds conservative coverage before Dedupe recovery and wakes pending work after effective reconciliation. The restart, failed-persistence, listener and retry set passed 75 tests with 2 ignored. This preserves F1–F5, N55, N56 and the N96 grant checks without waking Managed Scan.

The reviewed base of phase 2 was `4d2f10b5`. [#662](https://github.com/ArdenZC/Fylura/pull/662) remains unmerged at `6dbf0caa`, master at `5a06d26a`. Keep the later NSIS ownership fixture (`cfe7869f`), Windows short-path clipboard test (`39666894`) and pooled WAL reader test (`6dbf0caa`) when reconciling the actual merge. R14 already includes the same reader test in its own edited file. Do not replay identical changes. Compare phase 2 to the real merge before its Draft, then do the same for phase 3 after phase 2 merges. TD-001 and TD-015 stay retiring. No release or merge authorization. RELEASE=NO_GO.

### R11 and R12

[ADR-0021](../project/DECISIONS/0021-schema-53-baseline.md) records the Owner-authorized boundary. Counts below come from SQLite catalogs and PRAGMAs on newly created isolated databases. Columns exclude hidden FTS columns and shadows. Index origins exclude shadows and internal SQLite tables.

| Catalog | 52 | 53 |
| --- | ---: | ---: |
| Business tables / FTS5 virtual / shadows / views | 63 / 4 / 17 / 1 | 60 / 3 / 13 / 1 |
| Visible columns / foreign keys | 914 / 46 | 880 / 41 |
| Explicit ordinary indexes (partial subset) | 117 (11) | 122 (11) |
| Explicit unique indexes (partial subset) | 4 (4) | 4 (4) |
| PK / UNIQUE automatic indexes | 57 / 26 | 55 / 23 |
| Triggers / initialized singleton or settings rows | 37 / 6 | 33 / 6 |

Empty version 0 installs the current core and shared domain builders directly. Versions 1–51 retain the historical conversions through 52. Version 52 enters the common retirement and indexing transaction directly. The final version write follows validation. Current opens avoid unconditional trigger replacement, volume recounts and root backfill. Missing known Journal guards are restored. Future, negative, corrupt, unversioned nonempty and conflicting sources fail closed. Resource planning includes the new index payloads and temporary sort space. Cancellation and rollback remain under the SQLite upgrade guard.

Only the unused #380 family retires. Check the full owned signature, outside dependencies, rows, synthetic heads, FTS document state and integrity before dropping four triggers, `global_index_generation_fts`, `global_index_generation_entries`, `global_index_generation_heads` and `global_index_generations`. The retired triggers are `global_index_generation_entries_ai` and the same prefix with `insert_guard`, `no_update` and `no_delete`. SQLite removes its own shadows and associated automatic indexes. Unknown contents or references require Owner recovery. No separate disposable #417 store was proven. Keep Library attribution and generation authority, unresolved legacy files, active volume revisions, AI queue and recovery, classification and rule history, Organization Plan, physical grants, personal metadata and sync baselines. Removed renderer stores and adapters provide no evidence to delete these rows.

### R13 through R15

| Original findings | Candidate behavior and remaining risk |
| --- | --- |
| X-5, P1-10 | The 52 audit found eight missing complete child prefixes. Two belong to retired heads. Add six indexes covering `ai_job_items(global_entry_id)`, `managed_scopes(global_entry_id)`, `ai_jobs(managed_scope_id,global_entry_id,input_fingerprint,created_at DESC)`, `scan_session_roots(effective_root_id)`, `duplicate_groups(last_built_run_id)` and `dedupe_authority_state(last_authoritative_run_id)`. Require complete nonpartial prefixes and indexed probes for every active FK. Remove `idx_files_path` only with the equivalent BINARY UNIQUE path key intact. |
| R-3 | Read normalized roots with health in one query. Probe up to 513 matches for positive tags, duplicate membership or a single explicit root. Join by rowid only for a complete set of at most 512 in the same transaction. Recheck all filters, exact/deferred totals, scope and cursor. Keep the ordered index for non-FTS pages if the probe is incomplete or unavailable, including broad filters. Retain the original ascending ID tie break and any required reverse-order tie sort. |
| W-1, P1-11 | Ready, enabled, authorized sources must match the completed revision and have no owner, pending coverage, errors, outstanding rebuild or bulk FTS work. Only stale non-directories last observed at least seven days ago qualify. Require explicit deletion or an unseen record older than a successful full baseline with an observed included successor. Keep directories, uncertain rows, all five business references including disabled memberships and terminal AI jobs. Unknown FK children stop collection. The scan hint is disposable. A pass examines at most 256 rows, deletes at most 64, budgets 64 KiB of indexed text and checks a 20 ms soft deadline. Cancellation or a lost write race rolls back without advancing the hint. Another publication can retry. |
| N54, P1-8, P1-9 | `files_au` compares rowid and binary name/path. Observation-only and stale-only changes skip FTS writes. The Global Index already guarded volume/name/path/extension changes. Keep its bulk cursor, interruption recovery and stale filtering. Existing idle checkpoint limits remain. No startup VACUUM, optimize or forced truncation. Freed pages can be reused without shrinking the main file. |
| T-5a, P0-4, N86 | Use a SQLite WAL-aware version probe and one bounded recovery-capable retry without CREATE. Recheck upgrade admission under BEGIN IMMEDIATE. Background opens refuse old stores. Scan completion, retry and Dedupe admission share one connection and one write snapshot. Keep eight pool slots, one minimum idle, five-second busy timeout, 64 MiB mmap and retained journal limits, large-build fallback and checkpoint suppression, NORMAL indexing and FULL critical Journal leases. Tests cover rollback and lease restoration. Hardware power loss remains unverified. |
| N96 | Preserve the settings-bound physical evidence and SourceUID/RootEpoch unchanged. No second root authorization table. Real removable volume, cloud, ACL and remount testing remains due. |

### Data and failure evidence

Local Windows Rust production source [e36dea19](https://github.com/ArdenZC/Fylura/commit/e36dea1962b31f8d709059c5646438e87b0a32e1) has tree `67079d5d75a8d87715987503da6d5dbd9183be8e`. The subsequent test fixture commit `77cca8de` preserves the production FTS update/delete triggers and restores the exact insert trigger in the bulk seed transaction.

- Compare normalized business DDL, constraints, seed keys and settings after direct installation and upgrade. Verify SQLite integrity, foreign keys, all active FTS indexes, searchable names, and unchanged rows in every surviving business table on a populated 52 fixture and its SQLite online backup/restore. Include physical root evidence, an attributed note and favorite, tags, saved view, pending Dedupe and AI work, synthetic provider reference, rule, plan, finding, pending Restore, Safe Trash and sync baseline. No credential-store access or actual developer database migration.
- Exercise earlier ledger conversions, schema conflicts, experimental data, unknown readers and foreign keys, low space, busy writer, cancellation, invalid versions, corrupt input, WAL reopening and repeat open. The killed-child test spills an earlier migration before commit. That is process recovery evidence. The 52 rollback test injects a late index conflict after retirement. SQLite backup copies of real Rust-created 52 fixtures took 289.327 ms and 2,574.503 ms to open and upgrade at 100k and 1M respectively, excluding backup time. Compare row counts and endpoint IDs in four large tables, authorization, two FTS hits and FK checks.
- Rust library filters covered database, indexing, automation, scan, watcher, Dedupe, settings, AI, organization, operations, cleanup, restore and sync. 1,300 passed and 42 ignored. Binary and integration targets passed 157, ignored 8 and failed 2. Both failures occurred while creating Windows symlink fixtures in `storage_analyzer` (OS 1314), before product assertions. No privileges were changed. After `77cca8de` the separate performance fixture target passed 3 with 6 ignored, and all 35 performance script checks passed.
- Local format, desktop-runtime Clippy across all targets with warnings denied, TypeScript, 2,903 Vitest cases in 262 files, remediation, performance architecture and production frontend build passed. npm audit reported zero vulnerabilities after retrying a TLS failure. Both Rust lockfile audits exited zero with existing advisories including RUSTSEC-2024-0429. No dependency, workflow or threshold change.

### Matched SQLite measurements

Windows, synthetic data only. Each row group contains N global entries, N files, N AI jobs and N job items. One volume, one managed scope, 4,096 stale rows and five sparse tag matches. Compare Rust-created databases at 33f23a55 and the Schema 53 candidate with the final composite index. These were implementation measurements before the final pre-25 space estimate and unversioned-name check. Use Python SQLite 3.49.1, 5,000 records per transaction, WAL, foreign keys on, NORMAL, 64 MiB mmap and journal retain limit, cache_size −2000, one writer and a second reader during contention. Times in ms, one build per size and version, medians for repeated probes. The File Library matrix below exercises actual Rust requests separately.

| Measure | 52 · 100k | 53 · 100k | 52 · 1M | 53 · 1M |
| --- | ---: | ---: | ---: | ---: |
| Main file bytes at first checkpoint | 185671680 | 187846656 | 1868632064 | 1891364864 |
| WAL bytes then / free pages then → after updates and GC | 8462512 / 401→344 | 8240032 / 401→400 | 10114632 / 629→564 | 9892152 / 629→628 |
| Fresh Rust open / median 3 process reopens | 147.11 / 18.67 | 42.72 / 9.73 | 145.70 / 17.58 | 41.81 / 9.08 |
| Global insert ms / rows per second | 1583 / 63156 | 1314 / 76076 | 16370 / 61086 | 15958 / 62664 |
| File insert / job insert / item insert | 1933 / 329 / 312 | 1863 / 331 / 339 | 22550 / 3092 / 3037 | 21650 / 3423 / 3174 |
| Child miss / sparse tag ID page | 5.019 / 44.189 | 0.004 / 0.054 | 49.599 / 455.401 | 0.004 / 0.059 |
| Exact global / path / job lookup | 0.005 / 0.005 / 0.007 | 0.005 / 0.006 / 0.006 | 0.005 / 0.005 / 0.007 | 0.005 / 0.005 / 0.005 |
| Single file observation / 1,000 files / 1,000 global entries | 0.063 / 7.508 / 3.329 | 0.024 / 1.327 / 3.184 | 0.078 / 12.413 / 3.179 | 0.050 / 1.521 / 3.128 |
| GC SQL window ms / deleted out of 256 | 2.947 / 0 | 10.202 / 64 | 2.599 / 0 | 11.455 / 64 |
| Pinned read / concurrent write / no-wait conflict | 0.001 / 0.063 / 0.001 | 0.001 / 0.024 / 0.002 | 0.001 / 0.076 / 0.003 | 0.001 / 0.026 / 0.001 |
| Passive checkpoint frames done / log while pinned | 344 / 823 | 564 / 970 | 725 / 1019 | 567 / 1024 |
| Harness peak working set MiB / CPU seconds | 27.43 / 4.58 | 27.74 / 3.95 | 29.59 / 48.48 | 30.23 / 44.44 |
| Process I/O read / written GiB | 0.68 / 0.46 | 0.53 / 0.45 | 8.64 / 5.30 | 7.17 / 5.34 |

The checkpoint caught up in all four cases after release. The GC timing isolates scan/probe/delete SQL, excluding coordinator and checkpoint overhead. Rust separately verifies the 65,537-child case, protected rows, disabled and rebuilding states, cancellation, pinned snapshots and retry. The earlier size veto deleted zero. The new indexes added 22,732,800 bytes at 1M and job inserts took about 11% longer. Process I/O counters include cached traffic. These runs do not establish physical device I/O, GUI cold-start, OS cache eviction, or whole-volume latency.

### Query plan evidence

- `PRAGMA foreign_key_list`, `index_list`, `index_xinfo` and `EXPLAIN QUERY PLAN` show all 41 retained FKs have full prefixes. GC changed from SCAN on managed scopes and the item autoindex to SEARCH using the new child keys. SQLite’s own FK checks use those indexes too. Exact paths use the retained unique key. Exact Global Search keeps the active-name covering index.
- For five sparse tags the former walk of `idx_library_files_modified` with correlated probes becomes a covering tag probe, a short JSON rowid list and INTEGER PRIMARY KEY searches. The small output still sorts. The AI lookup changed from the entry fingerprint index plus a temporary sort to the scope/entry/fingerprint/time index. An intermediate scope-only index caused 81,000 VM steps on single-entry invalidation. The composite fix restored the existing under-8,000 budget without changing the test.
- Representative plans retained indexed lookups for scan sessions, reconciliation, active Dedupe scope, Analysis pages, AI status/creation order, due automation and operation batches. Directory GLOB uses the active path range index. Enabled rules still sort by priority and reverse modified order can sort within ties. No unmeasured speedup is claimed.

### Query V2 validation and handoff

The initial debug matrix at `77cca8de` passed 100k but failed at 1M. The tag-any page took 7,586.450 ms against the 150 ms complex first-page limit. With statistics and 800,000 matching records, SQLite could choose a full sort for an incomplete probe. [8df9ab39](https://github.com/ArdenZC/Fylura/commit/8df9ab39d6afde5620885a115d90ca0c17ec9083) (tree `71f22b16be78979ceb45482978eb3e34e085f138`) restores ordered paging in that case. The new regression checks both sides of the cutoff and the root boundary. Query, organization and content tests passed 64 with one ignored.

On the same 1M fixture the first release run at `8df9ab39` brought the tag-any request to 23.695 ms. The matrix still failed. The filtered FTS page took 166.244 ms against 150 ms. The plan evaluated correlated tag and duplicate projections as new rows entered the sort. [5504c966](https://github.com/ArdenZC/Fylura/commit/5504c966b2ec5df82b2d18ae83036a3f9d1b6341) (tree `539e7bcc13b6a6bef7fcaad5597857561b4908f3`) limits the ranked rowids before projection, retaining every filter, scope and cursor condition inside the limit. The outer query preserves the tie order in the same transaction. A read-only SQLite comparison returned the same first 51 rows in all 12 combinations of sort key and direction on that fixture. The focused Rust rerun passed 64 with one ignored, including relevance cursors, an excluded root, tag ownership and date ordering.

The final local run uses `cargo test --release --locked --offline --manifest-path src-tauri/Cargo.toml --test file_library_performance -- file_library_query_matrix --ignored --nocapture --test-threads=1`. The 100k fixture was generated fresh. The 1M input was a SQLite backup of the pristine seeded fixture with integrity and schema checks before use. Each run used its own working database. The table reports warmed request times in ms, using the repository limits unchanged. The timed delayed count is separate from the first page. Debug and Release times are not a matched speed comparison.

| Rust matrix | Common P95 | Complex first-page P95 | Deferred exact count P95 | Tag-any | Filtered FTS |
| --- | ---: | ---: | ---: | ---: | ---: |
| 100k | 1.012 | 54.449 | Inline | 7.115 | 54.449 |
| 1M | 0.894 | 103.645 | 1574.81 | 24.938 | 103.645 |

### Scope and open validation

Relative to phase 2 at `33f23a55`, `schema.rs` shrank from 4,572 to 3,827 lines. Across touched files the net change is +861 implementation lines including SQL, +270 test lines, +3 fixture tooling lines and +136 documentation lines including ADR-0021. The split assigns test paths and trailing Rust test modules to tests, leaving small inline test helpers with implementation. The project grew overall. Preserving the sole historical conversion path, adding direct installation, rejecting ambiguous retirement and maintaining bounded reads account for the extra implementation.

Keep Windows symlink checks open until run with the required test capability. Issue #487, real power loss, installed Windows and Apple Silicon recovery, live external media and full-volume workloads remain unverified. Phase 4 owns further engine and volume work. No real user files or credentials were used. Keep release blocked pending the applicable checks, integration and Owner review.

## Pre-release phase 4

### Candidate chain and evidence boundary

The actual master at integration was `b8702b58`, identical in tree to `6dbf0caa`. [Phase 2 Draft #663](https://github.com/ArdenZC/Fylura/pull/663) is `d2c918bc` on `codex/phase2-integrated-classification`. `codex/phase3-integrated-database` at `06635c89` is its direct descendant. `codex/phase4-core-backend` uses that candidate as its review base. Phase 4 code at `cc7bf85a` has tree `7c6137914d7c6d4c564d364c8589fe3739a79940`. Reconcile the actual merge of each predecessor before targeting master. Keep Schema 53, ADR-0021, FULL journal durability and the existing permission and CI gates. RELEASE=NO_GO.

The [165-ID snapshot](../project/research/FYLURA_P0_P1_FINDINGS_2026-12-30.md) and the Owner's thirteen-round report for #660 at `8dcfc50c` use overlapping identifiers. Each row describes the tested path and its remaining boundary. Counts below are local invocations and may overlap. No severity percentage, issue-wide closure or installed-platform approval is inferred.

### R16–R22 implementation

| Work and original findings | Changed responsibility and evidence | Remaining boundary |
| --- | --- | --- |
| R16 · P0-1, W-4, P1-1, P1-4, P2-2, P2-3, N07 | `556ed719`, `799876c2`, `65945a8c` keep adjacent old/new USN names across read buffers, stop before an unresolved tail and require stable scope, parent and object evidence. A direct child can be proved by its parent ID. Nested ambiguity, conflicting spelling and scope transitions retain rebuild intent. MFT pending records have caps of 262,144 and 96 MiB estimated. Directory paths have caps of 1.5M and 256 MiB estimated. On exhaustion the resolver stops before checkpointing. | Test real journal wrap, multi-step renames, per-directory case behavior, ACL changes and rebuild cancellation on a large NTFS volume. P0-4 retains existing batch upsert and FTS progress. The actual large-volume fallback above 600 MiB needs measurement. |
| R16 · N20, N54, N87, P1-2, P1-3, P1-6, P1-7, T-4, U-2 | `799876c2` normalizes wildcard and text operands, keeps regex syntax, and exercises nine professional searches. `cc7bf85a` drops the unused second recursive walk. A single bounded walker publishes local metadata and reports gaps. A legacy path-only result may show an unverified parent. Activation requires current access and native evidence. Normal documents retain the open path and executable or unknown types use reveal. | Sparse hits still take up to 245 windows. Retain the compact budget, incomplete coverage for undecided entries, and existing Smart Lean exceptions. Real corpus, APFS, UNC, live revocation and complete Unicode equivalence across all modes are open. |
| R16 · W-1, P1-8, P1-9, P1-11, P1-13 | `0805a159` bounds GC hints to 256 volumes and discards the hint on disable. R14 retains the 256-row window, 64-row deletion cap, FK, FTS, coverage and rebuild fences. Spotlight shares one 4,096-item callback budget ahead of the replay queue and uses at most 131,072 mappings and 32 MiB key text per cache. A missing or reused removal hint requests reconciliation. | Keep stale directories, offline sources and linked rows. Schema 53 lacks an indexed reverse parent lookup sufficient to prove no descendants across the whole source inside this budget. No broad DELETE or VACUUM. Callback, APFS mount and long-running FSEvents behavior require Apple Silicon. |
| R17 · N30, N55, N56, N58, N66, N89, N91, N96, R-2, S-2, V-2 | `a6fa9a74` and `cc7bf85a` consolidate Windows no-recall metadata and object ID observation. Namespace, verified local, ordinary and search-with-read-access checks retain separate purposes. Recheck the observed version for managed work. Preserve F1–F5, zero Managed Scan on startup, Watcher recovery and global Dedupe invalidation when coverage is uncertain. | No change to existing historical SourceUID or RootEpoch ownership. Keep real cloud eviction, removable volume replacement, reparse/UNC and process loss during SQLite outage open. No new renderer watcher. |
| R18 · X-1, X-2, Z-3, R-1, R-4, Q-4, Q-5, S-5, V-5 | `d0a3aeac` and `65945a8c` reserve destinations by verified ancestor and remaining components and block duplicate and ancestor targets before grouping. `5ada5155` verifies an explicit basket pair and logged move IDs. `3e3dc7df` and `23cbae7c` add one main-window-only manual preview batch of up to 500, bind explicit extensions and block occupied cycles. Comparison keeps ambiguous names and local errors distinct. Sync defers unnecessary first-contact hashes until confirmation evidence is needed. | Keep unsafe mirror deletion blocked. No implicit AI or rule extension change. Windows cloud and cross-volume preview needs installed tests. Keep further basket and comparison interaction in R26. |
| R18 · N25, N66, N79, N81, N82, N85, U-3, Z-2 | `808bb10a` and `afd135be` reuse a verified claim digest for the same Windows object at immediate publication. Same-byte substitution is refused. Safe Trash shares historical claim, target and source checks while keeping separate expected physical IDs. Preserve full hashes for independent copies, directories and uncertain recovery. Archive reservations reuse the name key. | Pre-mutation proofs still read content. Cross-volume copy success grants no retirement right. Retain `source_cleanup_pending` and unknown objects for review when a safe claim is unavailable. Capacity loss, cross-device recovery, clone/hard-link topology and interrupted archive publication need native tests. |
| R19 · Q-5, N56, N59, U-1, V-6, Z-4, R-2 | `8c1b8443` isolates changed findings under per-item CAS. Run, detector set, authority, provider policy and coverage changes still block publication. `c0210df9` distinguishes estimates from measured allocation and skips prehash for aliases of one object. | Keep global F5 eligibility. Compression, sparsity, hard-link sharing and cloud cache reclaim require disk-specific evidence. A directory name or AI suggestion cannot authorize deletion. |
| R20 · N30, N50, N92, Y-6, W-5, V-5, X-3, T-5a | `3e364523` signals independent owners before bounded waits. Retry reuses pending joins. `ae70496d` forwards the run token through 64 KiB reads and PDF work, rejects publication on cancellation or revoked scope, and settles unfinished item states. The existing WAL-aware background startup probe passed. | Native synchronous reads can still block between checkpoints. Keep shutdown and update admission closed during pending writes. Suspend, logout, wake, installer handoff and power failure are open. |
| R21 · N39, N42, N61, N89, N91, N92, Q-3, S-3, T-3, T-5b, V-1, U-4 | `722629aa` handles UTF-8 EPUB component decoding, traversal checks and structural parsing before truncation. Gated no-Range media returns the full 200 response up to 16 MiB, otherwise signals 406. Valid and invalid ranges exercise 206 and 416. `16fa4a02`, `e4bd0df0` and `fc1a7caa` parse lengths and effective trailers, select referenced streams and reject unsupported visibility, crop and transform cases. `ae70496d` hashes during reading and keeps a fresh provider check. | No unrestricted audio buffer or unlimited streaming. Complex PDF rendering and encrypted/hybrid variants beyond the supported subset stay unverified. Keep existing archive budgets and Quick Look ownership checks. Real host cancellation and crash cleanup remain open. |
| R22 · N50, N51, N52, P1-12, P2-3, S-1, S-4, T-1, T-4, U-2, V-3, V-4, W-2, W-3, X-6, X-7, Y-7 | `a6fa9a74` shares the Shell path adapter for Reveal and Clipboard. `ce7433c4` bounds fragmented reads and refuses incomplete declared captures under the [ISequentialStream Read contract](https://learn.microsoft.com/en-us/windows/win32/api/objidl/nf-objidl-isequentialstream-read). `eb31247c` cancels only registered service pipe I/O and drains actual leases before stop. `65945a8c` adds junction and hard-linked database tests to the existing SID, parent and file handle protections. | One index operation stays serialized. Verify SCM stop, fairness, lease loss across sessions, COM and Shell helper lifetime, installation path ACL, upgrade conflict, credential partial failure and cross-account ownership in disposable installations. Preserve [#637](https://github.com/ArdenZC/Fylura/pull/637) for SIGBUS. |

### Measurements and limits

All measurements used isolated Windows fixtures. Rows from different commits or workloads cannot establish a before/after speedup. Only the writer pair used matched modes. A generated SQLite catalog does not measure a physical million-file scan.

| Commit and workload | Observation | Cost or limit |
| --- | --- | --- |
| `06635c89` release Query V2 matrix | Ordinary and complex first-page P95 were 0.554 and 43.657 ms at 100,001 rows, 1.007 and 80.856 ms at 1,000,001 rows. Both gates passed. | Historical complex reference 103.645 ms. Threshold remains 150 ms. Separate deferred count P95 was 1,264.134 ms. |
| `a6fa9a74` release paired writer, 100k candidates, 60k rows | Four-run medians in candidates/s, legacy → optimized. Initial 4,537.6 → 8,365.2. Replay 9,915.4 → 93,173.8. Median database size was 106,020,864 bytes for both. | WAL 6,443,712 → 12,026,312 bytes. Maximum sampled RSS 84,099,072 → 84,000,768 bytes. WAL growth remains a cost. |
| `a6fa9a74` release filename and ordinary search | 1M compact projection 91,162,881 bytes, reallocation estimate 116,654,061 bytes, build 609 ms. 100k compact build 404.56 ms, 9,968,455 bytes. Ten ordinary query cases had warm/reopened P95 of 0.503–3.785 ms. | Projection accounting excludes the rest of the process. Synthetic names and paths. |
| `799876c2` release incremental and advanced search | 100k descendant rows changed in 196 pages, 672 ms total, largest page 5.195 ms. MFT held 43,777,780 estimated pending bytes. Cancellation after emit 128 returned in 5.3062 ms. Nine 1M-row advanced cases passed in 245 windows each. | First positive 119–1,230 ms. Exhaustion 1,168–1,230 ms. No-match case 1,212 ms. Preserve resumable empty pages. These are generated inputs. |
| `eb31247c` real Browse, debug test binary | 90,000 files and 10,000 directories. 391 pages. First 256 entries in 10 ms, complete in 5,858 ms. Sorted first page 816 ms, complete in 5,824 ms. | Single observations. Peak sampled unsorted RSS 155,238,400 bytes. Handles 186 → 187 → 186. Session and reference counts returned to zero. |
| `cc7bf85a` real Managed Scan pressure, debug test binary | Nine roots, 100,008 entries, eight active background grants. Twenty foreground first-page samples per condition. P95 idle 552 µs and loaded 601 µs. Existing 2× target met. | Cancellation released leases. Queued and running counts reached zero. No full-scan throughput claim. |

### Source accounting

`06635c89..cc7bf85a` changed 99 files (+5,002 / −2,179) before the four handoff updates. The count uses tracked `src` TS/TSX/JS/CSS and Rust in `src-tauri/src`, `build.rs` and native crates. Exclude named tests, test directories and native harnesses. Subtract Rust item spans with `#[test]` or plain `#[cfg(test)]` using syn. This is a physical source estimate. Combined feature guards and embedded diagnostic seams can still count as production.

- Production-bearing files 832 → 839. Estimated production lines 310,822 → 312,346 (+1,524). Dedicated test files 372 → 372, 147,087 → 147,461 lines. Inline test spans 71,914 → 72,837. The IPC matrix gained a row. Four existing project documents carry this handoff.
- Rust files above 800 / 1,500 / 3,000 physical lines changed from 84 / 45 / 22 to 85 / 45 / 22. Organization queries 7,296 → 6,912, storage analyzer 6,781 → 6,445, MFT 1,234 → 1,171, extractors 1,850 → 1,783. Coordinator 4,366 → 4,394, repository 4,169 → 4,176, manual transfer 4,177 → 4,221, App Control 3,544 → 3,563 and content 8,142 → 8,187. Scanner 3,530, Watcher 4,294 and workspace preview 4,373 remain large.
- Seven new source modules isolate MFT path resolution, verified destination evidence, dry-run reservations, recovery identity, bounded reads, structural PDF objects and PDF visibility. One unused Windows recursive collector and the separate Windows fallback ID reader were removed. The durable repositories, file executor, recovery journals, scheduler and preview registry were retained. TD-008 and TD-009 stay open.

### Local checks by code revision

- Phase 2 `d2c918bc` had 72 AI tests and Clippy pass after the earlier 306-test run. Keep earlier UI and IPC results in the [phase 2 entry](#phase-2-integration-after-662). Phase 3 `06635c89` passed 257 selected library tests and 61 migration, AI provider, classification and Library integration tests, with 12 ignored. Both additional release matrix tests passed. Existing upgrade and rollback coverage remains in place.
- `799876c2` selected Rust run passed 1,588, failed 4 and ignored 61. The direct-child rename regression was fixed in `65945a8c`. Six organization fixtures without a physical source then failed the stronger Windows preview. `a21da62b` supplied isolated real files and passed 198 with 10 ignored. No source availability check was relaxed. The earlier startup upgrade probe, Dedupe (13) and global search hardening (3) passed at `799876c2`.
- `65945a8c` passed the native Rust workspace (60), typecheck, 135 focused UI/IPC tests and production build. `afd135be` passed 53 storage/recovery tests. Storage integration passed 63 and failed 2 on fixture creation. `ae70496d` passed 220 content/preview tests with 10 ignored. `fc1a7caa` passed 31 PDF and publication checks. `0805a159` passed 29 GC, lifecycle and portable Spotlight checks. `eb31247c` passed 72 service/stop checks including cancellation of a real anonymous pipe read.
- `cc7bf85a` passed Rust formatting, desktop all-target Clippy with warnings denied, 51 fallback/identity/authorization tests and all 2,910 frontend tests in 262 files. The combined desktop and performance-feature Rust library selection passed 1,608, failed 3 and ignored 61. All three failures were the uninstall symlink fixtures below. The selection filtered out 534 tests.
- Five Windows tests failed during symbolic-link fixture creation with OS error 1314. Storage failures were `cleanup_root_symlink_to_current_temp_is_not_automatically_allowed` and `cleanup_root_symlinks_to_system_directories_are_rejected`. Uninstall failures were `cleanup_refuses_a_symlinked_app_data_root`, `cleanup_rejects_redirected_ancestor_and_hardlinked_database` and `pinned_cleanup_refuses_a_late_redirect_and_preserves_both_trees_and_keys`. The independent junction and hard-link checks passed. All five original tests remain required.
- Continue [#487](https://github.com/ArdenZC/Fylura/issues/487) for installed and real-device qualification, including symlink permissions, native Shell/COM, OneDrive, multi-account SCM and uninstall, physical volumes, Apple Silicon, interruption and recovery. Cold application launch, resident service CPU, physical disk traffic and full-volume peaks remain unmeasured. No CI monitoring or merge. Owner and ChatGPT review remains pending.

## Pre-release phase 5

### Dependencies and earlier CI failures

The code under review is `3513baa44eb26bbd653d7c709798d664c263e5f4` (tree `d47f5da2358b79f3e9f7ba6e897e1786bf6bc1b7`). Phase 5 starts at `f04fe063`. Master `b8702b58` contains #662. #663 remains a draft on master. Phase 3 awaits that merge. #664 targets phase 3. The two successive `git merge-tree` comparisons reproduce the phase 3 and phase 4 trees, including the fixes applied separately to each branch. Recheck against actual merges.

| Candidate | Repair and Windows evidence |
| --- | --- |
| [#663](https://github.com/ArdenZC/Fylura/pull/663) `fe38fae3` | Unix now verifies the identity of the open handle with device and inode. Windows retains its native checks. The Task 06 preview uses actual files inside its authorized temporary root from creation. The 10k ledger case remains. The focused Rust suite passed 51 tests and ignored one benchmark. Running the release benchmark separately passed 100, 1k and 10k. The 1k dry run took 618.231 ms. |
| `codex/phase3-integrated-database` `28738fde` | Same repairs on Schema 53 without replaying the WAL fixture. The focused Rust suite passed 51 tests and ignored one. |
| [#664](https://github.com/ArdenZC/Fylura/pull/664) `9c8df31d` then `f04fe063` | Two Windows preview tests now create their own sources. The focused Rust suite passed 57 tests and ignored one at the first commit. U3 checks case conflicts separately. The original 135 unknown expectation failed. One known size mismatch leaves 134 unknown results. On the second commit the main U3 sequence passed, the interrupted multipane leg passed separately and the release benchmark passed with 670.525 ms for 1k dry run. |

No hosted rerun result is claimed. Apple Silicon compilation and execution remain unverified here. No change to workflow, threshold, real user data or schema.

### Responsibility and evidence

| Work | Current owner and regression boundary |
| --- | --- |
| F6 `138ddb54` | Query V2 keeps indexed type, purpose, lifecycle, risk and confidence for detail, lists, sort, filters, counts, saved queries and selections. One optional `organizationAdvice` group in Inspector uses the live plan resolver. User corrections take priority. Historical provider actions cannot become current advice. Scope and provider changes advance the existing query revision. No row-by-row IPC, bidirectional write or advice filter. The shared Inspector and plan test covers current, corrected and expired results. Existing tests cover authorization, identity drift and paging. |
| R23 `cc947a2e` | A window shares tag and saved view catalogs. Concurrent readers join a pending read and a late response cannot overwrite a later mutation. The pane retains applied view ID, query and selection. Four panes use two shared catalog projections in place of eight. |
| R24 `3dbf7e5d`, `3c1d5d4c` | Settings and rule controllers own their lifetimes. Unmount aborts pending registration and releases listeners. An obsolete mock hid the real rule hook in the first full run. The replacement mounts it in StrictMode and checks one settings, catalog, rules and hotkey registration call, zero startup scans and no settings rewrite. TD-002 meets its ownership exit condition. |
| R25 `14698752`, R-1 | Toolbar composes pane, clipboard, name, archive, progress and review hooks. Transfer review derives transfer, plan, conflict tickets, skip, keep-both and overwrite choices from one task, removing six state copies and one synchronization effect. Manual names use batched previews. Preview and confirmation still precede backend ticket validation, execution, Journal and Restore. |
| R26 `d4bb7845`, `3513baa4` | Workbench owns layout. Session restore cannot replace newer navigation. Mutation refreshes coalesce across hidden panes. Q-4 accepts an explicitly selected available pair from a 41-item basket and drops stale comparisons. Smart views use the current Browse owner and name the actual substring filter. The two-pane regression switches .mp4 to .zip, checks the other pane and clears. N103, T-4, U-2 and R-4 retain native identity, activation and Shell acceptance requirements. |
| R27 `b88ff17d` | Current committed row actions serve list and grid. Stable primitive layout inputs and immutable summary reuse keep selection changes local. Virtualization leaves cross-page authority with the backend. |
| R28 `4a08591f` | Stale host, session or version invalidates an asset response. Only simultaneous identical image reads share a promise. Retired media unloads and releases URLs. T-5b retains bounded range handling above 16 MiB. Q-3 shows partial EPUB status. S-3 and T-3 distinguish missing, encrypted and unsupported document states. Keep Duplicate Copy Review and the native read gate. |
| R29 `c2ddd4de`, X-3 | Retire 14 unused API aliases, four Restore DTOs, one preview error type and an unused runtime detection helper. Share transfer request typing and bounded binary subview parsing. Reject malformed frames, cancelled comparisons and unknown states. All registered commands and grants remain unchanged. The native command and permission lists remain separately maintained under TD-010. |
| R30 `d6d3b9f3` | Replace 28 alias names with semantic tokens. Retire unused button, command strip, Browse row and pane selectors. Preserve dynamic classes, theme overrides, portal selectors and versioned stylesheets that still have contracts. TD-007 awaits native visual checks. |

### Scale, timings and costs

Physical lines from UTF-8 Git blobs at `f04fe063` and `3513baa4`. Counts include blank lines. Static registrations are source sites. They do not count simultaneous listeners.

| Measure | Phase 4 | Phase 5 |
| --- | ---: | ---: |
| src TS, TSX and CSS files / lines | 469 / 118,131 | 479 / 117,527 |
| Same, excluding browserMockApi and fileWorkspaceMockApi | 467 / 110,389 | 477 / 109,799 |
| TS and TSX files / lines | 419 / 98,763 | 429 / 98,964 |
| Over 800 / 1,000 / 1,500 TS or TSX lines | 20 / 17 / 6 | 20 / 16 / 5 |
| Toolbar / Workbench / Runtime lines | 2,291 / 1,408 / 499 | 316 / 1,081 / 235 |
| Zustand construction sites | 21 | 21 |
| Direct window or document registrations / listenTo call sites | 106 / 31 | 106 / 31 |
| Build command names / default grants / Search grants | 247 / 256 / 11 | 247 / 256 / 11 |
| CSS files / lines / bytes | 50 / 19,368 / 566,703 | 50 / 18,563 / 546,482 |
| Token references outside the alias declarations | 67 | 0 |
| Production assets in bytes, JS / MJS / CSS | 3,318,919 / 1,375,838 / 693,153 | 3,326,771 / 1,375,838 / 673,726 |

The extra 201 TS and TSX lines include guarded lifecycle cleanup, explicit ownership and wire validation. Moving code alone earns no reduction. The remaining files above 1,500 lines are the bilingual dictionary, shared domain definitions, Settings view and two development mocks. Keep the live contracts and UI together for review. Broad mock and tooling cleanup belongs to phase 6. The Rust diff spans five files with +98/−35 including in-module tests. Frontend tests span 15 files with +247/−34. One browser script changes by +22/−1. Five project, remediation and permission documents change by +88/−10.

Two local Chromium comparisons used the same machine and fixtures. These are diagnostic observations. No native IPC, backend read latency or cold-start gain can be inferred.

- At 1440×900 a development-only profiler varied the W2-11 logical Browse total across 1k, 10k and 100k. The page had 32 loaded entries, 25 rendered rows and 976 DOM elements in each case. After a warmup, Browse click to first row took 712/734/720 ms at `f04fe063` and 669/657/667 ms at `b88ff17d`. One selection ran the row body 150 times before and twice after. Commits stayed at 3/3/4. Forty scroll steps to y=1840 ran 3,008/2,950/2,882 row bodies before and 96 each after. Commits rose from 49 to 50. Frame interval P95 was 50/50/49.9 ms before and 33.4/49.9/49.9 ms after. The large cases show little frame-time change.
- At 1920×1080, `f04fe063` to `d6d3b9f3`, one and four panes retained 1,061 and 1,309 DOM elements. After GC, JS heap grew from 29,793,444 to 30,941,612 bytes and from 31,869,932 to 32,555,004 bytes. In 30 selections with synthetic scan progress every 20 ms, click through two animation frames measured 165.1 to 134.3 ms P95. A concurrent browser run adds noise. Real scans, whole-process memory and filesystem pressure remain unmeasured.
- W2-11 at `b88ff17d` passed eight lifecycle cycles at two sizes plus 1.25× and 2× density checks. The two final samples had 49 durable listeners, zero active thumbnails, 116/116 and 62/62 URLs created/revoked and one active timer each. The mounted thumbnail test enforces four concurrent requests and cancellation. The samples do not establish a leak-free native session.

### Validation and remaining acceptance

- At `138ddb54` the focused Rust suite passed 105 tests and ignored one benchmark. At `cc947a2e` the release query matrix passed. Common and complex first-page P95 measured 0.697 / 41.212 ms at 100k and 0.402 / 76.621 ms at 1M. The complex threshold remains 150 ms. Deferred exact count took 1,136.269 ms at 1M. These are synthetic SQLite rows. At `c2ddd4de` schema tests passed 36, migrations passed 21 with two older 100k migration benchmarks ignored. Rust format and desktop all-target Clippy passed. Rust source is identical across these phase 5 commits and `3513baa4`.
- U3, W3-10, UX04 and Files folder drop passed at `d6d3b9f3`. The first full Vitest run exposed two obsolete startup harness failures resolved in `3c1d5d4c`. The expanded multipane browser test passed on the `3513baa4` production sources before adding its result label. At `3513baa4` Vitest passed 2,920 tests in 262 files including IPC and browser mock contracts. TypeScript, production build, performance architecture (50) and remediation (14) passed. The latter two counts overlap the full suite. U4, W2-06 and seven cleanup visibility cases also passed.
- Five local Chromium checks at `3513baa4` covered Classic and Liquid Glass, light and dark, 980/1180/1440 widths, 1×/1.5×/2× density, reduced motion and forced colors across the sample. They exercised focus return, Escape, selection and overflow. Screen reader, native contrast and the full display matrix remain unverified.
- [#487](https://github.com/ArdenZC/Fylura/issues/487) retains installed Windows, real shell activation, OneDrive, multi-user, external volume, restart, power loss and Apple Silicon acceptance. Five earlier Windows symlink failures remain open. The isolated privilege probe still returned OS 1314. No substitution with junctions. Real end-to-end AI organization, cleanup, Restore, active writer exit and cloud behavior require native fixtures. Preserve [#637](https://github.com/ArdenZC/Fylura/pull/637). Review and release decisions remain with the Owner. RELEASE=NO_GO.

## Pre-release phases 6 and 7

### Integration and boundaries

The sole review candidate `codex/p67-integrated` builds on [#665](https://github.com/ArdenZC/Fylura/pull/665) at `afe24f1dafd890edc6d11ba1ea9b9a15941388b0`. The [current status](../project/STATUS.md) records the preceding dependency chain. The code checkpoint is `3fc9cd79f9e8a1b713217183b31970a3dbbb282e`, tree `5ec6a824de38b8e7de87e2f7e59caccd3e384777`. Against the phase 5 base, 50 commits change 172 paths with 8,450 insertions and 2,518 deletions. This includes 32 paths under tests and src-tauri/tests, embedded regressions in source modules, the installer and the permission matrix. These are diff counts. No deletion target or resource improvement is inferred.

- R-A links lower-level publication proof to Operation Journal, Copy Undo, Restore and Safe Trash. A namespace change alone cannot retire a source. Keep claims and review ambiguous outcomes. Replacement backup and incoming proof remain separate. Preserve legacy entries that cannot prove identity. No additional persistent method field is authorized.
- R-B and R-C retain scan, index and read authorities. Watcher gaps survive transient database failure. FTS retains live writers. Dedupe uses the claimed revision. Preview checks the indexed observation before granting a lease. Path spelling can help a projection but cannot authorize mutation.
- R-D and R-E bind disclosure, artifact lifetime, preview, cancellation, selection and rule results to their current owners. A committed prefix remains visible on a later failure. Rule changes and file writes still require the existing review and confirmation paths.
- R-F and R-G retain Schema 53, the original migration chain, FULL journal requirements and existing CI gates. The historical 35 fixture comes from `d7c96c1481caf5105ce82702ca95c2998d83b6cf`. Its generation recipe is in `src-tauri/src/db/schema/historical_fixture.rs`. Synthetic downgrades exercise other versions separately. Tests use disposable data.

### Windows local evidence by revision

All Rust commands use `--manifest-path src-tauri/Cargo.toml` with the local Windows toolchain. Cargo tests used `--offline --features desktop-runtime` and the named filters below. Results overlap across runs and should not be added. Host checks and per-platform qualification are separate.

- `232bc35981174e2fc91279ec1e17ce3e1b15f09f`, tree `865513a96409849d8fc8a6dc246792536a11224a`. The selected `cargo test --lib` covered file operations, identity, read gate, archive, clipboard, AI, content, rules, Dedupe, watcher, index, scheduler, storage, migration and uninstall. It passed 1,146, failed 4 and ignored 18. The separate database query, scan and connection selection passed 52 and ignored 4. Search focus, Spotlight state, path alias and settings tests passed 25 in the same Rust test binary. The Dedupe integration suite passed 13. Frontend tests passed 2,950 after fixing a stale admission assertion and reducing LibraryMode below its existing limit.
- Initial failures at `232bc359` included three uninstall symlink fixtures and Windows sharing error 32 during deletion of the upgraded test database after its assertions. The migrations target passed 18, failed 3 and ignored 2. The storage target passed 63 and failed 3. Four synthetic databases had future columns left in older layouts. They did not represent a historical ALTER sequence.
- `d7b5042f6405e392062776ae5e3e6c59c4fab5ad`, tree `0a3aa20e0c4b1584c40103876cdd056f3d0b80b6`. Removed later columns from the disposable pre-22 and pre-39 fixture layouts. Kept DDL validation intact. Retry only sharing violations on owned test teardown, with final removal required. `cargo test --test migrations` passed 21 and ignored 2. `cargo test --test storage_analyzer` passed 64 and failed the two symlink fixtures. The `--lib` automation, trigger service and baseline selection passed 30 including the historical database test. The worker and recovery selection passed 11. Explicitly running the ignored #345 contention test exposed pool exhaustion in the test harness before replacement admission.
- `2cd136c123dbed7b6277cd1c47ca3a6deaa70e2b`, tree `8eac5461446a53dca2fdc5505f45fa22712cc012`. The six capacity fillers now wait before connection checkout. Real owner and contender still block immediately before their transactions. With `--features desktop-runtime,performance-test-tauri --lib`, the #375 scan, reconciliation, first lease, FTS, linked Undo and replacement selection passed 11. Explicit `--ignored --exact scanner::tests::issue345_concurrent_real_managed_scan_writers_hold_and_release_authority` passed. The eight-slot fixture reported 433 ms contender wait, 192 ms foreground wait, zero active traced writers at finish, and progress after cancellation. These timings describe this controlled run only. Desktop `cargo clippy --all-targets -- -D warnings` passed.
- `3fc9cd79` changes only the preview queue and its frontend tests since `2cd136c1`. New tests first reproduced late manual reacquisition overwriting a newer scope and overlapping pages advancing by the wrong count. The queue and workflow selection then passed 117. `npm run typecheck`, `npm test -- --maxWorkers=5` (2,953 tests in 263 files), `npm run test:performance:architecture` (50 tests), `npm run build:frontend` and `cargo fmt -- --check` passed. The preflight plan retains the normal path-based checks.

### Remaining acceptance

Five original Windows tests still fail at fixture creation with OS 1314. The [phase 4 failure list](#local-checks-by-code-revision) names all five. Repeat them with legitimate symlink privileges in an isolated test environment. Junction and hard-link checks do not satisfy them. Ignored performance, real clipboard and long-running recovery tests retain their original controls. The full Rust workspace, all feature combinations and hosted CI were not run for this checkpoint.

Use [#487](https://github.com/ArdenZC/Fylura/issues/487) for installed Windows 11, Shell and clipboard interchange, service replacement and multi-account uninstall, real NTFS and independent volumes, cloud providers, interruption, recovery, scale and GUI acceptance. Apple Silicon macOS 13+ must exercise APFS and portable volumes, FSEvents, Spotlight, Quick Look, login items and descriptor-bound removal. Preserve [#637](https://github.com/ArdenZC/Fylura/pull/637) as independent SIGBUS evidence. No real customer database, other account, release package, tag or merge is part of these results. Owner and ChatGPT review pending. RELEASE=NO_GO.

### Historical dispositions

The 105 historical records contain 75 focused fixes, 1 prior fix, 3 aliases, 12 partial results, 12 unverified entries, 1 inapplicable action and 1 withdrawn counterexample with limited non-reproduction. These counts cover records, including test contracts. They do not count distinct production defects. FIXED means the stated code path and focused regression only. PARTIAL identifies remaining proof or scope. Each row inherits the revision-specific results above. The native column concerns installed device acceptance. A dash means a test contract or missing historical identity has no separate device verdict.

| ID | Work | Disposition | Source, test or remaining dependency | Native |
| --- | --- | --- | --- | --- |
| A01 | R-D | PARTIAL | `6ed8cb23` PDF metrics reject invisible suffixes after glyph advances and TJ offsets. Complex fonts and real page comparison remain open. | UNVERIFIED |
| A02 | R-D | FIXED | `6ed8cb23` PDF extraction policy changes invalidate obsolete artifacts. Mixed low-CID and stale-text checks cover the new policy. | UNVERIFIED |
| A03 | R-C | PARTIAL | `5bbe010f` content/source and fs_safety compare the opened handle before and after hashing. Equal-byte replacement fails. macOS descriptor runs pending. | UNVERIFIED |
| A04 | R-D | FIXED | `acbb790d` Content publication rejects an earlier read finishing after the newer job owns the file. | UNVERIFIED |
| A05 | R-B | FIXED | `0341e380` Tree Sync continuation advances independently of remaining hashes. Restart and shared-budget tests cover partial pages. | UNVERIFIED |
| A06 | R-C | ALREADY_FIXED | `9d2fd1dd` Legacy path hints cannot open or reveal a replaced entry. search_focus_tests confirm only unverified parent navigation. | UNVERIFIED |
| A07 | R-B | FIXED | `1022b33f` scanManagerSnapshots covers stale polling and completion against the admitted session and revision. | UNVERIFIED |
| A08 | R-E | FIXED | `39ad87e1` and `3fc9cd79` queue ownership prevents stale finally handlers clearing new execution. operationQueueCallbacks covers supersession. | UNVERIFIED |
| A09 | R-C | FIXED | `db747862` Result projection conservatively preserves exact components. Manual rename tests distinguish Windows case changes and literal POSIX backslashes. | UNVERIFIED |
| A10 | R-D | FIXED | `5fc4ef3d` AI settings saves invalidate cached Inspector advice. Settings and content review tests cover refresh. | UNVERIFIED |
| A11 | R-E | FIXED | `1b6605b4` useRulesStore publishes rows only across a stable catalog revision. RulesView tests reject torn hydration. | UNVERIFIED |
| A12 | R-B | FIXED | `64f095c7` Watcher registration masks unrecorded loss. Old worker, failed handoff and reconciliation tests keep healthy coverage fenced. | UNVERIFIED |
| A13 | R-C | FIXED | `9b5943f6` Managed worker compares scope directory identity before use. A replaced root containing the original file is rejected. | UNVERIFIED |
| A14 | R-F | FIXED | `b934fb12` Baseline checks DDL including columns, CHECKs, defaults, indexes and triggers. Corruption, WAL and authentic 35 tests pass after fixture corrections. | UNVERIFIED |
| A15 | R-B | PARTIAL | `50059f84` macos_pending keeps distinct path rows for hard links to one object. Portable alias test passed. APFS pending. | UNVERIFIED |
| A16 | R-C | FIXED | `9f4ae505` Clipboard registration serializes external Cut ownership. Ticket tests cover concurrent reads and generation changes. | UNVERIFIED |
| A17 | R-B | FIXED | `44c36a0e` MFT unresolved paths retain partial coverage. Windows reconstruction and source coverage tests distinguish omissions. | UNVERIFIED |
| A18 | R-A | FIXED | `8597886f` ZIP stage substitution cannot publish or clean up the incoming object. zip_stage_swap regression passed. | UNVERIFIED |
| A19 | R-A | FIXED | `8597886f` ZIP cancellation and missing archive after publication preserve committed progress. Partial extraction tests passed. | UNVERIFIED |
| A20 | R-D | FIXED | `f0e75e76` Worker and cleanup responses recheck live settings. Post-dispatch policy changes reject earlier advice. | UNVERIFIED |
| A21 | R-D | FIXED | `acbb790d` File deletion revokes even an in-flight item without an artifact link. Late writes cannot repopulate it. | UNVERIFIED |
| A22 | R-D | FIXED | `acbb790d` Scope purge works after source loss. Scoped purge and stale cursor tests check removal and rejection. | UNVERIFIED |
| A23 | R-D | FIXED | `acbb790d` Retention runs at writes and expiry deadlines. Byte cap, expiry and failed-cleanup rollback share a transaction test. | UNVERIFIED |
| A24 | R-D | FIXED | `acbb790d` First policy write uses the initial revision. Content policy tests exercise initial enable and stale writes. | UNVERIFIED |
| A25 | R-A | FIXED | `35b8c91e` Copy Undo requires the original receipt and complete linked Safe Trash evidence. Restart rejects incomplete or replaced children. | UNVERIFIED |
| A26 | R-A | FIXED | `82f7892a` Replacement uses the validated backup through both legs. Journal tests cover rebound backup, interrupted first leg and both IDs. | UNVERIFIED |
| A27 | R-A | PARTIAL | `93438163` PhaseObserver distinguishes committed namespace from proof. Forced publication failure preserves the claim. Special shell and creation paths need separate device evidence. | UNVERIFIED |
| A28 | R-E | FIXED | `646e5214` Automation finds an older pending review even when a newer manual plan is terminal. | UNVERIFIED |
| A29 | R-A | PARTIAL | `ab7ddecb` Finding proofs cover the subtree. Cleanup tests reject changed descendants and legacy snapshots. Native macOS removal pending. | UNVERIFIED |
| A30 | R-A | FIXED | `ab7ddecb` Cleanup recovery refuses a path without its original identity. Replaced trash and manual-review tests pass. | UNVERIFIED |
| A31 | R-A | FIXED | `ab7ddecb` Admission compares Finding and decision revisions in the writer transaction. Cleanup selection CAS test passes. | UNVERIFIED |
| A32 | R-A | FIXED | `ab7ddecb` Missing Safe Trash publication proof cannot rebind an equal-path replacement after interruption. | UNVERIFIED |
| A33 | R-D | FIXED | `9b5943f6` Destination governs consent. Remote Ollama requires cloud permission even with local access enabled. | UNVERIFIED |
| A34 | R-D | FIXED | `17d7d975` HTTP dispatch and retry revalidate consent. Malformed-response retry after revocation makes no second disclosure. | UNVERIFIED |
| A35 | R-B | FIXED | `9d2fd1dd` Windows live fingerprint compares handle mtime. Same-size edit with unchanged file reference is detected. | UNVERIFIED |
| A36 | R-D | FIXED | `f0e75e76` Settings changes retire advice. Endpoint round-trip regression cannot reactivate completed advice. | UNVERIFIED |
| A37 | R-D | FIXED | `763bece2` Active PDF retains a locator across idle reads until cancellation. Registry test resumes the page after expiry. | UNVERIFIED |
| A38 | R-D | FIXED | `763bece2` Revoked sessions cannot read already registered bytes before cleanup. Cancelled publication test passed. | UNVERIFIED |
| A39 | R-D | FIXED | `763bece2` PDF range transport limits aggregate in-flight buffers. Renderer concurrency tests cover budgeting independently of IPC chunks. | UNVERIFIED |
| A40 | R-E | FIXED | `39ad87e1` and `3fc9cd79` reject stale scope and manual preview replies. Overlapping page tests advance by consumed rows. | UNVERIFIED |
| A41 | R-E | FIXED | `39ad87e1` Durable History wins over older queue copies. Operation log tests cover mixed updates. | UNVERIFIED |
| A42 | R-E | FIXED | `42650e52` Materialization and execution share the operation owner. Cancellation spans both calls and stops at the next owner. | UNVERIFIED |
| A43 | R-E | FIXED | `39ad87e1` and `3fc9cd79` use ordered Set membership. Queue tests cover 100,000 rows and distinct IDs on overlapping pages. | UNVERIFIED |
| A44 | R-E | FIXED | `9f4ae505` Releasing Cut permits retry only with the same generation and original evidence. Clipboard ownership tests reject substitution. | UNVERIFIED |
| A45 | R-A | FIXED | `5d8e1f6c` Restore and recovery retain known volume and file ID pairs. Replacement and changed-target tests reject same-content substitutes. | UNVERIFIED |
| A46 | R-A | PARTIAL | `82f7892a` Runtime receipts carry the actual method. Old ambiguous entries require review. LocalPortable restart on a separate volume is unverified. | UNVERIFIED |
| A47 | R-C | UNVERIFIED | `704415a1` Quick Look uses an exclusive clone from the verified output descriptor. Unsupported clones fail closed. macOS helper substitution test requires hardware. | UNVERIFIED |
| A48 | R-E | FIXED | `d389dc8e` Scheduler saturated-waiter test observes no extra dispatch wake while admission is unchanged. Device CPU remains unmeasured. | UNVERIFIED |
| A49 | R-B | FIXED | `c2b6e1a1` FTS recovery retains independent database sessions and clones. Dropping the last opener leaves surviving recovery usable. | UNVERIFIED |
| A50 | R-E | FIXED | `3031cc69` A forced second-page SQLite failure retains the committed prefix and catalog revision. `42650e52` shows a partial outcome in RulesView. | UNVERIFIED |
| A51 | R-E | FIXED | `646e5214` Startup recovery retains execution ownership when journal mapping is unknown. Organization recovery test passed. | UNVERIFIED |
| A52 | R-E | FIXED | `08a848fa` One-off request cancellation interrupts a server stalled before headers. `17d7d975` keeps policy validation separate. | UNVERIFIED |
| A53 | R-C | FIXED | `5f7487f4` Settings save tests preserve drive roots, UNC shares and native spelling. | UNVERIFIED |
| A54 | R-E | FIXED | `5fd36e43` Shortcut registration and settings writes are serialized. Hotkey and runtime tests cover stale compensation. | UNVERIFIED |
| A55 | R-E | FIXED | `44ec0f6e` Browse selection generation rejects late Select All completion after another selection. | UNVERIFIED |
| A56 | R-E | FIXED | `44ec0f6e` Shift ranges use visible members. Browse tests exclude hidden entries. | UNVERIFIED |
| A57 | R-E | FIXED | `44ec0f6e` Browse owner and listing generation agree across page requests. Stale listings are rejected. | UNVERIFIED |
| A58 | R-B | PARTIAL | `50059f84` Portable coordinator test releases degradation only on confirmed Spotlight recovery. Native restart pending. | UNVERIFIED |
| A59 | R-B | PARTIAL | `50059f84` Subscription receipt precedes Ready. Event startup and handoff checks cover owner state. FSEvents startup pending. | UNVERIFIED |
| A60 | R-B | FIXED | `44c36a0e` USN accumulated close reasons retain the new name without resurrecting deleted files. Combined flag test passed. | UNVERIFIED |
| A61 | R-F | PARTIAL | `6d7e5a48` NSIS retains the original service handle and rechecks stopped state and path. Installer lifecycle tests passed. Live SCM replacement is unverified. | UNVERIFIED |
| A62 | R-F | UNVERIFIED | `e1f74f36` macOS cleanup checks the root, children and leaf descriptors. Native exchanged-tree and symlink tests require Apple Silicon. | UNVERIFIED |
| A63 | R-F | PARTIAL | `e1f74f36` Each extra cleanup failure reports completed, failed and unattempted scopes. Portable failure injection passed. LoginItems and preferences pending. | UNVERIFIED |
| A64 | R-E | FIXED | `75f756ad` AllMatching freezes the original set in one transaction. Query V2 test verifies both tag removals and one revision advance. | UNVERIFIED |
| A65 | R-E | NOT_APPLICABLE | No active two-row Saved View reorder action was found. No new reorder feature or change to other save paths. | — |
| A66 | R-E | FIXED | `42650e52` Early comparison cancellation survives registration. comparison_cancel_before_admission_cannot_be_lost passed. | UNVERIFIED |
| A67 | R-A | UNVERIFIED | `d1274806` bound_tree verifies opened ancestors and children before descent. macOS root, child, leaf and cancellation tests await APFS. | UNVERIFIED |
| A68 | R-A | PARTIAL | `32352d56` Windows source and stage guards block simultaneous writers before retirement. Injected publication failure retains the claim. Separate-device failure and power loss pending. | UNVERIFIED |
| A69 | R-A | FIXED | `ab7ddecb` Batch completion updates aggregate state only. Storage tests guard concurrent Restore decisions and stale retries. | UNVERIFIED |
| A70 | R-A | FIXED | `ab7ddecb` Parent cleanup does not inherit eligibility over a database or sidecar. Directory exclusion regression passed. | UNVERIFIED |
| A71 | R-B | FIXED | `44c36a0e` Service frames use encoded bytes with the existing 1 MiB ceiling. Unicode frame splitting precedes checkpoint. | UNVERIFIED |
| A72 | R-A | FIXED | `bee1a224` Basket freezes target pane and directory. Workflow tests reject a destination change during collection. | UNVERIFIED |
| A73 | R-A | FIXED | `bee1a224` Basket freezes IDs and revisions across pages. Workflow tests reject changed membership and stale queue owners. | UNVERIFIED |
| A74 | R-B | FIXED | `c2b6e1a1` Delayed FTS recovery leaves a live writer flag intact. Restart and successor tests reject the obsolete owner. | UNVERIFIED |
| A75 | R-B | FIXED | `bd3654fa` Dedupe prehash, checkpoint and terminal writes compare owner revision. Cancelled workers cannot overwrite them. | UNVERIFIED |
| A76 | R-D | FIXED | `6ed8cb23` The mixed-low-cid PDF exercises low CID ToUnicode priority over the ASCII shortcut. | UNVERIFIED |
| A77 | R-D | FIXED | `144b591d` Office extraction distinguishes exact part and document limits. Omitted parts still flag truncation. | UNVERIFIED |
| A78 | R-D | FIXED | `144b591d` Index and preview share visibility rules. Tests exclude hidden spreadsheet cells and deleted Word runs. | UNVERIFIED |
| A79 | R-E | FIXED | `08a848fa` Classification cancelled before late admission never reaches the queue. Deferred admission test passed. | UNVERIFIED |
| A80 | R-F | NOT_REPRODUCED | `b934fb12` Retain the withdrawal of the original normal-batch claim. Authentic 35 history and pending-recovery retention pass within this fixture. | UNVERIFIED |
| A81 | R-E | ALIAS | A54 shares the same shortcut registration and settings rollback race and tests. | UNVERIFIED |
| A82 | R-E | FIXED | `db747862` Failed Library scope resolution clears executable selection and spec. Retry must reacquire the scope. | UNVERIFIED |
| A83 | R-E | ALIAS | A50 shares the same committed-prefix error and projection checked by SQLite failure injection and RulesView. | UNVERIFIED |
| A84 | R-E | FIXED | `db747862` Selection summaries and results exclude deselected members. Backend count authority remains intact. | UNVERIFIED |
| A85 | R-C | FIXED | `1b212334` The first managed read checks the indexed SourceUID. Equal-byte replacement acquires no lease. Editing the original remains possible. | UNVERIFIED |
| A86 | R-B | FIXED | `bd3654fa` Missing Dedupe coverage returns unavailable. It cannot appear as a normal empty page. | UNVERIFIED |
| A87 | R-B | ALIAS | A12 covers the same unrecorded subscription gap, registration and stale-worker tests. | UNVERIFIED |
| A88 | R-D | FIXED | `5fc4ef3d` Policy conflict refresh keeps only restrictive edits and requires renewed consent for expansion. Independent content review tests passed. | UNVERIFIED |
| A89 | R-E | FIXED | `9e231206` History and timeline preserve manual review and unresolved outcomes. Tests keep these out of successful and unchanged results. | UNVERIFIED |
| CI-01 | R-G | UNVERIFIED | Original job title unavailable. No exact hosted result assigned. | — |
| CI-02 | R-G | UNVERIFIED | Original job title unavailable. No exact hosted result assigned. | — |
| CI-03 | R-G | UNVERIFIED | Original job title unavailable. No exact hosted result assigned. | — |
| CI-04 | R-G | UNVERIFIED | Original job title unavailable. No exact hosted result assigned. | — |
| CI-05 | R-G | UNVERIFIED | Earlier non-reproduction cannot establish a pass. Original job title unavailable. | — |
| CI-06 | R-G | UNVERIFIED | Keep the original gate ID for hosted qualification. Original job title unavailable. | — |
| QA-01 | R-G | UNVERIFIED | The handoff does not identify the original test. No inferred replacement. | — |
| QA-02 | R-G | PARTIAL | Browser doubles exercise projections. Managed worker, SQLite, HTTP and cancellation tests carry separate evidence. Installed IPC is open. | UNVERIFIED |
| QA-03 | R-G | UNVERIFIED | The handoff does not identify the original test. No inferred replacement. | — |
| QA-04 | R-G | FIXED | `d7c8dac6` scanManager checks actual deferred event order and invocation counts. | — |
| QA-05 | R-G | FIXED | `d7c8dac6` and `232bc359` use a running admission DTO. Verify cancellation of a late job across generations. | — |
| QA-06 | R-G | FIXED | `b934fb12` uses the compressed historical 35 database from `d7c96c14`. Synthetic fixtures remain separate compatibility tests. | — |
| QA-07 | R-G | UNVERIFIED | The handoff does not identify the original test. No inferred replacement. | — |
| QA-08 | R-G | FIXED | `b934fb12` and `d7b5042f` test constraints on the same upgraded and reopened database with committed WAL rows. | — |
| QA-09 | R-G | FIXED | `d7c8dac6` fileLibraryV2 asserts a cursor exists and verifies the next page. | — |
| QA-10 | R-G | FIXED | `2cd136c1` runs the real scan worker and writer contention checks. FTS owner transfer and Copy Undo restart use production APIs. Installed cross-process acceptance is separate. | UNVERIFIED |

## Review rule

The V4.3 renderer and backend authorities remain singular while these paths exist. Compatibility code may translate into the authoritative store or ledger, but it must not introduce a second decision, query, queue, execution, or recovery authority.
