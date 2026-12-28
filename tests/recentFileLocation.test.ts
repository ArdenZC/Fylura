import { expect, it } from "vitest";
import { recentFileParent, recentFolderLabel } from "../src/utils/recentFileLocation";

it.each([
  ["D:\\note.txt", "D:\\"],
  ["e:/note.txt", "e:/"],
  ["\\\\?\\C:\\note.txt", "\\\\?\\C:\\"],
  ["C:\\Users\\Alice\\École\\note.txt", "C:\\Users\\Alice\\École"],
  ["\\\\server\\share\\note.txt", "\\\\server\\share"],
  ["//server/share/directory/note.txt", "//server/share/directory"],
  ["/note.txt", "/"],
  ["/Users/Alice/name\\part.txt", "/Users/Alice"],
  ["/Users/Alice/资料/note.txt", "/Users/Alice/资料"]
])("preserves the original parent routing hint for %s", (file, parent) => {
  expect(recentFileParent(file)).toBe(parent);
});

it.each(["", "note.txt", "D:note.txt", "folder/note.txt", "/", "D:\\", "\\\\server\\share", "/a\0b"])(
  "does not issue a folder hint for %j", file => expect(recentFileParent(file)).toBeNull()
);

it.each([44, 56])("shows unambiguous root labels and retains compact home labels at %i characters", length => {
  expect(recentFolderLabel("C:/note.txt", length)).toBe("C:\\");
  expect(recentFolderLabel("/note.txt", length)).toBe("/");
  expect(recentFolderLabel("/Users/Alice/Docs/Today/note.txt", length)).toBe("Docs / Today");
});
