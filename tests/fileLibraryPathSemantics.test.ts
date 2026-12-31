import { describe, expect, it } from "vitest";
import {
  browsePathCrumbs,
  fileLibraryPathCrumbs,
  appendFileLibraryPathSegments,
  isFileLibraryPathWithinRoot,
  mostSpecificFileLibraryRoot,
  normalizeFileLibraryPath,
  mutationRefreshKey,
  sameFileLibraryPath
} from "../src/views/fileLibrary/pathSemantics";

describe("File Library absolute path semantics", () => {
  it("allows Browse Up from a typed canonical drive path without leaking its namespace into labels", () => {
    const parent = "\\\\?\\F:\\资料 文件";
    const crumbs = browsePathCrumbs("//?/F:/资料 文件/子目录/", "windows");
    expect(crumbs).toEqual([
      { label: "F:", path: "\\\\?\\F:\\" },
      { label: "资料 文件", path: parent },
      { label: "子目录", path: parent + "\\子目录" }
    ]);
    expect(browsePathCrumbs(parent, "windows").at(-2)?.path).toBe("\\\\?\\F:\\");
    expect(browsePathCrumbs("\\\\?\\F:\\", "windows").at(-2)).toBeUndefined();
    expect(normalizeFileLibraryPath(parent, "windows")).toBeNull();
  });

  it("stops at the UNC share, rejects ambiguous and device paths and preserves POSIX travel", () => {
    expect(browsePathCrumbs("\\\\?\\UNC\\nas\\Share\\leaf", "windows")).toEqual([
      { label: "\\\\nas\\Share", path: "\\\\?\\UNC\\nas\\Share\\" },
      { label: "leaf", path: "\\\\?\\UNC\\nas\\Share\\leaf" }
    ]);
    expect(browsePathCrumbs("//?/unc/nas/Share", "windows").at(-2)).toBeUndefined();
    for (const hint of ["//?/C:/a/../b", "//?/UNC/nas", "//?/GLOBALROOT/Device", "//./PhysicalDrive0", "relative"]) {
      expect(browsePathCrumbs(hint, "windows")).toEqual([]);
    }
    expect(browsePathCrumbs("/Users/Example", "posix").at(-2)?.path).toBe("/Users");
  });

  it("routes Windows paste and Restore updates without admitting device paths", () => {
    expect(mutationRefreshKey("//?/d:/Q01/child/", "windows")).toBe(mutationRefreshKey("D:\\Q01\\child", "windows"));
    expect(mutationRefreshKey("\\\\?\\UNC\\nas\\docs\\A", "windows")).toBe(mutationRefreshKey("//nas/docs/A", "windows"));
    expect(mutationRefreshKey("//?/GLOBALROOT/Device", "windows")).toBeNull();
    expect(mutationRefreshKey("//?/D:/Q01/../child", "windows")).toBeNull();
    expect(mutationRefreshKey("//?/D:/Q01/child", "windows")).not.toBe(mutationRefreshKey("D:/Q01/Child", "windows"));
    expect(normalizeFileLibraryPath("//?/D:/Q01/child", "windows")).toBeNull();
  });

  it("preserves drive, UNC share, POSIX and mounted-volume roots in breadcrumbs", () => {
    expect(fileLibraryPathCrumbs("C:\\Users\\Example\\Documents", "windows")).toEqual([
      { label: "C:", path: "C:\\" },
      { label: "Users", path: "C:\\Users" },
      { label: "Example", path: "C:\\Users\\Example" },
      { label: "Documents", path: "C:\\Users\\Example\\Documents" }
    ]);
    expect(fileLibraryPathCrumbs("D:\\Projects\\Fylura", "windows").map(({ path }) => path)).toEqual([
      "D:\\", "D:\\Projects", "D:\\Projects\\Fylura"
    ]);
    expect(fileLibraryPathCrumbs("\\\\NAS\\Share\\Projects", "windows")).toEqual([
      { label: "\\\\NAS\\Share", path: "\\\\NAS\\Share\\" },
      { label: "Projects", path: "\\\\NAS\\Share\\Projects" }
    ]);
    expect(fileLibraryPathCrumbs("/Users/example/Documents", "posix").map(({ path }) => path)).toEqual([
      "/", "/Users", "/Users/example", "/Users/example/Documents"
    ]);
    expect(fileLibraryPathCrumbs("/Volumes/ExternalSSD/Projects", "posix").at(-1)?.path)
      .toBe("/Volumes/ExternalSSD/Projects");
    expect(fileLibraryPathCrumbs("C:\\", "windows")).toEqual([{ label: "C:", path: "C:\\" }]);
    expect(fileLibraryPathCrumbs("/", "posix")).toEqual([{ label: "/", path: "/" }]);
  });

  it("preserves Unicode, spaces and punctuation and declines ambiguous paths", () => {
    expect(fileLibraryPathCrumbs("D:\\资料 文件\\报告 (2026)\\最终版.txt", "windows").at(-1)).toEqual({
      label: "最终版.txt",
      path: "D:\\资料 文件\\报告 (2026)\\最终版.txt"
    });
    expect(fileLibraryPathCrumbs("/Users/例子/我的 文件/报告 (最终).txt", "posix").at(-1)?.path)
      .toBe("/Users/例子/我的 文件/报告 (最终).txt");
    expect(fileLibraryPathCrumbs("Documents/Example", "posix")).toEqual([]);
    expect(fileLibraryPathCrumbs("C:\\Users\\..\\Windows", "windows")).toEqual([]);
    expect(fileLibraryPathCrumbs("\\\\?\\C:\\Projects\\report.txt", "windows")).toEqual([]);
    expect(fileLibraryPathCrumbs("\\\\.\\PhysicalDrive0", "windows")).toEqual([]);
    expect(normalizeFileLibraryPath("C:relative\\folder", "windows")).toBeNull();
    expect(appendFileLibraryPathSegments("\\\\NAS\\Share\\Projects", ["新 项目"], "windows"))
      .toBe("\\\\NAS\\Share\\Projects\\新 项目");
    expect(appendFileLibraryPathSegments("/Volumes/ExternalSSD", ["Projects", ".."], "posix")).toBeNull();
  });

  it("matches roots on component boundaries and keeps case-sensitive paths distinct", () => {
    expect(isFileLibraryPathWithinRoot("C:\\Projects\\Fylura", "C:\\Projects", "windows")).toBe(true);
    expect(isFileLibraryPathWithinRoot("C:\\Projects2\\Fylura", "C:\\Projects", "windows")).toBe(false);
    expect(isFileLibraryPathWithinRoot("\\\\NAS\\Share\\Projects", "\\\\NAS\\Share", "windows")).toBe(true);
    expect(isFileLibraryPathWithinRoot("\\\\NAS\\Other\\Projects", "\\\\NAS\\Share", "windows")).toBe(false);
    expect(sameFileLibraryPath("C:/Users/Photo", "c:\\Users\\Photo\\", "windows")).toBe(true);
    expect(sameFileLibraryPath("C:\\Users\\Photo", "C:\\Users\\photo", "windows")).toBe(false);
    expect(sameFileLibraryPath("/Volumes/Disk/Photo", "/Volumes/Disk/photo", "posix")).toBe(false);
  });

  it("selects the deepest known mount and preserves zero or unknown capacity", () => {
    const volumes = [
      { id: "system", path: "C:\\", availableBytes: 128 * 1024 ** 3 },
      { id: "data", path: "D:\\", availableBytes: 480 * 1024 ** 3 },
      { id: "empty", path: "E:\\", availableBytes: 0 }
    ];
    expect(mostSpecificFileLibraryRoot("E:\\Projects\\Fylura", volumes, "windows")).toBe(volumes[2]);

    const nestedMounts = [
      { id: "root", path: "/", availableBytes: 100 },
      { id: "external", path: "/Volumes/ExternalSSD", availableBytes: 0 },
      { id: "network", path: "/Volumes/ExternalSSD/Shared", availableBytes: null }
    ];
    expect(mostSpecificFileLibraryRoot("/Volumes/ExternalSSD/Projects", nestedMounts, "posix")).toBe(nestedMounts[1]);
    expect(mostSpecificFileLibraryRoot("/Volumes/ExternalSSD/Shared/Project", nestedMounts, "posix")).toBe(nestedMounts[2]);
    expect(mostSpecificFileLibraryRoot("/unknown/place", [], "posix")).toBeNull();
    expect(mostSpecificFileLibraryRoot("/Volumes/externalssd/Projects", nestedMounts, "posix")).toBeNull();
    expect(mostSpecificFileLibraryRoot("/Volumes/ExternalSSD", [
      { id: "one", path: "/Volumes/ExternalSSD" },
      { id: "two", path: "/Volumes/ExternalSSD/" }
    ], "posix")).toBeNull();
  });
});
