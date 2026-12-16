# Q01 · 2026-12-16

[Draft #647](https://github.com/ArdenZC/Fylura/pull/647) · [Native QA #487](https://github.com/ArdenZC/Fylura/issues/487) · FEATURE_SCOPE_FREEZE=YES · RELEASE=NO_GO

## Evidence by build

- **383ad559** — [Windows NSIS](windows-nsis.json), [23 installed screenshots and 24 browser mocks](screens.csv). Use windows/home.jpg, list.jpg, grid.jpg, dual.jpg, triple.jpg, four-wide.jpg, four-compact.jpg, preview.jpg, tasks.jpg, history.jpg and restore-*.jpg for the installed Chinese UI. paste-stale.jpg and move-refresh.jpg document the pre-fix refresh problem. Browser images cover comparison, sync review, conflict, narrow layouts, dark mode, Chinese and supplementary views. [Browser checks](browser/checks.json) cover the scripted flow only. The additional images do not certify the actions shown. Native dark, multiple DPI, full-text results, duplicate review, denial, loading and error coverage remain incomplete.
- **09e29498** — [installed replacement](windows-repair.json), [647-row Windows matrix](windows-native-test-matrix.csv). Historical columns preserve the [previous attachment](https://github.com/user-attachments/files/36073170/windows-native-test-matrix.csv). Only current observations count. E06, E07, F28 and N-W2-REFRESH-002 changed from FAIL to PASS on synthetic NTFS files. Copy and Move refreshed the child without Ctrl+L or manual reload. History restored the moved file with its original hash. The footer names the browse root while the tab shows the child. Ctrl+A covered a fully loaded two-row folder only. Explorer, partial lists, service isolation, credentials, removal and hardware interruptions remain open.
- **2e0d477e** — [unsigned NSIS build](windows-build.json) and [Apple Silicon instructions](macos.json). This build suppresses a duplicate destination invalidation detected by the cross-pane workflow test. Frontend verification passed with Git LF bytes for line-sensitive benchmark fixtures. Default CRLF caused five suites to fail at collection. Neither this installer nor macOS has installed acceptance.

## Optimized Windows probes

[Content](content-summary.csv) · [pages](content.csv) · [context](content-context.json) · [earlier failed probe](content-pre-fix.csv). At 100k with all matches invalid, 99,988 frequent matches completed in 14 slices over 69.657 s with no results. The original [30 s deadline](../s07/windows-content-traversal.csv) stopped at 25,306. Boundary/path checks took 32.61 s, SQL 10.79 s, policy 1.76 s and read/hash 2.13 s. The valid case returned its first page in 288 ms and used 999 extra lookahead checks over 1,000 pages. Counters stay in QA. One opaque continuation per database expires after 30 seconds of inactivity. A new query can supersede it. Transient read failures do not trigger deletion.

[Cold restart](sync.json) and [rename](rename.csv) used the 383ad559 release test executable. Seven abrupt child exits covered plan, directory, copy, trash, recorded baseline, changed target and interrupted writes. Parent database handles were dropped. Changed identities and ACL denial were tested separately. Installed GUI termination, physical disconnection and a complete post-crash search/Restore sequence still need qualification.

10,000 real entries, 20 batches each way. Execution 168.302 s including 102.101 s filesystem/identity, 35.368 s preview and 6.067 s journal. Restore 117.092 s including 86.135 s filesystem/identity and 26.757 s journal. Pool waits overlap journal. Identity and repeated metadata costs are not separately isolated. No safety checks removed. Concurrent load prevents attributing timing differences to a code optimization.

[Copy probes](copy.json) · [process samples](copy-cpu.csv). Pre-commit optimized diagnostic only. Median seconds over three rounds, interval in MiB.

| File | Off | 16 | 64 | 128 |
|---|---:|---:|---:|---:|
| 256 MiB | 0.232 | 0.330 | 0.288 | 0.273 |
| 1 GiB | 0.833 | 1.316 | 1.136 | 1.113 |
| 4 GiB | 3.900 | 6.403 | 4.624 | 6.066 |

Keep 64 MiB. 128 MiB did not consistently improve throughput. The 4 GiB off run included a 14.43 s outlier. After two interruptions each probe compared 136 MiB per file and trusted only 128 MiB. The 4 GiB case wrote 3,968 MiB in 16.36 s including final checks. Phase timers overlap. Checkpoint counts are derived. Process samples include concurrent tests and cannot isolate individual intervals.
