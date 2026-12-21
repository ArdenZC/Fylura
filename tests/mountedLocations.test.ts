// @vitest-environment happy-dom
import { afterEach, expect, it, vi } from "vitest";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { currentAvailableVolumeBytes, MountedLocationProjection, mountedLocations, networkAvailabilityFromBrowseError } from "../src/views/fileLibrary/navigation/mountedLocations";
import { MountedVolumeList } from "../src/views/fileLibrary/navigation/MountedVolumeList";
import type { KnownLocation } from "../src/api/fileManagementApi";
import { fileManagementApi } from "../src/api/fileManagementApi";
import { makeTranslator } from "../src/i18n";
import { browsePlaceStatusLabel, projectKnownLocations, projectMountedNetworkStatuses, useBrowsePlaces } from "../src/views/fileLibrary/browse/useBrowsePlaces";
import { mostSpecificFileLibraryRoot } from "../src/views/fileLibrary/pathSemantics";
const usb: KnownLocation = { id: "usb", kind: "volume", path: "E:/", displayName: "USB", available: true };
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });
it("hands successful entry discovery to the first pane only and keeps refresh live", async () => {
  vi.useFakeTimers();
  const load = vi.fn().mockResolvedValueOnce([usb]).mockResolvedValue([]);
  const projection = new MountedLocationProjection(load);
  await projection.prepareEntry();
  const stop = projection.subscribe(vi.fn());
  expect(load).toHaveBeenCalledTimes(1);
  expect(projection.getSnapshot().locations).toEqual([usb]);
  window.dispatchEvent(new Event("focus"));
  expect(load).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(0);
  await projection.refresh(true);
  expect(load).toHaveBeenCalledTimes(3);
  stop();
  const close = projection.subscribe(vi.fn());
  expect(load).toHaveBeenCalledTimes(4);
  close();
});

it("consumes the entry handoff even when the pane subscribes before discovery finishes", async () => {
  const load = vi.fn().mockResolvedValue([usb]);
  const projection = new MountedLocationProjection(load);
  const pending = projection.prepareEntry();
  const stop = projection.subscribe(vi.fn());
  await pending;
  expect(load).toHaveBeenCalledTimes(1);
  stop();
  const close = projection.subscribe(vi.fn());
  expect(load).toHaveBeenCalledTimes(2);
  close();
});

it.each(["expired", "failed"])("refreshes on subscription after %s entry discovery", async reason => {
  vi.useFakeTimers();
  const load = vi.fn().mockResolvedValue([usb]);
  if (reason === "failed") load.mockRejectedValueOnce(Error("offline"));
  const projection = new MountedLocationProjection(load);
  await projection.prepareEntry();
  if (reason === "expired") await vi.advanceTimersByTimeAsync(300);
  const stop = projection.subscribe(vi.fn());
  expect(load).toHaveBeenCalledTimes(2);
  await vi.advanceTimersByTimeAsync(0);
  expect(projection.getSnapshot().failed).toBe(false);
  stop();
});

it("shares one foreground discovery request across panes and stops polling after the last pane closes", async () => {
  vi.useFakeTimers();
  const load = vi.fn().mockResolvedValue([usb, { ...usb, id: "home", kind: "folder" }]);
  const projection = new MountedLocationProjection(load);
  const stopA = projection.subscribe(vi.fn());
  const stopB = projection.subscribe(vi.fn());
  await projection.refresh();
  expect(load).toHaveBeenCalledTimes(1);
  expect(projection.getSnapshot().locations).toEqual([usb]);
  expect(projection.getSnapshot().folders).toEqual([{ ...usb, id: "home", kind: "folder" }]);
  await vi.advanceTimersByTimeAsync(5000);
  expect(load).toHaveBeenCalledTimes(2);
  stopA(); stopB();
  await vi.advanceTimersByTimeAsync(10000);
  window.dispatchEvent(new Event("focus"));
  expect(load).toHaveBeenCalledTimes(2);
});
it("retries failed automatic discovery and clears the stale failure when a device returns", async () => {
  vi.useFakeTimers();
  const load = vi.fn().mockRejectedValueOnce(Error("temporary discovery failure")).mockResolvedValueOnce([usb]);
  const projection = new MountedLocationProjection(load);
  const stop = projection.subscribe(vi.fn());
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(1);
  expect(projection.getSnapshot().failed).toBe(true);
  await vi.advanceTimersByTimeAsync(5000);
  expect(load).toHaveBeenCalledTimes(2);
  expect(projection.getSnapshot()).toMatchObject({ failed: false, locations: [usb] });
  stop();
});
it("reflects unplug/replug and marks stale discovery unavailable on failure", async () => {
  const load = vi.fn().mockResolvedValueOnce([usb]).mockResolvedValueOnce([])
    .mockResolvedValueOnce([{ ...usb, displayName: "Replacement device" }]).mockRejectedValueOnce(Error("device unavailable"));
  const projection = new MountedLocationProjection(load);
  await projection.refresh();
  await projection.refresh(); expect(projection.getSnapshot().locations).toEqual([{ ...usb, available: false }]);
  await projection.refresh(); expect(projection.getSnapshot().locations[0].displayName).toBe("Replacement device");
  await projection.refresh();
  expect(projection.getSnapshot().failed).toBe(true);
  expect(projection.getSnapshot().locations[0].available).toBe(false);
});
it("clears stale capacity on disconnect or failed discovery, refreshes on reconnect, and preserves zero", async () => {
  const local: KnownLocation = { ...usb, volume: { identity: "local-1", kind: "local", readOnly: false, availableBytes: 0, totalBytes: 100, canEject: false, availability: "available" } };
  const nas: KnownLocation = {
    id: "nas", kind: "volume", path: "\\\\nas.example\\share", displayName: "NAS", available: true,
    volume: { identity: null, kind: "network", readOnly: null, availableBytes: 40, totalBytes: 100, canEject: false, availability: "available" }
  };
  const reconnectedNas: KnownLocation = { ...nas, volume: { ...nas.volume!, availableBytes: 64, totalBytes: 100 } };
  const projection = new MountedLocationProjection(vi.fn()
    .mockResolvedValueOnce([local, nas])
    .mockResolvedValueOnce([])
    .mockResolvedValueOnce([local, reconnectedNas])
    .mockRejectedValueOnce(Error("discovery unavailable")));

  await projection.refresh();
  expect(currentAvailableVolumeBytes(projection.getSnapshot().locations[0])).toBe(0);
  expect(currentAvailableVolumeBytes(projection.getSnapshot().locations[1])).toBe(40);

  await projection.refresh();
  expect(projection.getSnapshot().locations).toEqual([
    { ...local, available: false, volume: { ...local.volume!, availableBytes: null, totalBytes: null, availability: "offline" } },
    { ...nas, available: false, volume: { ...nas.volume!, availableBytes: null, totalBytes: null, availability: "offline" } }
  ]);
  expect(projection.getSnapshot().locations.map(currentAvailableVolumeBytes)).toEqual([null, null]);

  await projection.refresh();
  expect(currentAvailableVolumeBytes(projection.getSnapshot().locations[0])).toBe(0);
  expect(currentAvailableVolumeBytes(projection.getSnapshot().locations[1])).toBe(64);

  await projection.refresh();
  expect(projection.getSnapshot().failed).toBe(true);
  expect(projection.getSnapshot().locations.map(currentAvailableVolumeBytes)).toEqual([null, null]);
  expect(projection.getSnapshot().locations.every((location) => !location.available)).toBe(true);
  expect(projection.getSnapshot().locations[0]).toMatchObject({ volume: { availableBytes: null, totalBytes: null, availability: "unknown" } });
  expect(projection.getSnapshot().locations[1]?.volume?.availability).toBe("unknown");
  projection.recordNetworkBrowse(nas.id, nas.path, "permission_required");
  expect(projection.getSnapshot().locations[1]).toMatchObject({ available: false, volume: { availableBytes: null, totalBytes: null, availability: "permission_required" } });
  expect(currentAvailableVolumeBytes(projection.getSnapshot().locations[1])).toBeNull();
});
it("does not fall back to a parent volume when a more-specific mount has unknown capacity", () => {
  const parent: KnownLocation = { ...usb, path: "F:/", volume: { identity: "parent", kind: "local", readOnly: false, availableBytes: 80, totalBytes: 100, canEject: false, availability: "available" } };
  const disconnectedMount: KnownLocation = { ...usb, id: "nested", path: "F:/AuditRoot/Level one", available: false,
    volume: { identity: "nested", kind: "local", readOnly: false, availableBytes: 12, totalBytes: 20, canEject: false, availability: "offline" } };
  const current = mostSpecificFileLibraryRoot("F:/AuditRoot/Level one/Level two", [parent, disconnectedMount], "windows");
  expect(current).toBe(disconnectedMount);
  expect(currentAvailableVolumeBytes(current)).toBeNull();
});
it("binds eject to the displayed volume identity and preserves a system veto without retrying", async () => {
  const device: KnownLocation = { ...usb, volume: { identity: "original-volume", kind: "removable", readOnly: false, availableBytes: 100, totalBytes: 200, canEject: true } };
  const load = vi.fn().mockResolvedValue([device]);
  const eject = vi.spyOn(fileManagementApi, "ejectVolume").mockRejectedValue(Error("storage_eject_busy"));
  const projection = new MountedLocationProjection(load);
  await projection.refresh();
  await projection.eject(device);
  expect(eject).toHaveBeenCalledExactlyOnceWith({ locationId: device.id, identity: "original-volume" });
  expect(projection.getSnapshot().ejectError).toContain("storage_eject_busy");
  expect(projection.getSnapshot().locations[0].available).toBe(true);
  expect(projection.getSnapshot().ejectingId).toBeNull();
});
it("coalesces removal and refresh so an older poll cannot republish an ejected device", async () => {
  const device: KnownLocation = { ...usb, volume: { identity: "original-volume", kind: "removable", readOnly: false, availableBytes: 100, totalBytes: 200, canEject: true } };
  let finish!: (locations: KnownLocation[]) => void;
  const load = vi.fn().mockImplementationOnce(() => new Promise<KnownLocation[]>((resolve) => { finish = resolve; })).mockResolvedValue([]);
  const eject = vi.spyOn(fileManagementApi, "ejectVolume").mockResolvedValue(undefined);
  const projection = new MountedLocationProjection(load);
  const polling = projection.refresh();
  const removal = projection.eject(device);
  const shared = projection.refresh();
  finish([device]);
  await polling; await shared; await removal;
  expect(eject).toHaveBeenCalledTimes(1);
  expect(load).toHaveBeenCalledTimes(2);
  expect(projection.getSnapshot().locations[0].available).toBe(false);
});

it("retains mounted cloud folders and their permission state without requesting accounts or content", async () => {
  const cloud: KnownLocation = { id: "cloud:one", kind: "cloud_provider", path: "C:/Users/test/OneDrive", displayName: "OneDrive", available: false,
    volume: { identity: null, kind: "cloud_provider", readOnly: null, availableBytes: null, totalBytes: null, canEject: false, availability: "permission_required" } };
  const load = vi.fn().mockResolvedValueOnce([cloud]).mockResolvedValueOnce([{ ...cloud, available: true, volume: { ...cloud.volume!, availability: "available" } }]);
  const projection = new MountedLocationProjection(load);
  await projection.refresh();
  expect(projection.getSnapshot().locations).toEqual([cloud]);
  await projection.refresh();
  expect(projection.getSnapshot().locations[0]).toMatchObject({ id: cloud.id, available: true, volume: { canEject: false, availability: "available" } });
});

it("shows connected unlettered SMB shares and preserves disconnect/reconnect feedback", async () => {
  const smb: KnownLocation = {
    id: "volume:\\\\nas.example\\documents",
    kind: "volume",
    path: "\\\\nas.example\\documents",
    displayName: "\\\\nas.example\\documents",
    available: false,
    volume: { identity: null, kind: "network", readOnly: null, availableBytes: null, totalBytes: null, canEject: false, availability: "connected_unverified" }
  };
  const load = vi.fn().mockResolvedValueOnce([smb]).mockResolvedValueOnce([]).mockResolvedValueOnce([smb]);
  const projection = new MountedLocationProjection(load);
  await projection.refresh();
  expect(projection.getSnapshot().locations).toEqual([smb]);
  await projection.refresh();
  expect(projection.getSnapshot().locations[0]).toMatchObject({ path: smb.path, available: false, volume: { availability: "offline" } });
  await projection.refresh();
  expect(projection.getSnapshot().locations[0]).toMatchObject({ path: smb.path, available: false, volume: { kind: "network", canEject: false, availability: "connected_unverified" } });
  expect(load).toHaveBeenCalledTimes(3);
});

it("does not apply network Browse reports to a local mounted volume", async () => {
  const local: KnownLocation = {
    id: "volume:C:",
    kind: "volume",
    path: "C:/",
    displayName: "System drive",
    available: true,
    volume: { identity: "local-volume", kind: "local", readOnly: false, availableBytes: 10, totalBytes: 20, canEject: false, availability: "available" }
  };
  const projection = new MountedLocationProjection(vi.fn().mockResolvedValue([local]));
  await projection.refresh();

  projection.recordNetworkBrowse(local.id, local.path, "offline", "local-browse-session");
  projection.recordNetworkBrowseSessionResult("local-browse-session", "offline");
  expect(projection.getSnapshot().locations).toEqual([local]);
});

it("verifies SMB only after an explicit Browse enumeration and resets stale failures for a manual retry", async () => {
  const smb: KnownLocation = {
    id: "volume:\\\\nas.example\\documents",
    kind: "volume",
    path: "\\\\nas.example\\documents",
    displayName: "\\\\nas.example\\documents",
    available: false,
    volume: { identity: null, kind: "network", readOnly: null, availableBytes: null, totalBytes: null, canEject: false, availability: "connected_unverified" }
  };
  const load = vi.fn().mockResolvedValue([smb]);
  const projection = new MountedLocationProjection(load);
  await projection.refresh();
  projection.recordNetworkBrowse(smb.id, smb.path, "connected_unverified", "session-offline");
  projection.recordNetworkBrowseSessionResult("session-offline", "offline");
  expect(projection.getSnapshot().locations[0]).toMatchObject({ available: false, volume: { availability: "offline" } });

  // Passive discovery does not test the remote path and keeps the explicit
  // last-open failure until the user requests a refresh/retry.
  await projection.refresh();
  expect(projection.getSnapshot().locations[0]).toMatchObject({ available: false, volume: { availability: "offline" } });

  await projection.refresh(true);
  expect(projection.getSnapshot().locations[0]).toMatchObject({ available: false, volume: { availability: "connected_unverified" } });
  projection.recordNetworkBrowseSessionResult("session-offline", "permission_required");
  expect(projection.getSnapshot().locations[0]).toMatchObject({ available: false, volume: { availability: "connected_unverified" } });
  projection.recordNetworkBrowse(smb.id, smb.path, "connected_unverified", "session-reconnected");
  projection.recordNetworkBrowseSessionResult("session-reconnected", "available");
  expect(projection.getSnapshot().locations[0]).toMatchObject({ available: true, volume: { availability: "available" } });
});

it("starts active place lists in the loading state without a separate idle render", () => {
  function Places({ enabled }: { enabled: boolean }) {
    return useBrowsePlaces({ enabled, openPath: async () => false, t: makeTranslator("en") }).state;
  }
  expect(renderToString(createElement(Places, { enabled: true }))).toBe("loading");
  expect(renderToString(createElement(Places, { enabled: false }))).toBe("idle");
});

it("shows system folders without waiting on saved places and clears them on discovery failure", async () => {
  const folder: KnownLocation = { id: "home", displayName: "Home", kind: "folder", path: "C:/home", available: true };
  const locations = vi.spyOn(fileManagementApi, "fileLibraryKnownLocations").mockResolvedValue([folder, usb]);
  const saved = vi.spyOn(fileManagementApi, "fileLibraryPlaces").mockResolvedValue([]);
  const t = makeTranslator("en");
  const element = document.createElement("div");
  const root = createRoot(element);
  function Picker() {
    const places = useBrowsePlaces({ enabled: true, includeSaved: false, openPath: async () => false, t });
    return [places.state, ...places.entries.map(item => item.key)].join(" ");
  }
  try {
    await act(async () => { root.render(createElement(Picker)); });
    expect(element.textContent).toBe("ready system:home");
    expect(saved).not.toHaveBeenCalled();
    locations.mockRejectedValueOnce(new Error("offline"));
    await act(async () => { await mountedLocations.refresh(); });
    expect(element.textContent).toBe("failed");
    await act(async () => { await mountedLocations.refresh(); });
    expect(element.textContent).toBe("ready system:home");
  } finally {
    await act(async () => { root.unmount(); });
  }
});

it("resets mounted SMB observations when the Browse Places refresh action is used", async () => {
  vi.spyOn(fileManagementApi, "fileLibraryKnownLocations").mockResolvedValue([]);
  vi.spyOn(fileManagementApi, "fileLibraryPlaces").mockResolvedValue([]);
  const refresh = vi.spyOn(mountedLocations, "refresh").mockResolvedValue(undefined);
  let reload: () => Promise<void> = async () => {};
  function Harness() {
    reload = useBrowsePlaces({ enabled: false, openPath: async () => false, t: makeTranslator("en") }).reload;
    return null;
  }
  const root = createRoot(document.createElement("div"));
  await act(async () => { root.render(createElement(Harness)); });
  await act(async () => { await reload(); });
  expect(refresh).toHaveBeenCalledWith(true);
  await act(async () => { root.unmount(); });
});

it("ignores out-of-order SMB results from older panes while the newest of four panes stays authoritative", async () => {
  const smb: KnownLocation = {
    id: "volume:\\\\nas.example\\documents",
    kind: "volume",
    path: "\\\\nas.example\\documents",
    displayName: "NAS documents",
    available: false,
    volume: { identity: null, kind: "network", readOnly: null, availableBytes: null, totalBytes: null, canEject: false, availability: "connected_unverified" }
  };
  const projection = new MountedLocationProjection(vi.fn().mockResolvedValue([smb]));
  await projection.refresh();

  projection.recordNetworkBrowse(smb.id, smb.path, "connected_unverified", "pane-session-1");
  projection.recordNetworkBrowse(smb.id, smb.path, "connected_unverified", "pane-session-2");
  projection.recordNetworkBrowse(smb.id, smb.path, "connected_unverified", "pane-session-3");
  projection.recordNetworkBrowse(smb.id, smb.path, "connected_unverified", "pane-session-4");
  projection.recordNetworkBrowseSessionResult("pane-session-4", "available");
  projection.recordNetworkBrowseSessionResult("pane-session-1", "offline");
  projection.recordNetworkBrowseSessionResult("pane-session-2", "permission_required");
  projection.recordNetworkBrowseSessionResult("pane-session-3", "offline");
  expect(projection.getSnapshot().locations[0]).toMatchObject({ available: true, volume: { availability: "available" } });
  projection.recordNetworkBrowseSessionResult("pane-session-4", "offline");
  expect(projection.getSnapshot().locations[0]).toMatchObject({ available: false, volume: { availability: "offline" } });
  projection.recordNetworkBrowseSessionResult("pane-session-4", "available");
  expect(projection.getSnapshot().locations[0]).toMatchObject({ available: true, volume: { availability: "available" } });

  // A later attempt can fail before admission returns a session id. That
  // explicit result also supersedes any still-running Browse enumeration.
  projection.recordNetworkBrowse(smb.id, smb.path, "permission_required");
  projection.recordNetworkBrowseSessionResult("pane-session-4", "available");
  expect(projection.getSnapshot().locations[0]).toMatchObject({ available: false, volume: { availability: "permission_required" } });
});

it("keeps a newer explicit SMB result when a slower discovery request returns stale state", async () => {
  const smb: KnownLocation = {
    id: "volume:\\\\nas.example\\documents", kind: "volume", path: "\\\\nas.example\\documents", displayName: "NAS documents", available: false,
    volume: { identity: null, kind: "network", readOnly: null, availableBytes: null, totalBytes: null, canEject: false, availability: "connected_unverified" }
  };
  const staleResponses: KnownLocation[][] = [
    [{ ...smb, volume: { ...smb.volume!, availability: "offline" } }],
    [{ ...smb, volume: { ...smb.volume!, availability: "permission_required" } }],
    []
  ];
  for (const staleResponse of staleResponses) {
    let finish!: (locations: KnownLocation[]) => void;
    const load = vi.fn()
      .mockResolvedValueOnce([smb])
      .mockImplementationOnce(() => new Promise<KnownLocation[]>((resolve) => { finish = resolve; }));
    const projection = new MountedLocationProjection(load);
    await projection.refresh();

    const refreshStartedBeforeOpen = projection.refresh();
    projection.recordNetworkBrowse(smb.id, smb.path, "connected_unverified", "newer-session");
    projection.recordNetworkBrowseSessionResult("newer-session", "available");
    finish(staleResponse);
    await refreshStartedBeforeOpen;

    expect(projection.getSnapshot().locations[0]).toMatchObject({ available: true, volume: { availability: "available" } });
  }
});

it("renders a connected unlettered SMB share as an openable network location", () => {
  const smb: KnownLocation = {
    id: "volume:\\\\nas.example\\documents",
    kind: "volume",
    path: "\\\\nas.example\\documents",
    displayName: "\\\\nas.example\\documents",
    available: false,
    volume: { identity: null, kind: "network", readOnly: null, availableBytes: null, totalBytes: null, canEject: false, availability: "connected_unverified" }
  };
  const onOpen = vi.fn();
  const html = renderToString(createElement(MountedVolumeList, {
    mounted: {
      folders: [], locations: [smb], loading: false, failed: false, ejectingId: null, ejectError: null,
      refresh: async () => undefined, recordNetworkBrowse: () => undefined, eject: async () => undefined
    },
    onOpen,
    t: makeTranslator("en")
  }));
  expect(html).toContain('title="\\\\nas.example\\documents"');
  expect(html).toContain('aria-hidden="true"');
  expect(html).toContain("Connection recorded by the system; open to check access");
  expect(html).not.toContain("disabled=\"\"");
  expect(onOpen).not.toHaveBeenCalled();
});

it("keeps connected SMB Places openable without presenting it as verified online", () => {
  const smb: KnownLocation = {
    id: "volume:Z:", kind: "volume", path: "Z:/", displayName: "Z:", available: false,
    volume: { identity: null, kind: "network", readOnly: null, availableBytes: null, totalBytes: null, canEject: false, availability: "connected_unverified" }
  };
  const [place] = projectKnownLocations([smb], makeTranslator("en"));
  expect(place).toMatchObject({ openable: true, network: true, availability: "connected_unverified", locationId: smb.id });
  expect(browsePlaceStatusLabel(place!, makeTranslator("en"))).toBe("Connection recorded by the system; open to check access");
});

it("shows the latest mounted SMB browse result in Places as well as the sidebar", () => {
  const smb: KnownLocation = {
    id: "volume:\\\\nas.example\\documents", kind: "volume", path: "\\\\nas.example\\documents", displayName: "NAS documents", available: false,
    volume: { identity: null, kind: "network", readOnly: null, availableBytes: null, totalBytes: null, canEject: false, availability: "connected_unverified" }
  };
  const [entry] = projectKnownLocations([smb], makeTranslator("en"));
  const latest = { ...smb, volume: { ...smb.volume!, availability: "permission_required" as const } };
  const [projected] = projectMountedNetworkStatuses([entry!], [latest]);
  expect(projected).toMatchObject({ openable: true, availability: "permission_required" });
  expect(browsePlaceStatusLabel(projected!, makeTranslator("en"))).toBe("Permission required. Connect and authorize in the system or cloud client");
});

it("classifies explicit SMB Browse failures without probing network paths", () => {
  expect(networkAvailabilityFromBrowseError("browse_directory_permission_denied")).toBe("permission_required");
  expect(networkAvailabilityFromBrowseError("browse_directory_offline")).toBe("offline");
  expect(networkAvailabilityFromBrowseError("network_unreachable")).toBe("offline");
  expect(networkAvailabilityFromBrowseError("browse_directory_not_found")).toBe("unknown");
  expect(networkAvailabilityFromBrowseError("browse_directory_unavailable")).toBe("unknown");
  expect(networkAvailabilityFromBrowseError("browse_cancelled")).toBeNull();
  expect(networkAvailabilityFromBrowseError("browse_enumeration_stale")).toBeNull();
  expect(networkAvailabilityFromBrowseError("browse_cursor_invalid")).toBeNull();
  expect(networkAvailabilityFromBrowseError({ message: "browse_directory_permission_denied" })).toBe("permission_required");
});

it("renders real capacity, read-only chip and eject affordance for a mounted volume", () => {
  const volume: KnownLocation = {
    id: "volume:E:", kind: "volume", path: "E:/", displayName: "Archive SSD", available: true,
    volume: { identity: "disk-e", kind: "removable", readOnly: true, availableBytes: 40 * 1024 ** 3, totalBytes: 100 * 1024 ** 3, canEject: true, availability: "available" }
  };
  const html = renderToString(createElement(MountedVolumeList, {
    mounted: {
      folders: [], locations: [volume], loading: false, failed: false, ejectingId: null, ejectError: null,
      refresh: async () => undefined, recordNetworkBrowse: () => undefined, eject: async () => undefined
    },
    onOpen: () => undefined,
    t: makeTranslator("en")
  }));
  expect(html).toContain("file-library-device-row");
  expect(html).toContain("file-library-device-chip is-ro");
  expect(html).toContain("Read-only");
  // 40 of 100 GB free → 60% used.
  expect(html).toContain('style="width:60%"');
  expect(html).toContain("file-library-device-eject");
});

it("keeps mounted cloud roots out of folder shortcuts and preserves explicit open paths", () => {
  const cloud: KnownLocation = { ...usb, kind: "cloud_provider", id: "cloud", displayName: "Cloud", path: "C:/Users/Test/Cloud" };
  const entries = projectKnownLocations([usb, cloud, { ...usb, kind: "folder", id: "home" }], makeTranslator("en"));
  expect(entries.filter(entry => !entry.volume).map(entry => entry.key)).toEqual(["system:home"]);
  expect(entries[1]).toMatchObject({ path: cloud.path, openable: true });
});
