import {GraphicText} from "./office/graphicText";
import { createPortal } from "react-dom";
import { memo, useContext, useMemo, useRef, useState, type ReactNode } from "react";
import type { OfficeLayout, OfficeNode } from "../../../types/fileWorkspace";
import { OfficePage, OfficeAssets, type AssetSource } from "./office/OfficePage";
import { ChevronLeft, ChevronRight, ChevronsLeft, ChevronsRight, ImageOff, Search } from "lucide-react";
import type { Translator } from "../../../types/ui";
import { useOfficePart } from "./office/useSlideLayout";
import { WordBody, WordBook } from "./office/WordBook";
import { WordPagePicker } from "./office/WordPagePicker";
import { OfficeToolsSlot, PreviewReader } from "./PreviewReader";
import "./officeReading.css";

type OfficeFormat = "docx" | "xlsx" | "pptx";

interface Props {
  format: OfficeFormat;
  layout?: OfficeLayout;
  assets?: AssetSource;
  text: string;
  completeness: string;
  selectable: boolean;
  canSearch: boolean;
  canZoom: boolean;
  zh: boolean;
  t: Translator;
}

// Preview text uses ordinary paragraphs, tabbed table rows and form feeds.
// Always render as text nodes. No document styles, links or XML reach the DOM.
function documentBody(lines: string[]) {
  const elements: ReactNode[] = [];
  for (let index = 0; index < lines.length; ) {
    const start = index;
    const line = lines[index++];
    if (line.endsWith("\t")) {
      while (lines[index]?.endsWith("\t")) index++;
      elements.push(
        <div className="zc-preview-sheet" tabIndex={0} key={start}>
          <table>
            <tbody>
              {lines.slice(start, index).map((row, r) => (
                <tr key={r}>
                  {row
                    .slice(0, -1)
                    .split("\t")
                    .map((cell, c) => (
                      <td key={c}>{cell.trim()}</td>
                    ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    } else if (line.startsWith("# ")) elements.push(<h2 key={start}>{line.slice(2)}</h2>);
    else if (line.startsWith("## ")) elements.push(<h3 key={start}>{line.slice(3)}</h3>);
    else if (line.startsWith("### ")) elements.push(<h4 key={start}>{line.slice(4)}</h4>);
    else if (line.trim()) elements.push(<p key={start}>{line}</p>);
  }
  return elements;
}

function columnName(n: number) {
  let name = "";
  while (n) {
    name = String.fromCharCode(65 + ((n - 1) % 26)) + name;
    n = Math.floor((n - 1) / 26);
  }
  return name;
}

function sheetBody(lines: string[], t: Translator) {
  const rows = new Map<number, Map<number, string>>();
  let width = 0;
  for (const line of lines) {
    const match = /^([A-Z]{1,3})([1-9]\d{0,6})\t(.*)$/s.exec(line);
    if (!match) return <pre className="zc-preview-text-value">{lines.join("\n")}</pre>;
    const col = Array.from(match[1]).reduce((a, c) => a * 26 + c.charCodeAt(0) - 64, 0);
    const row = Number(match[2]);
    const cells = rows.get(row) ?? new Map<number, string>();
    if (cells.has(col)) return <pre className="zc-preview-text-value">{lines.join("\n")}</pre>;
    cells.set(col, match[3].replaceAll("\u2028", "\n"));
    rows.set(row, cells);
    width = Math.max(width, col);
  }
  // Distant cells (e.g. XFD1048576) never allocate an enormous empty grid.
  const sparse = width > 64 || width * rows.size > 6000;
  const headers = sparse
    ? [t("previewOfficeCell"), t("previewOfficeValue")]
    : ["", ...Array.from({ length: width }, (_, i) => columnName(i + 1))];
  return (
    <div className="zc-preview-sheet" tabIndex={0}>
      <table>
        <thead>
          <tr>
            {headers.map((h) => (
              <th key={h} scope="col">
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {sparse
            ? lines.map((line, i) => {
                const [cell, value] = line.split("\t");
                return (
                  <tr key={i}>
                    <th scope="row">{cell}</th>
                    <td>{value}</td>
                  </tr>
                );
              })
            : Array.from(rows, ([row, cells]) => (
                <tr key={row}>
                  <th scope="row">{row}</th>
                  {Array.from({ length: width }, (_, i) => (
                    <td key={i}>{cells.get(i + 1)}</td>
                  ))}
                </tr>
              ))}
        </tbody>
      </table>
    </div>
  );
}

// Explain a known limitation on the displayed page. Retain the incomplete
// indicator even if a different part of the document caused it.
function layoutNote(page: OfficeNode, segmented: boolean, t: Translator) {
  let missing = false, hidden = false, reconstructed = false;
  function visit(node: OfficeNode) {
    if (node.k === "blip" && !node.a?.token && !node.c?.some(n => n.k === "vector")) missing = true;
    if (node.k === "chart" && node.a?.state === "hiddenSource") hidden = true;
    if (node.k === "diagram" && node.c?.some(n => n.k === "item") &&
        !node.c.some(n => n.k === "sp" || n.k === "cxnSp")) reconstructed = true;
    node.c?.forEach(visit);
  }
  visit(page);
  const notes = [];
  if (missing) notes.push(t("previewOfficePictureUnavailable"));
  if (hidden) notes.push(t("previewChartHiddenData"));
  if (reconstructed) notes.push(t("previewOfficeDiagramApprox"));
  if (segmented) notes.push(t("previewOfficeWordSections"));
  return { text: notes.join(" ") || t("previewOfficeMissing"), missing };
}

// Building hundreds of fallback paragraphs or spreadsheet cells is wasted
// work when the graphical layout succeeds. Only mount this tree on demand.
const OfficeText = memo(function OfficeText({ lines, format, t }: { lines: string[]; format: OfficeFormat; t: Translator }) {
  if (!lines.length) return <p>{t("previewOfficeEmpty")}</p>;
  if (format === "xlsx") return sheetBody(lines, t);
  if (format === "pptx")
    return (
      <div className="zc-office-slide">
        <h2>{lines[0]}</h2>
        {lines.slice(1).map((line, i) => (
          <p key={i}>{line}</p>
        ))}
      </div>
    );
  return <div className="zc-office-document">{documentBody(lines)}</div>;
});

export function OfficeReadingView({
  format,
  text,
  layout,
  assets,
  completeness,
  selectable,
  canSearch,
  canZoom,
  zh,
  t,
}: Props) {
  const [requested, setIndex] = useState(0);
  const host = useRef<HTMLElement>(null);
  const picker = useRef<HTMLSelectElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const header = useContext(OfficeToolsSlot);
  const [open, setOpen] = useState(false);
  const [plain, setPlain] = useState(false);
  const sheets = format === "xlsx";
  const slides = format === "pptx";
  const pages = useMemo(
    () =>
      (format === "docx" ? [text] : text.split("\f")).map((unit) => {
        const lines = unit.split("\n").filter((line) => line.length > 0);
        const label = sheets && /^\[.*\]$/.test(lines[0] ?? "") ? lines.shift()!.slice(1, -1) : "";
        return { lines, label };
      }),
    [text, sheets, format]
  );
  const wordParts = format === "docx" ? layout?.wordTokens : undefined;
  const tokens = slides ? layout?.slideTokens : wordParts;
  const count = tokens?.length ?? pages.length;
  const index = Math.min(requested, count - 1);
  const { part, displayed, holding, showProgress, pending, failed, retry, assets: pictureSource, read } =
    useOfficePart(format, tokens, index, assets);
  const opening = useMemo(() => ({ office: layout, text, partial: completeness !== "complete" }), [layout, text, completeness]);
  const remote = !!tokens && displayed > 0;
  const current = remote ? part?.office : layout;
  const position = tokens ? 0 : displayed;
  const partial = remote ? !!part?.partial : completeness !== "complete";
  const lines = useMemo(
    () => remote ? (part?.text ?? "").split("\n").filter(Boolean) : pages[displayed].lines,
    [remote, part, pages, displayed]
  );
  const name = t(wordParts ? "previewWordPart" : sheets ? "previewOfficeSheet" : "previewOfficeSlide");
  const previous = t(wordParts ? "previewWordPartPrevious" : "previewOfficePrevious");
  const next = t(wordParts ? "previewWordPartNext" : "previewOfficeNext");
  const find = t(wordParts ? "previewWordPartTools" : "previewOfficeTools");
  const plus = !tokens && partial;
  const counter = (index + 1) + " / " + count + (plus ? "+" : "");
  // Keep the native page selector, but build its (up to 512) options only
  // once per directory, not on every pending, ready or find transition.
  const directory = useMemo(() => {
    if (!sheets && !slides && !wordParts) return;
    const partName = wordParts && t("previewWordPartNumber").replace("{count}", String(count));
    const labels = (tokens ?? pages).map((_, i) =>
      partName ? partName.replace("{index}", String(i + 1))
        : slides ? (i + 1) + " / " + count + (plus ? "+" : "")
        : pages[i].label || name + " " + (i + 1)
    );
    return { labels, options: labels.map((label, i) => <option key={i} value={i}>{label}</option>) };
  }, [tokens, pages, wordParts, t, count, sheets, slides, plus, name]);
  const available = current?.pages[position];
  const hasLayout = available && !((slides || wordParts) && available.a?.type === "textOnly");
  const visual = !plain && hasLayout && current;
  const content = <OfficeText lines={lines} format={format} t={t} />;

  const mode = visual
    ? t("previewOfficeLayout")
    : t(sheets ? "previewOfficeExcel" : slides ? "previewOfficePowerPoint" : "previewOfficeWord");
  const detail = useMemo(
    () => visual && visual.incomplete && available ? layoutNote(available, !!wordParts, t) : undefined,
    [visual, available, wordParts, t]
  );
  const note = detail?.text ?? t(visual ? "previewOfficeApprox" : "previewOfficeOmitted");
  const navigation = directory && (
    <>
      <div className="zc-office-pages">
        <button
          type="button"
          disabled={!index}
          onClick={() => setIndex(index - 1)}
          aria-label={previous}
          title={previous}
        >
          {wordParts ? <ChevronsLeft size={15} /> : <ChevronLeft size={15} />}
        </button>
        <select
          ref={picker}
          data-word-part={wordParts ? true : undefined}
          aria-label={name}
          title={name + " · " + directory.labels[index]}
          value={index}
          onChange={(event) => setIndex(Number(event.currentTarget.value))}
        >
          {directory.options}
        </select>
        {sheets && <span aria-hidden="true">{counter}</span>}
        <button
          type="button"
          disabled={index >= count - 1}
          onClick={() => setIndex(index + 1)}
          aria-label={next}
          title={next}
        >
          {wordParts ? <ChevronsRight size={15} /> : <ChevronRight size={15} />}
        </button>
      </div>
      <span className="sr-only" aria-live="polite" aria-atomic="true">
        {wordParts ? directory.labels[index] : name + " " + counter} {sheets && pages[index].label}
      </span>
    </>
  );
  const tools = (
    <div className="zc-office-tools">
      {format === "docx" && !wordParts && visual && <WordPagePicker host={host} page={visual.pages[0]} t={t} />}
      {(sheets || slides) && navigation}
      {(pending && !holding) || failed ? null : current && hasLayout ? (
        <button
          type="button"
          className="zc-office-mode"
          disabled={pending}
          aria-pressed={!!visual}
          aria-label={mode + " · " + note}
          title={note + " · " + t("previewOfficeSwitch")}
          onClick={() => setPlain(!plain)}
        >
          {visual ? t("previewOfficeLayout") : t("previewOfficePlain")}
          {detail?.missing ? (
            <span className="zc-office-missing-picture">
              <ImageOff size={14} aria-hidden="true" />
              <span>{t("previewOfficeMissingPicture")}</span>
            </span>
          ) : detail ? " *" : ""}
        </button>
      ) : (
        <span className="zc-office-mode" title={note}>
          {t("previewOfficePlain")}
        </span>
      )}
      {partial && (
        <span data-preview-partial="true" title={t("previewPartialContent")}>
          {t("previewPartialContent")}
        </span>
      )}
      {(canSearch || canZoom) && (
        <button
          type="button"
          ref={trigger}
          aria-expanded={open}
          className="zc-quick-preview-action"
          data-office-find={canSearch || undefined}
          aria-label={find}
          title={find + " (Ctrl+F)"}
          onClick={() => setOpen(!open)}
        >
          <Search size={15} aria-hidden="true" />
        </button>
      )}
    </div>
  );
  const page = visual ? (
    <GraphicText.Provider value={t}>
      <OfficePage layout={visual} index={position} lines={lines} format={format} fallback={content} />
    </GraphicText.Provider>
  ) : (
    content
  );
  function dismiss() {
    setOpen(false);
    trigger.current?.focus();
  }
  const viewport = (
      <OfficeAssets
        key={JSON.stringify([assets?.previewId, assets?.requestId, assets?.sourceVersion])}
        value={pictureSource}
        layout={current}
        pauseSlides={slides && holding}
      >
        <div
          key={displayed + "-" + !!visual}
          className="zc-office-page"
          tabIndex={0}
          aria-busy={pending || undefined}
          inert={holding || undefined}
        >
          {(pending && !holding) || failed ? (
            <div className="zc-slide-state" role="status" aria-live="polite">
              {pending ? t("previewLoading") : t(wordParts ? "previewWordPartUnavailable" : "previewSlideUnavailable")}
              {failed && (
                <button type="button" onClick={() => {
                  picker.current?.focus();
                  retry();
                }}>
                  {t(wordParts ? "previewWordPartRetry" : "previewSlideRetry")}
                </button>
              )}
            </div>
          ) : wordParts ? (
            <WordBody>{page}</WordBody>
          ) : canSearch || canZoom ? (
            <PreviewReader
              compact={{
                open,
                dismiss,
              }}
              canSearch={canSearch}
              canZoom={canZoom}
              zh={zh}
              t={t}
            >
              {page}
            </PreviewReader>
          ) : (
            page
          )}
        </div>
      </OfficeAssets>
  );
  return (
    <article
      ref={host}
      className="zc-preview-representation zc-office-reading"
      data-preview-office={format}
      data-preview-representation="text"
      data-preview-selectable={selectable}
      data-preview-completeness={partial ? "partial" : "complete"}
      data-slide-loading={(slides && pending) || undefined}
      data-word-loading={(wordParts && pending) || undefined}
      data-word-part-index={wordParts && (!pending || holding) && !failed ? displayed : undefined}
      data-preview-degraded="true"
      aria-label={mode + " · " + note}
    >
      {header ? createPortal(tools, header) : header === undefined ? tools : null}
      {showProgress && (
        <span role="status" className="zc-office-loading-note">{t("previewLoading")}</span>
      )}
      {wordParts ? (
        <WordBook
          {...{ host, plain, navigation, open, dismiss, canSearch, canZoom, zh, t }}
          source={{ tokens: wordParts, read, opening, current: failed ? undefined : remote ? part : opening, displayed, pending }}
          visual={visual || undefined}
          navigate={setIndex}
        >
          {viewport}
        </WordBook>
      ) : viewport}
    </article>
  );
}
