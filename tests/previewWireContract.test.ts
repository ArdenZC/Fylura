import { describe, expect, it } from "vitest";
import { parsePreviewRepresentationEnvelope, parsePreviewSnapshot } from "../src/api/fileWorkspacePreviewWire";
import type { PreviewMetadata, PreviewRepresentation } from "../src/types/fileWorkspace";

const capabilities = {
  canSearch: true,
  canZoom: true,
  canPlayback: true,
  canSelectText: true,
  canNavigateInternal: true,
  canNavigateSiblings: true,
  canOpenExternal: true,
  canReveal: true,
  canRequestMaterialization: false
};

const metadata: PreviewMetadata = {
  displayName: "sample.txt",
  mediaType: "text/plain",
  extension: "txt",
  sizeBytes: 4,
  modifiedAtEpochMs: 1,
  materialization: "boundary_readable",
  readEligibility: "eligible"
};

const representations: PreviewRepresentation[] = [
  { family: "metadata", metadata },
  { family: "text", text: "text", language: "text" },
  { family: "safe_html", html: "<p>safe</p>" },
  { family: "structured_tree", encodedTree: "{}" },
  { family: "table", encodedTable: "[]" },
  { family: "image", assetToken: "preview-asset-image", mediaType: "image/png" },
  { family: "pdf", assetToken: "preview-asset-pdf", mediaType: "application/pdf", lengthBytes: 2 * 1024 * 1024 },
  { family: "media", assetToken: "preview-asset-media", mediaType: "audio/mpeg", lengthBytes: 300 },
  { family: "folder_summary", encodedSummary: "{}" },
  { family: "archive_tree", encodedTree: "{}" },
  { family: "native_opaque", host: "zen_floating", token: "native-token" }
];

function envelope(representation: PreviewRepresentation) {
  return {
    sourceVersion: "version-1",
    representation,
    completeness: "complete" as const,
    warnings: [
      { kind: "provider_fallback" as const, providerId: "provider-1", reason: "timeout" as const },
      { kind: "metadata_fallback" as const },
      { kind: "terminal_condition" as const, condition: "materialization_required" as const }
    ],
    capabilities
  };
}

describe("W3-01 strict Preview wire", () => {
  it("accepts every Rust representation family with exact fields", () => {
    for (const representation of representations) {
      expect(parsePreviewRepresentationEnvelope(envelope(representation), "zen_floating").representation)
        .toEqual(representation);
    }
  });

  it("rejects unknown families, warnings and fields", () => {
    expect(() => parsePreviewRepresentationEnvelope({
      ...envelope({ family: "text", text: "x", language: null }),
      representation: { family: "future_family", value: "x" }
    }, "zen_floating")).toThrow("preview_representation_family_unknown");
    expect(() => parsePreviewRepresentationEnvelope({
      ...envelope({ family: "text", text: "x", language: null }),
      warnings: [{ kind: "future_warning" }]
    }, "zen_floating")).toThrow("preview_warning_kind_unknown");
    expect(() => parsePreviewRepresentationEnvelope({
      ...envelope({ family: "text", text: "x", language: null }),
      representation: { family: "text", text: "x", language: null, path: "C:\\secret" }
    }, "zen_floating")).toThrow("preview_wire_unknown_or_missing_field");
    expect(() => parsePreviewRepresentationEnvelope({
      ...envelope({ family: "image", assetToken: "C:\\secret", mediaType: "image/png" })
    }, "zen_floating")).toThrow("preview_asset_token_invalid");
    expect(() => parsePreviewRepresentationEnvelope({
      ...envelope({ family: "text", text: "x", language: null }),
      warnings: [{ kind: "provider_fallback", providerId: "provider-1", reason: "materialization_required" }]
    }, "zen_floating")).toThrow("preview_warning_reason_invalid");
    expect(() => parsePreviewRepresentationEnvelope({
      ...envelope({ family: "text", text: "x", language: null }),
      warnings: [{ kind: "terminal_condition", condition: "future_condition" }]
    }, "zen_floating")).toThrow("preview_terminal_condition_invalid");
  });

  it("keeps NativeOpaque host-bound and snapshot outer wire strict", () => {
    expect(() => parsePreviewRepresentationEnvelope(
      envelope({ family: "native_opaque", host: "zen_pinned", token: "native-token" }),
      "zen_floating"
    )).toThrow("preview_native_host_mismatch");
    expect(() => parsePreviewSnapshot({
      previewId: "preview-1",
      sessionId: "preview-1",
      requestId: "request-1",
      source: { kind: "managed", fileId: "file-1" },
      hostKind: "zen_floating",
      state: "idle",
      effectiveCapabilities: capabilities,
      path: "C:\\secret"
    })).toThrow("preview_wire_unknown_or_missing_field");
  });

  it("limits media to local range assets and validated cover pairs", () => {
    const audio = { family: "media" as const, assetToken: "track-token", mediaType: "audio/mpeg", lengthBytes: 1024 };
    const tags = { title: "Test", artist: null, album: null, artwork: "art-token", artworkMime: "image/png" as const };
    const parse = (changes: Record<string, unknown>) => parsePreviewRepresentationEnvelope(
      { ...envelope(audio), representation: { ...audio, ...changes } }, "zen_floating"
    ).representation;
    expect(parse({ tags })).toEqual({ ...audio, tags });
    expect(parse({ lengthBytes: 2 ** 34 })).toEqual({ ...audio, lengthBytes: 2 ** 34 });
    for (const fields of [
      { lengthBytes: 0 }, { lengthBytes: 2 ** 37 + 1 }, { mediaType: "text/html" },
      { path: "external" }, { tags, mediaType: "video/mp4" }, { tags: { ...tags, artwork: null } },
      { tags: { ...tags, artworkMime: "image/svg+xml" } }, { tags: { ...tags, title: "X".repeat(513) } }
    ]) expect(() => parse(fields)).toThrow();
  });

  it("requires a positive PDF length within the frozen range policy", () => {
    for (const lengthBytes of [0, -1, 512 * 1024 * 1024 + 1, Number.MAX_SAFE_INTEGER + 1]) {
      expect(() => parsePreviewRepresentationEnvelope(
        envelope({ family: "pdf", assetToken: "preview-asset-pdf", mediaType: "application/pdf", lengthBytes }),
        "zen_floating"
      )).toThrow("preview_pdf_length_invalid");
    }
    expect(parsePreviewRepresentationEnvelope(
      envelope({ family: "pdf", assetToken: "preview-asset-pdf", mediaType: "application/pdf", lengthBytes: 20 * 1024 * 1024 }),
      "zen_floating"
    ).representation).toEqual({
      family: "pdf",
      assetToken: "preview-asset-pdf",
      mediaType: "application/pdf",
      lengthBytes: 20 * 1024 * 1024
    });
    expect(() => parsePreviewRepresentationEnvelope(
      envelope({ family: "pdf", assetToken: "preview-asset-pdf", mediaType: "application/octet-stream", lengthBytes: 2 * 1024 * 1024 }),
      "zen_floating"
    )).toThrow("preview_pdf_media_type_invalid");
  });
});

describe("Office and original image snapshots at the desktop API boundary", () => {
  const picture = { k: "blip", a: { token: "preview-asset-picture", mime: "image/png" } };
  const office = { pages: [{ k: "", c: [{ k: "p", c: [{ k: "r", c: [{ k: "t", t: "图文" }, picture] }] }] }], styles: [], incomplete: false };
  const image = { family: "image" as const, assetToken: "preview-asset-image", mediaType: "image/png", originalSize: [5100, 300] as [number,number] };
  const snapshot = (value: unknown, hostKind = "zen_floating") => parsePreviewSnapshot({
    previewId: "preview-1", sessionId: "preview-1", requestId: "request-1",
    source: { kind: "managed", fileId: "file-1" }, hostKind, state: "ready",
    effectiveCapabilities: capabilities, sourceVersion: "version-1",
    representation: envelope(value as PreviewRepresentation)
  }).representation?.representation;

  it("keeps the source dimensions and document layout on floating and pinned previews", () => {
    for (const host of ["zen_floating", "zen_pinned"]) {
      expect(snapshot(image, host)).toEqual(image);
      for (const language of ["docx", "xlsx", "pptx"]) {
        const doc = { family: "text", language, text: "图文", office };
        expect(snapshot(doc, host)).toEqual(doc);
      }
    }
  });

  it("keeps picture dimensions bounded and rejects unexpected representations", () => {
    for (const originalSize of [null, [0,1], [1,1,1], [1.5,1], [8193,1], [6000,5000], ["100",100]]) {
      expect(() => snapshot({ ...image, originalSize })).toThrow();
    }
    expect(() => snapshot({ ...image, family: "media" })).toThrow();
    expect(() => snapshot({ ...image, mediaType: "image/svg+xml" })).toThrow();
    expect(() => snapshot({ ...image, sourceDigest: "not-a-wire-field" })).toThrow();
    expect(() => snapshot({ family: "text", language: "txt", text: "x", office })).toThrow();
  });

  it("rejects paths, external content, untrusted fields and unbounded layout recursion", () => {
    const doc = { family: "text", language: "docx", text: "x" };
    let deep: unknown = { k:"p" };
    for (let i = 0; i < 100; i++) deep = { k:"r", c:[deep] };
    for (const node of [
      {k:"script",t:"alert(1)"}, {k:"r",a:{src:"file:///x"}}, {k:"t",t:10}, {k:"r", path:"C:\\file"},
      {k:"blip",a:{token:"https://example.org/test",mime:"image/png"}},
      {k:"blip",a:{token:"preview-asset-x",mime:"image/svg+xml"}}, {k:"blip",a:{token:"preview-asset-x"}},
      {k:"r",a:{token:"preview-asset-x",mime:"image/png"}}, deep
    ]) {
      expect(() => snapshot({...doc, office:{...office,pages:[{k:"",c:[node]}]}})).toThrow();
    }
    expect(() => snapshot({...doc, office:{...office,pages:Array(81).fill({k:""})}})).toThrow();
  });
});
