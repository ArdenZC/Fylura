import { describe, expect, it } from "vitest";
import { globalIndexStatusText, globalIndexStatusTranslationKey } from "../src/utils/globalIndexStatus";

const t = (key: string) => key;

describe("Global Index status presentation", () => {
  it.each([
    ["indexing", "globalIndexStatusIndexing"],
    ["building", "globalIndexStatusIndexing"],
    ["partially_searchable", "globalIndexStatusPartiallySearchable"],
    ["ready", "globalIndexStatusReady"],
    ["paused", "globalIndexStatusPaused"],
    ["busy", "globalIndexStatusBusy"],
    ["database_busy", "globalIndexStatusDatabaseBusy"],
    ["service_busy", "globalIndexStatusServiceBusy"],
    ["offline", "globalIndexStatusUnavailable"],
    ["unavailable", "globalIndexStatusUnavailable"],
    ["error", "globalIndexStatusError"],
    ["rebuild_required", "globalIndexStatusRebuildRequired"],
    ["recovery_required", "globalIndexStatusRebuildRequired"],
    ["authorization_required", "globalIndexStatusAuthorizationRequired"],
    ["watcher_unavailable", "globalIndexStatusWatcherUnavailable"],
    ["unknown_future_status", "globalIndexStatusUnknown"],
  ])("uses one label for status %s", (status, key) => {
    expect(globalIndexStatusTranslationKey(status)).toBe(key);
    expect(globalIndexStatusText(status, t)).toBe(key);
  });
});
