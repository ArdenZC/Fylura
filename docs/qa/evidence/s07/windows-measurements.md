# Windows resource and FTS observations

Windows x64 10.0.26300, Rust 1.97.1 MSVC, optimized binaries using the repository performance features. D is dba14075 (the only change from 83171c29 is the benchmark borrow). S06 and S07 are the original befc893d and 7881e8d9 candidates. These measurements precede the new feature fixes. Concurrent builds and file cache state were uncontrolled.

## Workspace Foundation

[Samples](windows-resource-comparison.csv) include three independent five-epoch runs per version using calibrateWorkspaceResourceTrend.mjs, then the settled and disposed samples from the four 20-epoch runResourceDiagnostics workloads. The two collections were run separately. All nine local hard-gate runs passed. CI job 152629738833 remains a failure with 8294400, 8351744, 8433664, 9027584 and 9129984 private bytes, 187 handles and cleared registries.

| Version | Browse private delta | Combined private delta | Combined default heap allocated delta | Combined default heap committed delta |
| --- | ---: | ---: | ---: | ---: |
| D | 1818624 | 1458176 | 2773 | 1699840 |
| S06 | 442368 | 1028096 | 1901 | 3702784 |
| S07 | 2162688 | 2396160 | 1248 | 3923968 |

Deltas in bytes compare settled epochs 1 and 20. Fixed preview sessions grew by at most 4096 private bytes. Thumbnail sessions were flat with 128 cached entries. All four workloads had zero tracked owners and browse references after disposal. Combined growth on S07 was largest, while its default heap live allocation delta was smallest. The pattern is consistent with retained allocator capacity. HeapSummary covers only the default process heap and cannot rule out untracked leaks. S06 added the comparison command path. S07 changed text preview capabilities and content/settings logic. The fixed workloads do not run a comparison or full-text query. No causal S07 attribution follows.

## Paired FTS probe

[All 20 pairs](windows-fts-pairs.csv) on D using fts_optimize_paired_diagnostics, SQLite 3.54.1 and 100000 rows. The screenshot query returned 100 matches and 50 rows. Both snapshots had 17 segments. Optimize took 34 ms. Median fresh-connection search changed from 1.31650 to 1.33615 ms, slower in 12 pairs. Reused-connection median changed from 0.82895 to 0.83085 ms, slower in 14 pairs. No repeatable improvement was demonstrated. The one-shot CI performance contract remains unchanged.
