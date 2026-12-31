import { afterEach, describe, expect, it, vi } from "vitest";
import { mockInvokeCommand } from "../src/api/browserMockApi";
import { tauriApi } from "../src/api/tauriApi";
import type { DedupeGroupMember, DedupeGroupPage } from "../src/types/domain";
import { canReviewMember, prepareDuplicateCopy, sameReviewSource } from "../src/views/cleanup/duplicates/DuplicateCopyReview";

async function fixture() {
  const { groups: [group] } = await mockInvokeCommand<DedupeGroupPage>("list_duplicate_groups");
  const members = await mockInvokeCommand<DedupeGroupMember[]>("list_duplicate_group_members", { groupId: group.id });
  return { group, members, keeper: members[0], copy: members[1] };
}

afterEach(() => { vi.restoreAllMocks(); });

describe("single duplicate review", () => {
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
