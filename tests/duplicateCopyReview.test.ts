import { afterEach, describe, expect, it, vi } from "vitest";
import { mockInvokeCommand } from "../src/api/browserMockApi";
import { tauriApi } from "../src/api/tauriApi";
import type { DedupeGroupMember, DedupeGroupPage } from "../src/types/domain";
import { canReviewMember, inReviewScope, prepareDuplicateCopy, sameReviewSource } from "../src/views/cleanup/duplicates/DuplicateCopyReview";

async function fixture() {
  const { groups: [group] } = await mockInvokeCommand<DedupeGroupPage>("list_duplicate_groups");
  const members = await mockInvokeCommand<DedupeGroupMember[]>("list_duplicate_group_members", { groupId: group.id });
  return { group, members, keeper: members[0], copy: members[1] };
}

afterEach(() => { vi.restoreAllMocks(); });

describe("single duplicate review", () => {
  it("keeps literal POSIX backslashes distinct from nested components", () => {
    expect(sameReviewSource("/A\\B/file", "/A/B/file")).toBe(false);
    expect(sameReviewSource("/A/file\\name", "/A/file/name")).toBe(false);
    expect(sameReviewSource("/A/file\\name", "/A/file\\name")).toBe(true);
    expect(inReviewScope("/A\\B/file", "/A")).toBe(false);
    expect(inReviewScope("/A\\B/file", "/A\\B/")).toBe(true);
    expect(inReviewScope("/A/B/file", "/A\\B")).toBe(false);
    expect(inReviewScope("/A/file", "/A ")).toBe(false);
    expect(inReviewScope("/A/file", "")).toBe(false);
    expect(inReviewScope("/A/file", undefined)).toBe(true);
    expect(inReviewScope("/A/file", "/a")).toBe(false);
    expect(inReviewScope("/A2/file", "/A/")).toBe(false);
    expect(inReviewScope("/A/../other/file", "/A")).toBe(false);
    expect(inReviewScope("/file", "/")).toBe(true);
    expect(inReviewScope("//server/share/file", "/")).toBe(false);
  });

  it("respects drive and UNC share boundaries without accepting relative or device roots", () => {
    expect(inReviewScope("C:\\file", "C:/")).toBe(true);
    expect(inReviewScope("//?/C:/Inbox/file", "C:\\Inbox\\")).toBe(true);
    expect(inReviewScope("C:/Inbox2/file", "C:/Inbox")).toBe(false);
    expect(inReviewScope("D:/file", "C:/")).toBe(false);
    expect(inReviewScope("C:/file", "C:")).toBe(false);
    expect(inReviewScope("//?/UNC/server/share/file", "\\\\server\\share")).toBe(true);
    expect(inReviewScope("\\\\server\\share\\file", "//server/share/")).toBe(true);
    expect(inReviewScope("//server/share2/file", "//server/share")).toBe(false);
    expect(inReviewScope("//server/share/file", "//server")).toBe(false);
    expect(inReviewScope("//./C:/Inbox/file", "C:/Inbox")).toBe(false);
  });

  it("blocks an out-of-scope copy or keeper before capture even in a complete group", async () => {
    const { group, keeper, copy } = await fixture();
    const inside = { ...keeper, pathSnapshot: "/A/keeper" };
    const outside = { ...copy, pathSnapshot: "/A\\B/copy" };
    const members = [inside, outside];
    const latest = vi.spyOn(tauriApi, "getDuplicateGroup").mockResolvedValue(group);
    const capture = vi.spyOn(tauriApi, "captureTransfer");
    for (const [keep, move] of [[inside, outside], [outside, inside]]) {
      await expect(prepareDuplicateCopy(group, members, keep, move, "/A")).rejects.toThrow("duplicate_review_stale");
    }
    expect(latest).not.toHaveBeenCalled();
    expect(capture).not.toHaveBeenCalled();
  });

  it("releases a different captured source before requesting a preview", async () => {
    const { group, keeper, copy } = await fixture();
    const literal = { ...copy, pathSnapshot: "/A\\B/name" };
    vi.spyOn(tauriApi, "getDuplicateGroup").mockResolvedValue(group);
    const capture = vi.spyOn(tauriApi, "captureTransfer").mockResolvedValue([]).mockResolvedValueOnce([
      { id: "wrong", name: "name", path: "/A/B/name", isDirectory: false }
    ]);
    const preview = vi.spyOn(tauriApi, "previewTransfer");
    await expect(prepareDuplicateCopy(group, [keeper, literal], keeper, literal)).rejects.toThrow("duplicate_review_stale");
    expect(preview).not.toHaveBeenCalled();
    expect(capture).toHaveBeenLastCalledWith({ releaseIds: ["wrong"] });
  });

  it("passes the real POSIX parent to Trash preview and releases a rejected ticket", async () => {
    const { group, keeper, copy } = await fixture();
    const literal = { ...copy, pathSnapshot: "/A\\B/file\\name" };
    vi.spyOn(tauriApi, "getDuplicateGroup").mockResolvedValue(group);
    const capture = vi.spyOn(tauriApi, "captureTransfer").mockResolvedValue([]).mockResolvedValueOnce([
      { id: "ticket", name: "file\\name", path: literal.pathSnapshot, isDirectory: false }
    ]);
    const preview = vi.spyOn(tauriApi, "previewTransfer").mockRejectedValue(Error("preview denied"));
    await expect(prepareDuplicateCopy(group, [keeper, literal], keeper, literal)).rejects.toThrow("preview denied");
    expect(preview).toHaveBeenCalledWith({ action: "trash", ticketIds: ["ticket"], destinationDirectory: "/A\\B/" });
    expect(capture).toHaveBeenLastCalledWith({ releaseIds: ["ticket"] });
  });

  it("matches Windows verbatim presentation only for the same drive or share and case", () => {
    expect(sameReviewSource("//?/C:/Inbox/a.txt", "C:\\Inbox\\a.txt")).toBe(true);
    expect(sameReviewSource("//?/UNC/server/share/a.txt", "//server/share/a.txt")).toBe(true);
    expect(sameReviewSource("//?/C:/Inbox/A.txt", "C:/Inbox/a.txt")).toBe(false);
    expect(sameReviewSource("//?/C:/other/../Inbox/a.txt", "C:/Inbox/a.txt")).toBe(false);
    expect(sameReviewSource("//./C:/Inbox/a.txt", "C:/Inbox/a.txt")).toBe(false);
    expect(sameReviewSource("//?/UNC/peer/share/a.txt", "//server/share/a.txt")).toBe(false);
  });

  it("does not promise physical savings for separate copies", async () => {
    const { group } = await fixture();
    expect(group.potentialReclaimableBytes).toBeGreaterThan(0);
    expect(group.exactReclaimableBytes).toBeNull();
    expect(group.reclaimableConfidence).toBe("estimated");
  });

  it("rejects same-file, stale, incomplete and shared physical identities before transfer", async () => {
    const { group, members, keeper, copy } = await fixture();
    const capture = vi.spyOn(tauriApi, "captureTransfer");
    expect(canReviewMember(keeper, [keeper, { ...copy, physicalKey: keeper.physicalKey }])).toBe(false);
    expect(canReviewMember({ ...copy, isHardlinkAlias: true }, members)).toBe(false);
    await expect(prepareDuplicateCopy(group, members, keeper, keeper)).rejects.toThrow("duplicate_review_stale");
    await expect(prepareDuplicateCopy(group, [copy], keeper, copy)).rejects.toThrow("duplicate_review_stale");
    vi.spyOn(tauriApi, "getDuplicateGroup").mockResolvedValue({ ...group, revision: group.revision + 1 });
    await expect(prepareDuplicateCopy(group, members, keeper, copy)).rejects.toThrow("duplicate_review_stale");
    expect(capture).not.toHaveBeenCalled();
  });

  it("previews only the unkept managed ID and releases the ticket on cancellation", async () => {
    const { group, members, keeper, copy } = await fixture();
    vi.spyOn(tauriApi, "getDuplicateGroup").mockResolvedValue(group);
    const capture = vi.spyOn(tauriApi, "captureTransfer").mockImplementation(request => mockInvokeCommand("file_workspace_transfer_capture", { request }));
    const preview = vi.spyOn(tauriApi, "previewTransfer").mockImplementation(request => mockInvokeCommand("file_workspace_transfer_preview", { request }));
    const execute = vi.spyOn(tauriApi, "executeTransfer");
    const plan = await prepareDuplicateCopy(group, members, keeper, copy);
    expect(capture).toHaveBeenCalledWith({ refs: [{ kind: "managed", fileId: copy.fileId }] });
    const source = copy.pathSnapshot.replaceAll("\\", "/");
    expect(preview).toHaveBeenCalledWith({
      action: "trash", ticketIds: [plan.ticketId], destinationDirectory: source.slice(0, source.lastIndexOf("/") + 1),
    });
    expect(plan.copy.fileId).toBe(copy.fileId);
    expect(execute).not.toHaveBeenCalled();
    await tauriApi.captureTransfer({ releaseIds: [plan.ticketId] });
    expect(execute).not.toHaveBeenCalled();
  });
});
