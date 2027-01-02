import type { ManagedScanStartDto } from "../src/api/tauriApi";

export function managedStart(
  status: "running" | "completed" | "requires_reconciliation",
  rootPath = "F:/hardening"
): ManagedScanStartDto {
  const terminal = status !== "running";
  const run = {
    id: "background-job-1",
    scanRootId: "background-root-1",
    rootPath,
    generation: 1,
    parentSessionId: "background-session-1",
    status,
    phase: terminal ? "completed" : "discovering",
    scannedFiles: terminal ? 2 : 0,
    scannedDirectories: terminal ? 1 : 0,
    processedBytes: terminal ? 2 : 0,
    warningsCount: 0,
    errorsCount: 0,
    metadataErrorCount: 0,
    coverageErrorCount: 0,
    coverageComplete: terminal,
    staleReconciliationAllowed: false,
    cancelRequested: false,
    revision: terminal ? 4 : 1,
    watcherRevisionAtStart: 0,
    sessionRevision: terminal ? 4 : 1,
    startedAt: 1,
    finishedAt: terminal ? 2 : null,
    lastCheckpointAt: 1,
    errorCode: null,
    errorMessage: null,
    resultJson: null,
    createdAt: 1,
    updatedAt: 1
  };
  return {
    session: {
      id: "background-session-1",
      requestKey: "background-request-1",
      canonicalRequestHash: "hash",
      status,
      phase: terminal ? "completed" : "running",
      cancelRequested: false,
      requestedRootCount: 1,
      effectiveRootCount: 1,
      completedRootCount: terminal ? 1 : 0,
      failedRootCount: 0,
      cancelledRootCount: 0,
      coveredRootCount: 0,
      unstartedRootCount: terminal ? 0 : 1,
      dedupeRequested: true,
      dedupeDispatchState: terminal ? "pending" : "not_requested",
      dedupeAttemptCount: 0,
      dedupeJobId: null,
      dedupeLastError: null,
      scannedFiles: run.scannedFiles,
      scannedDirectories: run.scannedDirectories,
      warningsCount: 0,
      errorsCount: 0,
      revision: terminal ? 4 : 1,
      startedAt: 1,
      finishedAt: terminal ? 2 : null,
      lastCheckpointAt: 1,
      errorCode: null,
      errorMessage: null,
      resultJson: null,
      createdAt: 1,
      updatedAt: 1,
      roots: [{
        sessionId: "background-session-1",
        requestedIndex: 0,
        requestedPath: rootPath,
        normalizedRequestedPath: rootPath,
        resolution: "effective",
        effectiveRootId: "background-root-1",
        effectivePath: rootPath,
        effectiveIndex: 0,
        runId: "background-job-1",
        status,
        reason: null,
        createdAt: 1,
        updatedAt: 1
      }]
    },
    runs: [run]
  };
}
