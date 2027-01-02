/** Browser-only deterministic UI filesystem. Never native mutation evidence. */
import type { BrowseEntry, EntryRef } from "../types/fileWorkspace";
import type { PersistentBasketEntry, TransferPreview, TransferTicket, SavedPlace } from "./fileManagementApi";
import type { OperationLog, OperationPreview } from "../types/domain";
const files = new Map<string, { id: string; version: number; directory?: boolean; size?: number; modified?: number; created?: number }>([
  ["C:/U1/Source/one.txt", { id: "one", version: 1 }],
  ["C:/U1/Source/two.txt", { id: "two", version: 1 }],
  ["C:/U1/Other/three.txt", { id: "three", version: 1 }],
  ["C:/U1/Target/one.txt", { id: "conflict", version: 1 }]
]);
// U3 browser evidence fixture. Metadata and file mutations remain an in-memory simulation.
for (let i = 0; i < 137; i++) {
  const name = `Document-${String(i).padStart(3, "0")}.${i % 2 ? "txt" : "md"}`;
  if (i !== 2) files.set(`C:/U3/Left/${name}`, { id: `left-${i}`, version: 1, size: i % 7 * 100, modified: 1700000000 + i, created: 1600000000 - i });
  if (i !== 1) files.set(`C:/U3/Right/${name}`, { id: `right-${i}`, version: 1, size: i % 7 * 100 + (i === 3 ? 1 : 0), modified: 1700000000 + i + (i === 4 ? 5 : 0), created: 1600000000 - i });
}
for (const side of ["Left", "Right"]) files.set(`C:/U3/${side}/Subfolder`, { id: `${side}-folder`, version: 1, directory: true });
const includeFolderMoveFixture = typeof window !== "undefined"
  && new URLSearchParams(window.location.search).has("u3-folder-move");
if (includeFolderMoveFixture) {
  files.set("C:/U3/Left/MoveFolder", { id: "move-folder", version: 1, directory: true });
  files.set("C:/U3/Left/MoveFolder/nested", { id: "move-folder-nested", version: 1, directory: true });
  files.set("C:/U3/Left/MoveFolder/nested/payload.txt", { id: "move-folder-payload", version: 1, size: 22, modified: 1 });
  files.set("C:/U3/Left/MoveFolder/empty", { id: "move-folder-empty", version: 1, directory: true });
  files.set("F:/AuditRoot/Level one", { id: "audit-level-one", version: 1, directory: true });
  files.set("F:/AuditRoot/Level one/Level two", { id: "audit-level-two", version: 1, directory: true });
  files.set("F:/AuditRoot/Level one/Level two/payload.txt", { id: "audit-level-two-payload", version: 1, size: 256 });
  files.set("G:/OtherRoot/other.txt", { id: "audit-other-root-file", version: 1, size: 128 });
}
// Finder-style evidence tree: three real Browse levels (Finder > Documents >
// Workspace) so Columns can be compared at the same ancestor depth as the
// macOS prototype. Presentation fixture only — no simulated executor.
const includeParityFixture = typeof window !== "undefined"
  && new URLSearchParams(window.location.search).has("v342-parity");
const includeFinderFixture = typeof window !== "undefined"
  && new URLSearchParams(window.location.search).has("finder-fixture");
if (includeFinderFixture) {
  const seed = (path: string, options: { directory?: boolean; size?: number; modified?: number } = {}) => {
    files.set(path, { id: `finder-${path.replace(/[^a-z0-9]+/gi, "-").toLowerCase()}`, version: 1, ...options });
  };
  for (const name of ["Documents", "Desktop", "Downloads", "Assets", "src", "Teaching"]) {
    seed(`C:/U3/Finder/${name}`, { directory: true });
  }
  for (const name of ["Workspace", "Archive", "Brand", "Finance", "Notes", "Planning"]) {
    seed(`C:/U3/Finder/Documents/${name}`, { directory: true });
  }
  for (const name of ["Brand guidelines.pdf", "cover-hero.png", "品牌语气说明.md"]) {
    seed(`C:/U3/Finder/Documents/Brand/${name}`, { size: 420_000, modified: 1_762_000_000 });
  }
  for (const name of ["budget-2026.xlsx", "报价单-Q3.pdf"]) {
    seed(`C:/U3/Finder/Documents/Finance/${name}`, { size: 96_000, modified: 1_762_100_000 });
  }
  for (const name of ["course-plan-uml.docx", "dataset-structure.csv", "week-06.key"]) {
    seed(`C:/U3/Finder/Documents/Archive/${name}`, { size: 180_000, modified: 1_762_200_000 });
  }
  for (const name of ["project-notes.md", "release-checklist.pdf", "standup-notes.md"]) {
    seed(`C:/U3/Finder/Documents/Workspace/${name}`, { size: 32_000, modified: 1_762_300_000 });
  }
  seed("C:/U3/Finder/Documents/Workspace/Assets", { directory: true });
  for (const name of ["brand-mark.svg", "poster.png"]) {
    seed(`C:/U3/Finder/Documents/Workspace/Assets/${name}`, { size: 120_000, modified: 1_762_350_000 });
  }
  for (const name of [
    "assets-2025.zip",
    "Design tokens v2.pdf",
    "launch-cover.png",
    "pricing-draft.xlsx",
    "Q4-roadmap.key",
    "2026 年第四季度设计系统交付清单与验收记录（最终版）.pdf",
    "非常长的文件名称用于验证 Finder 列视图中的截断与预览布局-2026.pdf"
  ]) {
    seed(`C:/U3/Finder/Documents/Workspace/${name}`, { size: 880_000, modified: 1_762_400_000 });
  }
  seed("C:/U3/Finder/Teaching/2026 Autumn", { directory: true });
  seed("C:/U3/Finder/Teaching/2026 Autumn/lecture-06.pdf", { size: 3_100_000, modified: 1_762_390_000 });
  seed("C:/U3/Finder/Teaching/2026 Autumn/grades.xlsx", { size: 96_000, modified: 1_762_320_000 });
  seed("C:/U3/Finder/Teaching/2026 Autumn/reading-list.md", { size: 12_000, modified: 1_762_250_000 });
}
files.set("C:/U3/Left/Case.txt", { id: "case-left", version: 1, size: 1, modified: 1 });
files.set("C:/U3/Right/case.txt", { id: "case-right", version: 1, size: 1, modified: 1 });
for (const [name, directory] of [["invoice.txt", false], ["notes.txt", false], ["holiday.jpg", false], ["Subfolder", true]] as const) {
  files.set(`C:/U1/Organize/${name}`, { id: `organize-${name}`, version: 1, directory, size: 64, modified: 1700000000 });
}
const tickets = new Map<string, TransferTicket>();
const previews = new Map<string, TransferPreview>();
const places: SavedPlace[] = [];
const basket = new Map<string, PersistentBasketEntry>();

/* 浏览器演示数据：预置两个收藏与三条最近位置，复刻原型的「收藏 / 最近位置」。
   只在 ?browser-mock=1 / ?devices-fixture 下注入，测试环境为空。 */
if (typeof globalThis !== "undefined"
  && /(?:^|[?&])(browser-mock|devices-fixture)(?:=|&|$)/.test(globalThis.location?.search ?? "")) {
  const seededAt = Date.now();
  if (includeFinderFixture) {
    places.push(
      { id: "place-fav-workspace", name: "Workspace", routingHint: includeParityFixture ? "C:/Documents/Workspace" : "C:/U3/Finder/Documents/Workspace", favorite: true, visitedAt: seededAt - 20 * 60 * 1000, unavailable: false },
      { id: "place-fav-autumn", name: "2026 Autumn", routingHint: includeParityFixture ? "C:/Teaching/2026 Autumn" : "C:/U3/Finder/Teaching/2026 Autumn", favorite: true, visitedAt: seededAt - 2 * 60 * 60 * 1000, unavailable: false }
    );
    if (!includeParityFixture) places.push(
      { id: "place-recent-brand", name: "Brand", routingHint: "C:/U3/Finder/Documents/Brand", favorite: false, visitedAt: seededAt - 12 * 60 * 1000, unavailable: false },
      { id: "place-recent-finance", name: "Finance", routingHint: "C:/U3/Finder/Documents/Finance", favorite: false, visitedAt: seededAt - 4 * 60 * 60 * 1000, unavailable: false },
      { id: "place-recent-archive", name: "Archive", routingHint: "C:/U3/Finder/Documents/Archive", favorite: false, visitedAt: seededAt - 24 * 60 * 60 * 1000, unavailable: false }
    );
  } else {
    places.push(
      { id: "place-fav-home", name: "主目录", routingHint: "/mock/home", favorite: true, visitedAt: seededAt - 40 * 60 * 1000, unavailable: false },
      { id: "place-fav-documents", name: "文档", routingHint: "/mock/home/Documents", favorite: true, visitedAt: seededAt - 3 * 60 * 60 * 1000, unavailable: false },
      { id: "place-recent-desktop", name: "桌面", routingHint: "/mock/home/Desktop", favorite: false, visitedAt: seededAt - 12 * 60 * 1000, unavailable: false },
      { id: "place-recent-downloads", name: "下载", routingHint: "/mock/home/Downloads", favorite: false, visitedAt: seededAt - 5 * 60 * 60 * 1000, unavailable: false },
      { id: "place-recent-images", name: "images-folder", routingHint: "/mock/home/images-folder", favorite: false, visitedAt: seededAt - 28 * 60 * 60 * 1000, unavailable: false }
    );
  }
}
/* v3.42 parity fixture: the exact eight files, sizes and relative times shown
   by the Windows prototype's Documents / Workspace, so screenshots can be
   compared pixel by pixel. Presentation only. */
if (includeParityFixture) {
  const workspace = "C:/Documents/Workspace";
  const teaching = "C:/Teaching/2026 Autumn";
  for (const key of [...files.keys()]) {
    const dir = key.slice(0, key.lastIndexOf("/"));
    if (dir === workspace || dir === teaching) files.delete(key);
  }
  const at = (daysAgo: number, hour: number, minute: number) => {
    const date = new Date();
    date.setDate(date.getDate() - daysAgo);
    date.setHours(hour, minute, 0, 0);
    return date.getTime();
  };
  const seedParity = (dir: string, name: string, size: number, modified: number) => {
    files.set(`${dir}/${name}`, { id: `parity-${name}`, version: 1, size, modified, created: modified - 30 * 86_400_000 });
  };
  seedParity(workspace, "assets-2025.zip", 880 * 1024 * 1024, at(3, 11, 2));
  seedParity(workspace, "pricing-draft.xlsx", 210 * 1024, at(2, 16, 40));
  seedParity(workspace, "Q4-roadmap.key", Math.round(6.8 * 1024 * 1024), at(1, 9, 10));
  seedParity(workspace, "standup-2026-11-06.md", 9 * 1024, at(1, 18, 22));
  seedParity(workspace, "launch-cover.png", Math.round(2.4 * 1024 * 1024), at(0, 14, 8));
  seedParity(workspace, "Design tokens v2.pdf", Math.round(1.2 * 1024 * 1024), at(0, 15, 10));
  seedParity(workspace, "Release checklist.pdf", 240 * 1024, at(0, 13, 42));
  seedParity(workspace, "Project notes.md", 8 * 1024, at(0, 12, 16));
  seedParity(teaching, "reading-list.md", 12 * 1024, at(0, 9, 5));
  seedParity(teaching, "grades.xlsx", 96 * 1024, at(0, 10, 30));
  seedParity(teaching, "lecture-06.pdf", Math.round(3.1 * 1024 * 1024), at(0, 10, 12));
  seedParity(teaching, "course-plan-uml.docx", Math.round(1.2 * 1024 * 1024), at(1, 9, 20));
}

let serial = 0;
export const managementHistory: OperationLog[] = [];
const parent = (path: string) => path.slice(0, path.lastIndexOf("/"));
export function managementMarkId(path: string) {
  return files.get(path)?.id;
}

export function managementFixturePage(sessionId: string, directory: string, enumerationId: string): BrowseEntry[] | null {
  const normalized = directory.replace(/\\/g, "/").replace(/\/+$/, "");
  const roots = [
    ...(includeParityFixture ? ["C:/U1", "C:/U3", "C:/Documents", "C:/Teaching"] : ["C:/U1", "C:/U3"]),
    ...(includeFolderMoveFixture ? ["F:/AuditRoot", "G:/OtherRoot"] : [])
  ];
  if (!roots.some((root) => normalized === root || normalized.startsWith(`${root}/`))) return null;
  return [...files].filter(([path]) => parent(path) === normalized).map(([path, file]) => ({
    ref: { kind: "ephemeral", browseSessionId: sessionId, entryId: `${enumerationId}:${file.id}:${file.version}` },
    name: path.slice(path.lastIndexOf("/") + 1), displayPath: path, kind: file.directory ? "directory" : "file",
    ...(file.directory ? { pathRef: { id: `${enumerationId}:${file.id}:path` } } : { extension: path.split(".").at(-1), size: file.size ?? 10 }),
    createdAt: file.created, modifiedAt: file.modified ?? 1, materialization: normalized.startsWith("C:/U3/") ? "local" : "unknown"
  }));
}
let systemClipboard: { tickets: TransferTicket[]; moveFiles: boolean } | null = null;
export function isManagementCommand(command: string) { return ["file_workspace_eject_volume", "file_workspace_system_clipboard", "file_workspace_transfer_capture", "file_workspace_sync_plan", "file_workspace_transfer_preview", "file_workspace_transfer_tasks", "file_workspace_transfer_control", "file_workspace_transfer_execute", "file_workspace_zip_create", "file_workspace_zip_extract", "file_workspace_places", "file_workspace_basket_add", "file_workspace_basket_page", "file_workspace_basket_capture", "file_workspace_basket_remove", "file_workspace_basket_clear", "file_workspace_basket_reconcile_moves"].includes(command); }
export function managementMock(command: string, request: any, resolve: (ref: EntryRef) => { name: string; path: string; isDirectory: boolean }, resolveLocation: (sessionId: string, pathRef?: { id: string }) => string) {
  if (command === "file_workspace_transfer_tasks") return [];
  if (command === "file_workspace_transfer_control") throw Error("transfer_not_active"); // Browser operations complete synchronously.
  if (command === "file_workspace_eject_volume") throw Error("storage_eject_unsupported");
  if (command === "file_workspace_zip_create" || command === "file_workspace_zip_extract") {
    const sourceTickets = command === "file_workspace_zip_create"
      ? (request.ticketIds ?? []).map((id: string) => tickets.get(id))
      : [tickets.get(request.ticketId)];
    if (!sourceTickets.length || sourceTickets.some((ticket: TransferTicket | undefined) => !ticket)) throw Error("transfer_reference_expired");
    const first = sourceTickets[0] as TransferTicket;
    const target = command === "file_workspace_zip_create"
      ? String(request.outputPath)
      : request.target === "chosen_directory" ? String(request.destinationDirectory)
        : request.target === "same_name_folder" ? `${parent(first.path)}/${first.name.replace(/\.zip$/i, "")}` : parent(first.path);
    if (command === "file_workspace_zip_create" && files.has(target)) throw Error("transfer_target_exists");
    if (command === "file_workspace_zip_create") files.set(target, { id: `zip-${++serial}`, version: 1, size: sourceTickets.length, modified: Date.now() });
    const batchId = `batch-${++serial}`;
    const log: OperationLog = {
      id: `log-${++serial}`, batch_id: batchId, operation_type: command === "file_workspace_zip_create" ? "zip_create" : "zip_extract",
      source_path: first.path, target_path: target, path_before: first.path, path_after: target,
      old_name: first.name, new_name: target.slice(target.lastIndexOf("/") + 1), name_before: first.name,
      name_after: target.slice(target.lastIndexOf("/") + 1), error_message: null, restored_at: null,
      restore_error: null, status: "success", can_restore: false, can_undo: false,
      restore_status: "not_restored", operation_phase: "completed", created_at: new Date().toISOString()
    };
    managementHistory.unshift(log);
    return { batch_id: batchId, logs: [log] };
  }
  if (command === "file_workspace_basket_page") {
    const entries = [...basket.values()];
    const offset = Math.max(0, Number(request.offset) || 0); const limit = Math.max(1, Math.min(100, Number(request.limit) || 40));
    return { entries: entries.slice(offset, offset + limit).map((entry) => ({ ...entry })), total: entries.length, membershipRevision: offset ? null : JSON.stringify(entries.map((entry) => entry.id)) };
  }
  if (command === "file_workspace_basket_add") {
    let added = 0;
    for (const ticketId of request.ticketIds ?? []) {
      const ticket = tickets.get(ticketId) as TransferTicket | undefined;
      if (!ticket || [...basket.values()].some((entry) => entry.path === ticket.path)) continue;
      const entry: PersistentBasketEntry = { id: `basket-${++serial}`, name: ticket.name, path: ticket.path, isDirectory: ticket.isDirectory, status: "available" };
      basket.set(entry.id, entry); added++;
    }
    return added;
  }
  if (command === "file_workspace_basket_capture") {
    const selected = (request.entryIds ?? []).map((id: string) => basket.get(id));
    if (selected.some((entry: PersistentBasketEntry | undefined) => !entry || entry.status !== "available")) throw Error("basket_entry_unavailable");
    return selected.map((entry: PersistentBasketEntry) => {
      const existing = [...tickets.values()].find((ticket) => ticket.path === entry.path);
      if (existing) return existing;
      const ticket = { id: `ticket-${++serial}`, name: entry.name, path: entry.path, isDirectory: entry.isDirectory };
      tickets.set(ticket.id, ticket); return ticket;
    });
  }
  if (command === "file_workspace_basket_remove") {
    let removed = 0;
    for (const id of request.entryIds ?? []) if (basket.delete(id)) removed++;
    return removed;
  }
  if (command === "file_workspace_basket_clear") { const total = basket.size; basket.clear(); return total; }
  if (command === "file_workspace_basket_reconcile_moves") {
    let updated = 0;
    for (const move of request.moves ?? []) {
      const entry = basket.get(move.entryId); const log = managementHistory.find((item) => item.id === move.operationLogId);
      if (entry && log?.operation_type === "move" && log.status === "success" && log.path_before === entry.path) {
        entry.path = log.path_after; entry.name = log.name_after; updated++;
      }
    }
    return updated;
  }
  if (command === "file_workspace_system_clipboard") {
    if (request.kind === "write") {
      const exported = request.ticketIds.map((id: string) => tickets.get(id));
      if (!exported.length || exported.some((ticket: TransferTicket | undefined) => !ticket)) throw Error("transfer_ticket_expired");
      systemClipboard = { tickets: exported, moveFiles: !!request.moveFiles };
      return { tickets: [], action: request.moveFiles ? "move" : "copy", owned: false };
    }
    if (request.kind !== "read") throw Error("workspace_clipboard_invalid_request");
    return { tickets: systemClipboard?.tickets ?? [], action: systemClipboard?.moveFiles ? "move" : "copy", owned: !!systemClipboard && systemClipboard.tickets.every((ticket) => request.ticketIds?.includes(ticket.id)) };
  }
  if (command.endsWith("_capture")) {
    if ("retryLogId" in request || "resumeLogId" in request) throw Error("transfer_retry_source_changed");
    for (const id of request.releaseIds ?? []) tickets.delete(id);
    const refs: EntryRef[] = request.selection?.kind === "explicit" ? request.selection.fileIds.map((fileId: string) => ({ kind: "managed", fileId })) : request.refs ?? [];
    return refs.map((ref) => { const entry = resolve(ref); const old = [...tickets.values()].find((ticket) => ticket.path === entry.path); if (old) return old; const ticket = { id: `ticket-${++serial}`, ...entry }; tickets.set(ticket.id, ticket); return ticket; });
  }
  if (command === "file_workspace_sync_plan") {
    if (request.kind === "dispose") return null;
    throw Error("sync_native_identity_required");
  }
  if (command.endsWith("_preview")) {
    if (request.imageCopy) throw Error("image_copy_native_required");
    if (request.destinationBrowse) {
      if (request.destinationEntry) throw Error("transfer_destination_invalid");
      const bound = resolveLocation(request.destinationBrowse.sessionId, request.destinationBrowse.pathRef);
      const normalized = (path: string) => path.replace(/\\/g, "/").replace(/\/+$/, "");
      const sync = request.destinationBrowse.syncSource;
      if (sync) {
        const a = normalized(resolveLocation(sync.sessionId, sync.pathRef)).toLowerCase() + "/";
        const b = normalized(bound).toLowerCase() + "/";
        if (a.startsWith(b) || b.startsWith(a)) throw Error("transfer_directory_into_itself");
        if (request.action === "create_directory") {
          const folder = resolve(sync.folder);
          if (!folder.isDirectory || folder.name !== request.newName) throw Error("transfer_source_changed");
        }
        if (!["copy", "create_directory"].includes(request.action)) throw Error("transfer_sync_action_invalid");
      }
      if (normalized(bound) !== normalized(request.destinationDirectory)) throw Error("transfer_destination_changed");
    }
    if (request.destinationEntry) {
      const directory = resolve(request.destinationEntry);
      if (!directory.isDirectory) throw Error("transfer_destination_not_directory");
      request = { ...request, destinationDirectory: directory.path };
    }
    if (request.action === "create_directory" || request.action === "create_file") {
      const isDirectory = request.action === "create_directory";
      const ticketId = isDirectory ? "create-directory" : "create-file";
      const name = String(request.newName ?? "");
      const target = `${request.destinationDirectory}/${name}`;
      const conflict = files.has(target);
      const preview = conflict ? null : {
        id: `op-transfer-mock-${++serial}`, fileId: "recovery", operation_type: isDirectory ? "create_directory" : "create_file",
        source_path: request.destinationDirectory, target_path: target, old_name: name, new_name: name,
        reason: isDirectory ? "Browser fixture create directory" : "Browser fixture create file", status: "pending", risk_level: "Normal", confidence: 1,
        requires_confirmation: true, suggested_action: "Copy", is_executable: true,
        operationFingerprint: `mock-${serial}`
      } as OperationPreview;
      const result = { id: `preview-${++serial}`, destinationDirectory: request.destinationDirectory, rows: [{
        ticketId, skipped: false, preview, error: conflict ? "transfer_target_exists" : null
      }] };
      previews.set(result.id, result);
      return result;
    }
    const reserved = new Set<string>();
    const rows = request.ticketIds.map((ticketId: string) => {
      const ticket = tickets.get(ticketId); const skipped = request.skip?.includes(ticketId) ?? false;
      if (!ticket) return { ticketId, skipped, preview: null, error: "transfer_reference_expired" };
      if ((ticket.path.startsWith("C:/U1/") || ticket.path.startsWith("C:/U3/")) && !files.has(ticket.path)) return { ticketId, skipped, preview: null, error: "transfer_source_changed" };
      if (ticket.isDirectory && request.action !== "move" && request.action !== "duplicate") return { ticketId, skipped, preview: null, error: "transfer_directory_not_supported" };
      if (ticket.isDirectory && (request.action === "move" || request.action === "duplicate") && request.destinationDirectory.replace(/\\/g, "/").startsWith(`${ticket.path.replace(/\\/g, "/")}/`)) {
        return { ticketId, skipped, preview: null, error: "transfer_directory_into_itself" };
      }
      if (skipped) return { ticketId, skipped: true, preview: null, error: null };
      let name = request.action === "rename" ? String(request.newName ?? "") : ticket.name;
      const targetDirectory = request.action === "rename" || request.action === "trash"
        ? parent(ticket.path)
        : request.destinationDirectory;
      let target = request.action === "trash"
        ? `${parent(ticket.path)}/.fylura-trash/operations/mock-${serial + 1}/${ticket.name}`
        : `${targetDirectory}/${name}`;
      if (request.keepBoth?.includes(ticketId) && (files.has(target) || reserved.has(target))) {
        const dot = name.lastIndexOf("."); const stem = dot > 0 ? name.slice(0, dot) : name; const ext = dot > 0 ? name.slice(dot) : "";
        let n = 2; do { name = `${stem} (${n++})${ext}`; target = `${request.destinationDirectory}/${name}`; } while (files.has(target) || reserved.has(target));
      }
      const conflict = files.has(target) || reserved.has(target); if (!skipped && !conflict) reserved.add(target);
      const operationType = request.action === "trash" ? "move_to_trash" : request.action;
      const suggestedAction = request.action === "rename" ? "Rename" : request.action === "copy" ? "Copy" : request.action === "duplicate" ? "Duplicate" : "Move";
      const preview = { id: `op-transfer-mock-${++serial}`, fileId: ticketId, operation_type: operationType, source_path: ticket.path, target_path: target, old_name: ticket.name, new_name: name, reason: "Browser fixture manual transfer", status: "pending", risk_level: "Normal", confidence: 1, requires_confirmation: true, suggested_action: suggestedAction, is_executable: !conflict, operationFingerprint: `mock-${serial}` } as OperationPreview;
      return { ticketId, skipped, preview: conflict ? null : preview, error: conflict ? "transfer_target_exists" : null };
    });
    const preview = { expandsHardLinks: false, id: `preview-${++serial}`, destinationDirectory: request.destinationDirectory, rows };
    previews.set(preview.id, preview); return preview;
  }
  if (command.endsWith("_execute")) {
    const preview = previews.get(request.previewId); previews.delete(request.previewId);
    if (!request.confirmed || !preview || preview.rows.some((row) => !row.skipped && row.error)) throw Error("operation_preview_stale");
    return executeManagementMockOperations(preview.rows.filter((row) => !row.skipped).map((row) => row.preview!));
  }
  let currentPath: string | null = null;
  if (request.sessionId) {
    const path = resolveLocation(request.sessionId, request.pathRef);
    currentPath = path;
    let place = places.find((p) => p.routingHint === path);
    if (!place) { place = { id: `place-${++serial}`, routingHint: path, name: path.split("/").at(-1)!, favorite: false, visitedAt: Date.now(), unavailable: false }; places.unshift(place); }
    if (request.favorite !== undefined) place.favorite = request.favorite;
  }
  if (request.removeId) places.splice(0, places.length, ...places.filter((place) => place.id !== request.removeId));
  // Native Places computes `current` for each request's own session/pathRef.
  // Keeping one mutable global current place makes parallel browse panes race:
  // whichever request finishes last can make another pane adopt its path.
  return places.map((place) => ({ ...place, current: place.routingHint === currentPath }));
}

/** Same deterministic browser executor used by Files and one-off Organize. */
export function executeManagementMockOperations(operations: OperationPreview[]) {
    const batchId = `batch-${++serial}`;
    const result = { batch_id: batchId, logs: operations.map((op) => { const source = files.get(op.source_path) ?? { id: `created-${++serial}`, version: 1 };
      if (op.operation_type === "create_directory") files.set(op.target_path, { ...source, id: `published-${++serial}`, directory: true });
      else if (op.operation_type === "create_file") files.set(op.target_path, { id: `created-${++serial}`, version: 1, size: 0, modified: Date.now() });
      else {
        if (source.directory && (op.operation_type === "move" || op.operation_type === "duplicate")) {
          const moved = [...files.entries()].filter(([path]) => path === op.source_path || path.startsWith(`${op.source_path}/`));
          for (const [path, file] of moved) {
            files.set(`${op.target_path}${path.slice(op.source_path.length)}`, { ...file, id: `published-${++serial}` });
            if (op.operation_type === "move") files.delete(path);
          }
        } else {
          files.set(op.target_path, { ...source, id: `published-${++serial}` });
          if (["move", "move_to_trash", "rename", "move_rename"].includes(op.operation_type)) files.delete(op.source_path);
        }
      }
      const canRestore = ["move", "move_to_trash", "rename", "move_rename"].includes(op.operation_type);
      return { id: `log-${++serial}`, batch_id: batchId, operation_type: op.operation_type, source_path: op.source_path, target_path: op.target_path, path_before: op.source_path, path_after: op.target_path, name_before: op.old_name, name_after: op.new_name, old_name: op.old_name, new_name: op.new_name, error_message: null, restored_at: null, restore_error: null, status: "success", can_restore: canRestore, can_undo: canRestore, restore_status: "not_restored", operation_phase: "completed", created_at: new Date().toISOString() } as OperationLog;
    }) };
    managementHistory.unshift(...result.logs);
    return result;
}

export function restoreManagementMock(log: OperationLog): OperationLog {
  const current = files.get(log.path_after);
  const valid = log.can_restore && current && !files.has(log.path_before);
  if (valid) { files.set(log.path_before, current); files.delete(log.path_after); }
  const restored: OperationLog = { ...log, can_restore: !valid, restore_status: valid ? "restored" : "failed", restored_at: valid ? new Date().toISOString() : null, restore_error: valid ? null : "Browser fixture source/target changed" };
  const index = managementHistory.findIndex((item) => item.id === log.id);
  if (index >= 0) managementHistory[index] = restored;
  return restored;
}
