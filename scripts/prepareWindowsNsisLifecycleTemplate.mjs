import fs from "node:fs";
import path from "node:path";
import {
  buildFyluraNsisTemplate as buildBaseFyluraNsisTemplate,
  cleanWindowsNsisTemplate,
  generatedTemplatePath,
  TAURI_NSIS_UPSTREAM_BLOB_SHA,
  upstreamTemplatePath,
} from "./prepareWindowsNsisTemplate.mjs";
import { hardenWindowsNsisGeneratedMetadata } from "./hardenWindowsNsisGeneratedMetadata.mjs";
import { finalizeWindowsNsisLifecycleOrchestration } from "./finalizeWindowsNsisLifecycleOrchestration.mjs";
import { relocateWindowsNsisInstallerHooks } from "./relocateWindowsNsisInstallerHooks.mjs";

export {
  cleanWindowsNsisTemplate,
  generatedTemplatePath,
  TAURI_NSIS_UPSTREAM_BLOB_SHA,
  upstreamTemplatePath,
};

export function buildFyluraNsisTemplate(upstream) {
  const structural = buildBaseFyluraNsisTemplate(upstream);
  const metadataHardened = hardenWindowsNsisGeneratedMetadata(structural);
  const finalized = finalizeWindowsNsisLifecycleOrchestration(metadataHardened);
  return relocateWindowsNsisInstallerHooks(finalized);
}

// Check the rendered binary loop, where both Cargo and sidecar targets appear.
export function assertSingleShellHelper(installer) {
  const helper = "fylura-shell-menu-helper.exe";
  const copies = [...installer.matchAll(/^\s*File\s+\/a\s+"\/oname=([^"]+)"\s+"([^"]+)"/gimu)]
    .filter(([, destination]) => destination.toLowerCase() === helper);
  if (copies.length !== 1 || path.win32.basename(copies[0][2]).toLowerCase() !== helper) {
    throw new Error("Expected exactly one Cargo-built fylura-shell-menu-helper.exe in the NSIS installer.");
  }
}

export function prepareWindowsNsisTemplate() {
  const upstream = fs.readFileSync(upstreamTemplatePath, "utf8");
  const output = buildFyluraNsisTemplate(upstream);
  fs.mkdirSync(path.dirname(generatedTemplatePath), { recursive: true });
  fs.writeFileSync(generatedTemplatePath, output, "utf8");
  return generatedTemplatePath;
}
