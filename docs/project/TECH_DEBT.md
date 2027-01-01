# Zen Canvas Technical Debt Register

Technical debt is tracked by exit condition, not by age, aesthetics or filename. A debt item may remain intentionally if removing it would increase product risk.

Statuses: `open`, `planned`, `blocked`, `retiring`, `closed`.

| ID | Area | Status | Debt / reason | Exit condition |
| --- | --- | --- | --- | --- |
| TD-001 | File Library | retiring | Phase 2 removed all 16 importing files’ dependencies on `useFileLibraryStore`. Query V2, selection, scan, worker and operation projections own the migrated paths. | Mounted, navigation, paging and browser tests passed locally. Keep retiring until all applicable phase 2 gates pass. |
| TD-002 | Runtime | closed | Phase 5 separates settings, rules, watcher integration and window-owned listener cleanup. AppRuntimeProviders composes the controllers. | The mounted StrictMode startup regression covers fresh and upgraded settings, single reads and zero Managed Scan admission. Aborted and late listener registration have separate regressions. |
| TD-003 | Watcher | retiring | R05 removed the renderer adapter, path mutation commands and both mode switches. Both targets use the same Rust listener. | Confirm installed Windows and Apple Silicon event delivery, remount, sleep and retry behavior. The former adapter needed the same native listener and could not recover a failed listener. |
| TD-004 | Operations | closed | Removed the unused renderer preview constructor and store method in R01 | No production callers. The callback regression uses an authoritative result with a partial page. Architecture tests guard both removals. |
| TD-005 | Organize/Operations | closed | Phase 2 removed the sole queue → `useOrganizeDecisionStore` write and its dead decision model. | Met in source. Plan revisions own persisted edits. Preview overrides stay with the current intent. Rename, rejection, refreshed intent and execution tests pass. |
| TD-006 | Managed AI | closed | Phase 2 removed `legacy_queue.rs`. Classification and plan analysis use the repository enqueue operation. Worker cancellation and recovery use the same durable jobs. | Met for adapter retirement. Existing-row reopen, disabled membership, restart, cancellation, stale claim, migration and unrelated-job tests pass. Real ACL and provider acceptance remain separate N10 checks. |
| TD-007 | Design system | retiring | Phase 5 removed the legacy token definitions and all 67 caller references. Browser checks cover both themes, narrow layouts, forced colors and reduced motion. | Complete supported native window, contrast and density checks before closing. |
| TD-008 | Rust modules | open | R11 isolates installation and pre-52 upgrades. Phase 4 separates MFT resolution, destination evidence, organization dry-run, Safe Trash identity, bounded content reads and PDF structure. 85 production-bearing Rust files exceed 800 physical lines, 45 exceed 1,500 and 22 exceed 3,000. Scanner, Watcher and transfer orchestration still need work. | Module boundaries are documented and extracted around stable responsibilities without changing durable authority or measurable behavior |
| TD-009 | Windows platform | open | Search and analysis share no-recall observation. Reveal and Clipboard share the Shell spelling adapter. Service stop cancels registered IPC and drains outstanding leases. Installed SCM, COM, installer ACL and cross-account recovery remain unverified. | A reviewed platform-boundary refactor preserves existing handle-bound safety and all Windows mutation/recovery tests |
| TD-010 | Tauri contracts | open | Phase 5 shares transfer types and frame checks. The native command list, capability grants and permission matrix still require coordinated edits. | A reviewed generation or validation mechanism removes duplication while preserving separate main and Search Window permissions. |
| TD-011 | Branch governance | closed | historical/squash-integrated remote branches can appear ahead after logical work is already on master | Known candidates received ancestor/content-equivalence review and were deleted under the workflow closeout rule; future candidates follow the same rule |
| TD-012 | Build assets | open | W5-02 now provides exact supported-platform package evidence, so packaging itself no longer blocks evaluation; legacy/one-off brand or installer assets may still be obsolete, but deletion could affect real consumers | Exact supported-platform packaging remains green **and** repository search/caller-equivalence proves each candidate asset has no required consumer before deletion |
| TD-013 | Evidence ownership | closed | completion evidence was duplicated across V4.3 execution, macOS QA and historical closeouts | G1B established the current evidence index and marked historical records as evidence-only without deleting them |
| TD-014 | macOS Safe Trash | closed | Schema-34 cleanup identity encoding required a compatibility field for macOS source/Claim physical identity; Schema 35 now stores explicit source volume with raw source/Trash/Claim file IDs and keeps ambiguous historical evidence fail closed | Closed by PR #176 at `master@d7c96c1481caf5105ce82702ca95c2998d83b6cf`: the separately authorized migration normalized only provable historical identity, preserved untagged/mixed/conflicting rows without trust promotion, retired the runtime tagged adapter, preserved Restore/non-macOS semantics, and passed exact-head migration, rollback, recovery, macOS native/race and Windows coverage |
| TD-015 | File Library compatibility retirement | retiring | Phase 2 removed Vault exports and the old list, model, layout and compatibility callers. Nine modules moved to File Library or Cleanup ownership. | Browser checks for Library and Browse passed locally. Independent post-W2 review and verification on the actual merged base remain due. Keep the live Duplicate Copy Review preview until a verified replacement exists. |

The [Schema 53 candidate](DECISIONS/0021-schema-53-baseline.md) leaves TD-001, TD-008 and TD-015 open for their stated exit checks. Retain the only historical migration chain and candidate signature reader until the Owner accounts for earlier databases. Keep active SourceUID, RootEpoch, rule, AI and restore history. The [phase 3 handoff](../remediation/LEGACY_RETIREMENT_PLAN.md#pre-release-phase-3) records the remaining write cost, reverse-order tie sorts, native recovery and volume-scale work under the original findings.

The [phase 4 candidate](../remediation/LEGACY_RETIREMENT_PLAN.md#pre-release-phase-4) keeps TD-001 and TD-015 retiring. TD-008 and TD-009 remain open. Sparse search latency, the write cost of faster bulk ingestion, one service operation at a time and conservative retention of unproved stale directories are measurable trade-offs. Preserve the existing release tracker for native checks.

The [phase 5 candidate](../remediation/LEGACY_RETIREMENT_PLAN.md#pre-release-phase-5) closes the runtime ownership split only. TD-001 and TD-015 await real merged-base verification and independent retirement review. Duplicate Copy Review still needs its existing preview. TD-003, TD-008 and TD-009 retain their native and backend exit criteria. Defer large mock and tooling cleanup to phase 6 under TD-012.

## W5 package-evidence reclassification

W5-02 produced fresh exact-tree Windows NSIS and Apple-Silicon DMG package evidence for the accepted release-hardening tree. That satisfies the specific packaging prerequisite that kept TD-012 `blocked` during W5-01.

TD-012 is therefore now `open`, not `blocked`. It is **not closed** and no asset is authorized for deletion merely because packaging passed. The second half of its exit condition — exact consumer/equivalence proof for each deletion candidate — still applies. TD-012 does not preempt the active W5 release sequence.

## Phase 6 and 7 follow-up

The [integrated handoff](../remediation/LEGACY_RETIREMENT_PLAN.md#pre-release-phases-6-and-7) keeps TD-001 and TD-015 pending review of real merged bases. TD-003, TD-008 and TD-009 retain their exit conditions. Shared receipt and claim logic reduces identity reconstruction, but adds verification and journal work. Existing records without adequate proof still require manual review. A durable method field would need a separate schema decision. TD-012 remains open. Browser doubles cannot establish native cancellation, credentials, service ownership or safe removal. Preserve the five symlink failures and use [#487](https://github.com/ArdenZC/Fylura/issues/487) for device evidence.

## Pre-release phase 2 evidence

See the [phase 2 handoff](../remediation/LEGACY_RETIREMENT_PLAN.md#pre-release-phase-2) for caller counts, scope and checks. The following W2 and W3 entries describe their original decisions.

After #662, integration includes Q-1/Q-2. TD-001 and TD-015 remain retiring pending all applicable gates and independent retirement review. Historical settings still deserialize the old learning preference without activating it.

## W2-12 debt audit

W2-12 explicitly reviewed TD-015 against its exit condition and **keeps it open**. This is not a W2 release blocker: the canonical application File Library route mounts `FileLibraryWorkspace`, and W2-03 through W2-11 proved the replacement experience and authorities. The debt concerns safe deletion of remaining compatibility modules, not whether File Library 2.0 is the active product route.

No unrelated debt item is closed merely because W2 closes. `RECENT_AUTHORITY_MISSING` remains a reviewer-authorized product defer rather than a technical-debt entry because no concrete legacy implementation is being carried solely to support it.

## W3 activation debt rule

W3 Preview Platform starts while TD-015 remains **open**.

At W3 activation, Library Mode still reached the Vault `FileLibraryPreviewDialog`/Inspector compatibility path, and the Inspector may use the existing macOS Quick Look thumbnail compatibility flow. W3 is authorized to replace these **preview-specific callers** with the shared W1/W3 Preview Core + Zen Host path when the owning W3 Track proves focused behavioral/real-browser equivalence.

That narrow retirement does **not** close TD-015 by itself. TD-015 closes only when its broader exit condition is satisfied for every remaining File Library/Vault compatibility caller.

W3 must also keep the following distinctions clear:

- TD-004 covered Operation Preview only. W3 content Quick Preview has a separate lifecycle.
- existing macOS Quick Look thumbnail compatibility may remain where it still truthfully serves Thumbnail/Inspector behavior until the owning replacement proves equivalence;
- W3 feature PRs must not bundle unrelated Vault/debt cleanup for cosmetic reasons;
- W3 activation creates no new debt item merely for the intentionally empty W1 Provider Registry, Metadata-only TypeScript representation wire or capability clamp: those are explicit first-class W3-01 implementation scope, not abandoned compatibility debt.

If W3 implementation intentionally introduces a temporary compatibility bridge beyond the approved W3-01/host migration seams, it must receive its own exit condition here before merge.

## Existing detailed retirement ledger

`docs/remediation/LEGACY_RETIREMENT_PLAN.md` remains the detailed source for legacy paths that already have caller, authority, migration and deletion-condition analysis. This register indexes those items at project level; it does not weaken their existing exit conditions.

## Debt acceptance rule

A debt item is not a bug merely because it exists. Removal is approved only when:

1. the current authority is understood;
2. current callers are enumerated;
3. the replacement path exists;
4. deletion conditions are testable;
5. regression and platform gates match the risk.

Do not bundle unrelated debt retirements into a feature PR for cosmetic cleanliness.
