# Legacy Retirement Plan

This is the migration ledger for compatibility paths that still have production callers. A path is not deleted merely because the current V4.3 page no longer uses it directly; its deletion condition must be satisfied and verified in the same change.

| Legacy component | Current callers | Current authority | Reason it still exists | Migration required | Deletion condition | Risk |
| --- | --- | --- | --- | --- | --- | --- |
| Legacy token aliases in `src/styles.css` (`--bg`, `--surface`, `--ink`, `--primary`, radius/easing aliases, and related names) | Automation dialogs, History/Restore surfaces, bootstrap/runtime UI, Timeline, Shell Chrome, Preview rows, and other older components. | `src/styles/tokens.css`, `src/styles.css` `--zc-*` tokens, and shared UI primitives. | The aliases are still used by production components that have not completed the design-token migration. | Migrate every caller to semantic `--zc-*` tokens and shared primitives; verify light/dark, high-contrast, and reduced-motion states. | A repository-wide production/reference search finds no alias usage except an explicit migration note, and visual regression coverage passes at supported densities and window sizes. | Removing aliases before callers migrate can produce silent color, radius, shadow, or motion regressions across older surfaces. |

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

## Review rule

The V4.3 renderer and backend authorities remain singular while these paths exist. Compatibility code may translate into the authoritative store or ledger, but it must not introduce a second decision, query, queue, execution, or recovery authority.
