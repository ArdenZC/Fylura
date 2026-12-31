import { expect, it } from "vitest";
import { cellText, createSheetCellText } from "../src/views/fileLibrary/preview/office/sheetFormats";

it("selects the currency section by sign and checks magnitude on every cell", () => {
  const text = createSheetCellText(false);
  const code = '[$¥-804]#,##0.00;[Red]("¥"#,##0.00);"-"';
  const values = ["-1234.5", "1000000000000000", "0", "2345", "-1e15", "-0", "-5"];
  expect(values.map((v) => text(v, "n", code))).toEqual([
    "(¥1,234.50)", "1000000000000000", "¥0.00", "¥2,345.00", "-1e15", "¥0.00", "(¥5.00)",
  ]);
  expect(text("-12", "n", "0.0")).toBe("-12.0");
  expect(text("-12", "n", "0.0;")).toBe("-12");
  expect(text("12", "n", "0.0;")).toBe("12.0");
});

it("keeps each sheet's calendar and each cell's time independent", () => {
  const early = createSheetCellText(false);
  const late = createSheetCellText(true);
  const code = "yyyy-mm-dd h:mm:ss";
  expect(early("59", "n", code)).toBe("1900-02-28 00:00:00");
  expect(late("0", "n", code)).toBe("1904-01-01 00:00:00");
  expect(early("60.5", "n", code)).toBe("1900-02-29 12:00:00");
  expect(late("60.25", "n", code)).toBe("1904-03-01 06:00:00");
  expect(early("61", undefined, code)).toBe("1900-03-01 00:00:00");
  expect(early("-1", "n", code)).toBe("-1");
  expect(early("2958466", "n", code)).toBe("2958466");
  expect(early("1.5", "n", "[h]:mm:ss")).toBe("36:00:00");
  expect(early("0.25", "n", "[h]:mm:ss")).toBe("6:00:00");
  expect(early("2958466", "n", "[h]:mm:ss")).toBe("2958466");
});

it("preserves literal values, booleans and unsupported formats alongside formatted numbers", () => {
  const text = createSheetCellText(false);
  expect(text("0.5", "n", "0%")).toBe("50%");
  expect(text("0012", "s", "0%")).toBe("0012");
  expect(text("0", "b", "0%")).toBe("FALSE");
  expect(text("1", "b", "0%")).toBe("TRUE");
  expect(text("=1+2", "n", "0%")).toBe("=1+2");
  expect(text(undefined, "n", "0%")).toBeUndefined();
  const long = "0".repeat(28) + "2";
  expect(text(long, "n", "0%")).toBe(long);
  for (const code of ["[>10]0.0", "0.0000000", "0.00)", "General"]) {
    expect(text("0005", "n", code)).toBe("0005");
    expect(text("0012", "n", code)).toBe("0012");
  }
  expect(text("0.25", "n", "0%")).toBe("25%");
  expect(cellText("0.25", "n", "0%", false)).toBe("25%");
});
