import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
  type RefObject
} from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown, ChevronRight, FolderSearch, HardDrive, Info, Search, SlidersHorizontal, Sparkles, X, type LucideIcon } from "lucide-react";
import { cn, focusSurface, focusVisibleState, selectedFocusSurface, selectedFocusVisibleState, selectedSurface } from "../../../utils/tw";
import { playOverlayEnter, playOverlayExit, prefersReducedMotion } from "../../../utils/motion";
import { switchThumb, switchTrack } from "../../../components/ui/Switch";
import "../settingsV340.css";

const sectionIcons: Partial<Record<string, LucideIcon>> = {
  "settings-general": SlidersHorizontal,
  "settings-search": Search,
  "settings-files": FolderSearch,
  "settings-ai": Sparkles,
  "settings-storage": HardDrive,
  "settings-advanced": Info
};

export type SettingsSectionOption = {
  id: string;
  label: string;
  /** 一级分组下包含的原分区 id；不填时就是自身的 id */
  memberIds?: string[];
};

export type SettingsSearchResult = {
  sectionId: string;
  sectionLabel: string;
  title: string;
  description?: string;
  targetId?: string;
};

type SectionChangeOptions = {
  focusContent?: boolean;
  revealContent?: boolean;
  alignSection?: boolean;
};

export function scrollSettingsSectionIntoView(
  container: HTMLElement | null,
  sectionId: string,
  options: SectionChangeOptions = {}
) {
  if (!container) return null;
  container.removeAttribute("data-settings-first-frame");
  const anchor = container.querySelector<HTMLElement>(`[id="${sectionId}"]`);
  if (!anchor) return null;
  const target = anchor.closest("[data-settings-select-control]")?.querySelector<HTMLElement>("[data-settings-select-trigger]") ?? anchor;
  const section = target.closest<HTMLElement>("[data-settings-section-content]") ?? target;
  const disclosure = target.querySelector<HTMLDetailsElement>(":scope > details[data-settings-progressive-disclosure]")
    ?? target.closest<HTMLDetailsElement>("details");
  if (disclosure && (options.revealContent || !disclosure.open)) disclosure.open = true;
  const heading = section.querySelector<HTMLElement>("[data-settings-section-heading]");
  const sectionTarget = target === section;
  const alignSection = sectionTarget || options.alignSection;
  const visibleTarget = alignSection ? section : target;
  if (options.focusContent !== false) {
    const focusableTarget = !sectionTarget && target.getAttribute("role") === "radiogroup"
      ? (target.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]') ?? target)
      : (sectionTarget ? heading ?? target : target);
    focusableTarget.focus({ preventScroll: true });
  }
  const containerRect = container.getBoundingClientRect();
  const targetRect = visibleTarget.getBoundingClientRect();
  const topOffset = alignSection ? 20 : 80;
  if (targetRect.top < containerRect.top + 32 || targetRect.bottom > containerRect.bottom - 24 || (alignSection && targetRect.top > containerRect.top + 96)) {
    container.scrollTop += targetRect.top - containerRect.top - topOffset;
  }
  return { section, heading };
}

export function centerSettingsNavItem(nav: HTMLElement | null, item: HTMLElement | null) {
  if (!nav || !item || nav.scrollWidth <= nav.clientWidth) return;
  const target = item.offsetLeft - (nav.clientWidth - item.offsetWidth) / 2;
  nav.scrollLeft = Math.max(0, Math.min(target, nav.scrollWidth - nav.clientWidth));
}

const settingsControl = cn(
  "min-h-[var(--zc-control-height-current)] rounded-[var(--zc-radius-control)] border border-[var(--zc-control-border)] bg-[var(--zc-surface)] px-3 text-sm text-[var(--zc-text-primary)]",
  "transition-[background,border-color,box-shadow,color] duration-[var(--zc-duration-fast)] ease-[var(--zc-ease-standard)]",
  "hover:border-[var(--zc-control-border-hover)] focus:border-[var(--zc-focus)] focus:bg-[var(--zc-surface)] focus:shadow-none",
  focusVisibleState,
  "disabled:cursor-not-allowed disabled:border-[var(--zc-control-border)] disabled:bg-[var(--zc-surface-subtle)] disabled:text-[var(--zc-text-disabled)] disabled:opacity-70"
);

export const settingsField = settingsControl;
export const settingsSelect = settingsControl;

function normalizedSearchText(value: string | null | undefined) {
  return value?.trim().toLocaleLowerCase() ?? "";
}

function settingsSearchElementText(element: HTMLElement) {
  const label = element.getAttribute("data-settings-search-label") ?? "";
  const description = element.getAttribute("data-settings-search-description") ?? "";
  const keywords = element.getAttribute("data-settings-search-keywords") ?? "";
  return normalizedSearchText(`${label} ${description} ${keywords}`);
}

function settingsSearchTargetId(element: HTMLElement) {
  if (element.matches('button[id], input[id], select[id], textarea[id], [role="radiogroup"][id]') && element.id) return element.id;
  const nestedControl = element.querySelector<HTMLElement>("[data-settings-select-trigger]")
    ?? element.querySelector<HTMLElement>('button[id], input[id], select[id], textarea[id], [role="radiogroup"][id]');
  return nestedControl?.id || element.id || undefined;
}

export function collectSettingsSearchResults(
  container: HTMLElement | null,
  sections: readonly SettingsSectionOption[],
  query: string
): SettingsSearchResult[] {
  const term = normalizedSearchText(query);
  if (!container || !term) return [];

  const results: SettingsSearchResult[] = [];
  for (const sectionOption of sections) {
    for (const memberId of sectionOption.memberIds ?? [sectionOption.id]) {
      const section = container.querySelector<HTMLElement>(`#${memberId}`);
      if (!section) continue;
      const sectionTitle = section.getAttribute("data-settings-search-label") ?? sectionOption.label;
      const sectionDescription = section.getAttribute("data-settings-search-description") ?? undefined;
      const sectionMatches = normalizedSearchText(`${sectionTitle} ${sectionDescription ?? ""}`).includes(term);
      const candidates = [...section.querySelectorAll<HTMLElement>("[data-settings-search-label]")]
        .filter((element) => element !== section)
        .filter((element) => settingsSearchElementText(element).includes(term))
        .sort((left, right) => {
          const leftLabelMatch = normalizedSearchText(left.getAttribute("data-settings-search-label")).includes(term);
          const rightLabelMatch = normalizedSearchText(right.getAttribute("data-settings-search-label")).includes(term);
          return Number(rightLabelMatch) - Number(leftLabelMatch);
        });

      if (sectionMatches) {
        results.push({
          sectionId: sectionOption.id,
          sectionLabel: sectionOption.label,
          title: sectionTitle,
          description: sectionDescription,
          targetId: `${memberId}-heading`
        });
      }
      for (const candidate of candidates) {
        const title = candidate.getAttribute("data-settings-search-label") ?? sectionTitle;
        const description = candidate.getAttribute("data-settings-search-description") ?? undefined;
        results.push({
          sectionId: sectionOption.id,
          sectionLabel: sectionOption.label,
          title,
          description,
          targetId: settingsSearchTargetId(candidate) ?? `${memberId}-heading`
        });
      }
    }
  }
  return results;
}

export type SettingsSearchCopy = {
  label: string;
  placeholder: string;
  clearLabel: string;
  escHint: string;
  title: string;
  summary: (sections: number, items: number) => string;
  resultLead: (count: number, sections: number) => string;
  noMatch: (query: string) => string;
  suggestionsLabel: string;
  suggestions: string[];
  itemCount: (count: number) => string;
};

type SettingsPageContextValue = {
  activeSectionId: string;
  /** 当前一级分组下所有可见分区的 id（顺序即渲染顺序） */
  activeSectionIds: readonly string[];
  counts: Record<string, number>;
  itemCount: (count: number) => string;
};

const SettingsPageContext = createContext<SettingsPageContextValue | null>(null);

const settingsItemSelector = "[data-settings-row], [data-settings-item]";

function containsSettingsItem(node: Node) {
  return node instanceof Element && (node.matches(settingsItemSelector) || !!node.querySelector(settingsItemSelector));
}

function sameCounts(left: Record<string, number>, right: Record<string, number>) {
  const leftKeys = Object.keys(left);
  const rightKeys = Object.keys(right);
  if (leftKeys.length !== rightKeys.length) return false;
  return leftKeys.every((key) => left[key] === right[key]);
}

function settingsHighlightedText(text: string, query: string) {
  const term = query.trim();
  if (!term) return text;
  const index = text.toLocaleLowerCase().indexOf(term.toLocaleLowerCase());
  if (index < 0) return text;
  return (
    <>
      {text.slice(0, index)}
      <mark>{text.slice(index, index + term.length)}</mark>
      {text.slice(index + term.length)}
    </>
  );
}

export function SettingsSearchField({
  value,
  onChange,
  onEnter,
  onArrowDown,
  onEscape,
  onClear,
  label,
  placeholder,
  clearLabel,
  inputRef
}: {
  value: string;
  onChange: (value: string) => void;
  onEnter?: () => void;
  onArrowDown?: () => void;
  onEscape?: () => void;
  onClear: () => void;
  label: string;
  placeholder: string;
  clearLabel: string;
  inputRef?: RefObject<HTMLInputElement | null>;
}) {
  const hasQuery = Boolean(value.trim());
  return (
    <div data-settings-search className="settings-v340-search" role="search">
      <Search size={14} aria-hidden="true" className="settings-v340-search-icon" />
      <input
        ref={inputRef}
        type="search"
        role="searchbox"
        value={value}
        aria-label={label}
        aria-controls={hasQuery ? "settings-search-results-page" : undefined}
        placeholder={placeholder}
        data-settings-search-input
        className="settings-v340-search-input"
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            onEscape?.();
            return;
          }
          if (event.key === "Enter" && hasQuery) {
            event.preventDefault();
            onEnter?.();
            return;
          }
          if (event.key === "ArrowDown" && hasQuery) {
            event.preventDefault();
            onArrowDown?.();
          }
        }}
      />
      {hasQuery ? (
        <button
          type="button"
          data-settings-search-clear
          aria-label={clearLabel}
          title={clearLabel}
          className="settings-v340-search-clear"
          onClick={onClear}
        >
          <X size={11} aria-hidden="true" />
        </button>
      ) : null}
    </div>
  );
}

function SettingsSearchResults({
  query,
  results,
  copy,
  onSelect,
  onSuggestion,
  onEscape,
  resultRef
}: {
  query: string;
  results: SettingsSearchResult[];
  copy: SettingsSearchCopy;
  onSelect: (result: SettingsSearchResult) => void;
  onSuggestion: (suggestion: string) => void;
  onEscape: () => void;
  resultRef: RefObject<HTMLDivElement | null>;
}) {
  const sectionCount = new Set(results.map((result) => result.sectionId)).size;
  return (
    <section
      id="settings-search-results-page"
      data-settings-search-results
      aria-labelledby="settings-search-results-heading"
      className="settings-v340-results"
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          onEscape();
        }
      }}
    >
      <header className="settings-v340-section-head">
        <div className="settings-v340-section-head-text">
          <h2 id="settings-search-results-heading" tabIndex={-1} data-settings-search-heading>
            {copy.title}
            {results.length ? <span className="settings-v340-count">{copy.itemCount(results.length)}</span> : null}
          </h2>
          <p className="settings-v340-lead" aria-live="polite">
            {results.length ? copy.resultLead(results.length, sectionCount) : copy.noMatch(query.trim())}
          </p>
        </div>
      </header>
      {results.length ? (
        <div ref={resultRef} data-settings-search-result-list className="settings-v340-result-list">
          {results.map((result, index) => (
            <button
              key={`${result.sectionId}-${result.title}-${index}`}
              type="button"
              data-settings-search-result={result.sectionId}
              data-settings-search-target={result.targetId}
              className="settings-v340-result"
              onClick={() => onSelect(result)}
            >
              <span className="settings-v340-result-module">{result.sectionLabel}</span>
              <span className="settings-v340-result-main">
                <strong>{settingsHighlightedText(result.title, query)}</strong>
                {result.description ? <span>{settingsHighlightedText(result.description, query)}</span> : null}
              </span>
              <ChevronRight size={14} aria-hidden="true" className="settings-v340-result-arrow" />
            </button>
          ))}
        </div>
      ) : (
        <div data-settings-search-no-results className="settings-v340-no-results">
          <span>{copy.suggestionsLabel}</span>
          <div className="settings-v340-suggestions">
            {copy.suggestions.map((suggestion) => (
              <button key={suggestion} type="button" data-settings-search-suggestion={suggestion} onClick={() => onSuggestion(suggestion)}>
                {suggestion}
              </button>
            ))}
          </div>
        </div>
      )}
    </section>
  );
}

function useSettingsNavScroll() {
  const navRef = useRef<HTMLElement | null>(null);
  useEffect(() => {
    const nav = navRef.current;
    if (!nav) return;
    const scrollStrip = (event: WheelEvent) => {
      // Native horizontal scrolling owns trackpad momentum, including diagonal swipes.
      if (event.deltaX || !event.deltaY || event.ctrlKey || event.metaKey || event.shiftKey ||
          event.altKey || !event.cancelable || event.defaultPrevented) return;
      const width = nav.clientWidth;
      const limit = nav.scrollWidth - width;
      if (limit <= 0 || nav.scrollHeight > nav.clientHeight) return;
      const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? width : 1;
      const left = nav.scrollLeft;
      const next = Math.max(0, Math.min(limit, left + event.deltaY * unit));
      if (next === left) return;
      event.preventDefault();
      nav.scrollLeft = next;
    };
    nav.addEventListener("wheel", scrollStrip, { passive: false });
    return () => nav.removeEventListener("wheel", scrollStrip);
  }, []);

  return navRef;
}

export function SettingsLayout({
  sections,
  activeSectionId,
  onSectionChange,
  scrollRef,
  sectionActions,
  sectionLabel,
  search,
  children
}: {
  sections: SettingsSectionOption[];
  activeSectionId: string;
  onSectionChange: (sectionId: string, options?: SectionChangeOptions) => void;
  scrollRef?: RefObject<HTMLDivElement | null>;
  sectionActions?: ReactNode;
  sectionLabel: string;
  search?: SettingsSearchCopy;
  children: ReactNode;
}) {
  const localScrollRef = useRef<HTMLDivElement | null>(null);
  const ownerRef = scrollRef ?? localScrollRef;
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const resultsRef = useRef<HTMLDivElement | null>(null);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<SettingsSearchResult[]>([]);
  const [pendingFocus, setPendingFocus] = useState<{ targetId: string; nonce: number } | null>(null);
  const focusNonceRef = useRef(0);
  const [counts, setCounts] = useState<Record<string, number>>({});
  const navRef = useSettingsNavScroll();
  const navButtonRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const sectionKey = sections.map((section) => section.id).join("|");
  const searching = Boolean(query.trim());
  const totalItems = Object.values(counts).reduce((total, count) => total + count, 0);

  useLayoutEffect(() => {
    const container = ownerRef.current;
    if (!container) return undefined;
    const measure = () => {
      const next: Record<string, number> = {};
      for (const section of sections) {
        const members = section.memberIds ?? [section.id];
        next[section.id] = members.reduce((total, id) => {
          const member = container.ownerDocument.getElementById(id);
          return member && container.contains(member)
            ? total + member.querySelectorAll(settingsItemSelector).length : total;
        }, 0);
      }
      setCounts((current) => sameCounts(current, next) ? current : next);
    };
    measure();
    // Badge text, search results and select options do not change row counts.
    const observer = new MutationObserver(records => {
      for (const record of records) {
        if (Array.from(record.addedNodes).some(containsSettingsItem)
          || Array.from(record.removedNodes).some(containsSettingsItem)) {
          measure();
          break;
        }
      }
    });
    observer.observe(container, { childList: true, subtree: true });
    return () => observer.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sectionKey]);

  useLayoutEffect(() => {
    const container = ownerRef.current;
    if (!container || !searching) {
      setResults(current => current.length ? [] : current);
      return;
    }
    setResults(collectSettingsSearchResults(container, sections, query));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [query, searching, sectionKey, totalItems, search?.label]);

  useLayoutEffect(() => {
    const container = ownerRef.current;
    if (!container) return undefined;
    const update = () => {
      // These flags only paint the scrollport. Read geometry before writing
      // either attribute, without re-rendering the settings form on scroll.
      const { scrollTop, clientHeight, scrollHeight } = container;
      const scrolled = scrollTop > 1;
      const moreBelow = scrollTop + clientHeight < scrollHeight - 2;
      if (scrolled !== container.hasAttribute("data-scrolled")) {
        if (scrolled) container.dataset.scrolled = "true";
        else delete container.dataset.scrolled;
      }
      if (moreBelow !== container.hasAttribute("data-more-below")) {
        if (moreBelow) container.dataset.moreBelow = "true";
        else delete container.dataset.moreBelow;
      }
    };
    // ResizeObserver reports the first size after layout.
    container.addEventListener("scroll", update, { passive: true });
    const observer = new ResizeObserver(update);
    observer.observe(container);
    // The scrollport may stay the same size when a section expands or changes.
    for (const child of container.children) observer.observe(child);
    return () => {
      container.removeEventListener("scroll", update);
      observer.disconnect();
    };
  }, [ownerRef, searching]);

  const previousPage = useRef({ activeSectionId, searching });
  useLayoutEffect(() => {
    const previous = previousPage.current;
    previousPage.current = { activeSectionId, searching };
    if (previous.activeSectionId === activeSectionId && previous.searching === searching) return;
    const container = ownerRef.current;
    if (!container) return;
    container.scrollTop = 0;
  }, [activeSectionId, searching, ownerRef]);

  useEffect(() => {
    if (!pendingFocus) return undefined;
    const { targetId } = pendingFocus;
    const frame = window.requestAnimationFrame(() => {
      const container = ownerRef.current;
      if (!container) return;
      const target = container.querySelector<HTMLElement>(`[id="${targetId}"]`);
      if (!target) return;
      const disclosure = target.closest<HTMLDetailsElement>("details");
      if (disclosure && !disclosure.open) disclosure.open = true;
      const row = target.closest<HTMLElement>("[data-settings-row]") ?? target;
      row.setAttribute("data-settings-flash", "true");
      window.setTimeout(() => row.removeAttribute("data-settings-flash"), 1800);
      const control = target.matches("button, input, select, textarea, [tabindex]")
        ? target
        : target.querySelector<HTMLElement>("button, input, select, textarea, [tabindex]");
      const focusTarget = control?.matches("[data-settings-select-native]")
        ? control.parentElement?.querySelector<HTMLElement>("[data-settings-select-trigger]")
        : control;
      const section = target.closest<HTMLElement>("[data-settings-section-content]");
      const finalTarget = focusTarget && !focusTarget.matches(":disabled")
        ? focusTarget.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]') ?? focusTarget
        : section?.querySelector<HTMLElement>("[data-settings-section-heading]");
      finalTarget?.focus({ preventScroll: true });
      const targetRect = target.getBoundingClientRect();
      const containerRect = container.getBoundingClientRect();
      if (targetRect.top < containerRect.top + 72 || targetRect.bottom > containerRect.bottom - 24) {
        container.scrollTop += targetRect.top - containerRect.top - 96;
      }
    });
    return () => window.cancelAnimationFrame(frame);
  }, [pendingFocus, ownerRef]);

  function changeSection(sectionId: string, options?: SectionChangeOptions) {
    if (query) setQuery("");
    onSectionChange(sectionId, options);
  }

  function selectSearchResult(result: SettingsSearchResult) {
    setQuery("");
    focusNonceRef.current += 1;
    setPendingFocus({ targetId: result.targetId ?? `${result.sectionId}-heading`, nonce: focusNonceRef.current });
    onSectionChange(result.sectionId, { focusContent: false });
  }

  function clearSearch() {
    setQuery("");
    searchInputRef.current?.focus({ preventScroll: true });
  }

  const activeSectionIds = useMemo(() => {
    const active = sections.find((section) => section.id === activeSectionId);
    return active?.memberIds ?? [activeSectionId];
  }, [activeSectionId, sections]);

  const contextValue = useMemo<SettingsPageContextValue>(() => ({
    activeSectionId,
    activeSectionIds,
    counts,
    itemCount: search?.itemCount ?? ((count: number) => String(count))
  }), [activeSectionId, activeSectionIds, counts, search?.itemCount]);

  return (
    <div data-settings-v340 data-settings-layout>
      <aside data-settings-section-nav-shell>
        <nav
          ref={navRef}
          aria-label={sectionLabel}
          data-settings-section-nav
          className="settings-v340-nav"
        >
          {sections.map((section, index) => {
            const active = activeSectionId === section.id;
            const Icon = sectionIcons[section.id];
            return (
              <button
                key={section.id}
                ref={(element) => { navButtonRefs.current[index] = element; }}
                type="button"
                data-settings-section={section.id}
                aria-current={!searching && active ? "location" : undefined}
                tabIndex={active ? 0 : -1}
                className={cn("settings-v340-nav-item", !searching && active && "is-active")}
                onClick={() => changeSection(section.id)}
                onKeyDown={(event) => moveNavFocus(event, index)}
              >
                {Icon && <Icon className="settings-section-icon" size={16} aria-hidden="true" />}
                {section.label}
              </button>
            );
          })}
        </nav>
      </aside>
      <div data-settings-pane className="settings-v340-pane">
        {search ? (
          <div data-settings-head className="settings-v340-head">
            <SettingsSearchField
              value={query}
              onChange={setQuery}
              onClear={clearSearch}
              onEscape={clearSearch}
              onEnter={() => { if (results[0]) selectSearchResult(results[0]); }}
              onArrowDown={() => resultsRef.current?.querySelector<HTMLButtonElement>("[data-settings-search-result]")?.focus({ preventScroll: true })}
              label={search.label}
              placeholder={search.placeholder}
              clearLabel={search.clearLabel}
              inputRef={searchInputRef}
            />
            <span data-settings-head-hint className="settings-v340-hint" aria-live="polite">
              {searching ? search.escHint : search.summary(sections.length, totalItems)}
            </span>
          </div>
        ) : null}
        {!searching && sectionActions ? <div className="settings-v340-actions">{sectionActions}</div> : null}
        <div
          ref={ownerRef}
          data-settings-scroll-container
          className="settings-v340-scroll"
        >
          <div data-settings-sections hidden={searching || undefined} className="settings-v340-sections">
            <SettingsPageContext.Provider value={contextValue}>
              {children}
            </SettingsPageContext.Provider>
          </div>
          {searching && search ? (
            <SettingsSearchResults
              query={query}
              results={results}
              copy={search}
              onSelect={selectSearchResult}
              onSuggestion={(suggestion) => {
                setQuery(suggestion);
                searchInputRef.current?.focus({ preventScroll: true });
              }}
              onEscape={clearSearch}
              resultRef={resultsRef}
            />
          ) : null}
        </div>
      </div>
    </div>
  );

  function moveNavFocus(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    const isNext = event.key === "ArrowRight" || event.key === "ArrowDown";
    const isPrevious = event.key === "ArrowLeft" || event.key === "ArrowUp";
    if (!isNext && !isPrevious && event.key !== "Home" && event.key !== "End") return;
    event.preventDefault();
    const nextIndex = event.key === "Home"
      ? 0
      : event.key === "End"
        ? sections.length - 1
        : (index + (isNext ? 1 : -1) + sections.length) % sections.length;
    const next = sections[nextIndex];
    changeSection(next.id, { focusContent: false });
    window.requestAnimationFrame(() => navButtonRefs.current[nextIndex]?.focus());
  }
}

export function SettingsSectionNav({
  sections,
  activeSectionId,
  onSectionChange,
  sectionLabel
}: {
  sections: SettingsSectionOption[];
  activeSectionId: string;
  onSectionChange: (sectionId: string, options?: SectionChangeOptions) => void;
  sectionLabel: string;
}) {
  const buttonRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const navRef = useSettingsNavScroll();
  const activeIndex = sections.findIndex((section) => section.id === activeSectionId);

  useEffect(() => {
    if (activeIndex < 0) return;
    centerSettingsNavItem(navRef.current, buttonRefs.current[activeIndex]);
  }, [activeIndex]);

  function moveFocus(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    const isNext = event.key === "ArrowRight" || event.key === "ArrowDown";
    const isPrevious = event.key === "ArrowLeft" || event.key === "ArrowUp";
    if (!isNext && !isPrevious && event.key !== "Home" && event.key !== "End") return;
    event.preventDefault();
    const nextIndex = event.key === "Home"
      ? 0
      : event.key === "End"
        ? sections.length - 1
        : (index + (isNext ? 1 : -1) + sections.length) % sections.length;
    onSectionChange(sections[nextIndex].id, { focusContent: false });
    window.requestAnimationFrame(() => buttonRefs.current[nextIndex]?.focus());
  }

  return (
    <aside data-settings-section-nav-shell className="settings-v340-nav-shell">
      <nav
        ref={navRef}
        aria-label={sectionLabel}
        data-settings-section-nav
        className="settings-v340-nav"
      >
        {sections.map((section, index) => {
          const active = activeSectionId === section.id;
          return (
            <button
              key={section.id}
              ref={(element) => { buttonRefs.current[index] = element; }}
              type="button"
              data-settings-section={section.id}
              aria-current={active ? "location" : undefined}
              tabIndex={active ? 0 : -1}
              className={cn("settings-v340-nav-item", active && "is-active")}
              onClick={() => onSectionChange(section.id)}
              onKeyDown={(event) => moveFocus(event, index)}
            >
              {section.label}
            </button>
          );
        })}
      </nav>
      <span data-settings-nav-fade="start" aria-hidden="true" className="settings-v340-nav-fade is-start" />
      <span data-settings-nav-fade="end" aria-hidden="true" className="settings-v340-nav-fade is-end" />
    </aside>
  );
}

export function SettingsSection({
  id,
  title,
  description,
  children,
  progressiveDisclosure = false,
  className
}: {
  id: string;
  title: string;
  description?: string;
  children: ReactNode;
  progressiveDisclosure?: boolean;
  className?: string;
}) {
  const page = useContext(SettingsPageContext);
  const count = page?.counts[id];
  const countBadge = typeof count === "number" && count > 0
    ? <span data-settings-section-count className="settings-v340-count">{page?.itemCount(count)}</span>
    : null;
  const sectionClass = cn("settings-v340-section", className);
  const activeIds = page?.activeSectionIds ?? null;
  const current = page ? (activeIds ? activeIds.includes(id) : page.activeSectionId === id) : true;
  const sectionData = {
    tabIndex: -1,
    "data-settings-section-content": true,
    "data-settings-search-label": title,
    "data-settings-search-description": description,
    "data-settings-section-current": String(current),
    "data-settings-group-first": String(current && !!activeIds && activeIds[0] === id)
  } as const;

  if (progressiveDisclosure) {
    return (
      <section id={id} aria-labelledby={`${id}-heading`} {...sectionData} className={sectionClass}>
        <details data-settings-progressive-disclosure className="settings-v340-disclosure">
          <summary>
            <span className="settings-v340-section-head-text">
              <h2 id={`${id}-heading`} data-settings-section-heading tabIndex={-1} className="settings-v340-section-title">
                {title}
                {countBadge}
              </h2>
              {description ? <span className="settings-v340-lead">{description}</span> : null}
            </span>
            <span aria-hidden="true" className="settings-v340-disclosure-caret">›</span>
          </summary>
          <div data-settings-section-body className="settings-v340-section-body">{children}</div>
        </details>
      </section>
    );
  }

  return (
    <section id={id} aria-labelledby={`${id}-heading`} {...sectionData} className={sectionClass}>
      <header className="settings-v340-section-head">
        <div className="settings-v340-section-head-text">
          <h2 id={`${id}-heading`} data-settings-section-heading tabIndex={-1} className="settings-v340-section-title">
            {title}
            {countBadge}
          </h2>
          {description ? <p className="settings-v340-lead">{description}</p> : null}
        </div>
      </header>
      <div data-settings-section-body className="settings-v340-section-body">{children}</div>
    </section>
  );
}

export function SettingsControlGroup({
  title,
  description,
  children,
  className
}: {
  title?: string;
  description?: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div
      data-settings-search-label={title}
      data-settings-search-description={description}
      data-settings-group
      className={cn("settings-v340-group", className)}
    >
      {title ? <h3 data-settings-group-title className="settings-v340-group-title">{title}</h3> : null}
      {description ? <p className="settings-v340-group-desc">{description}</p> : null}
      <div data-settings-group-rows className="settings-v340-group-rows">{children}</div>
    </div>
  );
}

export function SettingsRow({
  id,
  searchKeywords,
  label,
  description,
  hint,
  children,
  className,
  controlWidth = "default"
}: {
  id?: string;
  label: string;
  description?: string;
  hint?: string;
  searchKeywords?: string;
  children: ReactNode;
  className?: string;
  controlWidth?: "default" | "wide";
}) {
  return (
    <div
      data-settings-row
      data-control-width={controlWidth}
      data-settings-search-keywords={searchKeywords}
      data-settings-search-label={label}
      data-settings-search-description={[description, hint].filter(Boolean).join(" ") || undefined}
      className={cn("settings-v340-row", className)}
    >
      <div className="settings-v340-row-label">
        {id ? (
          <label htmlFor={id} className="settings-v340-row-title">{label}</label>
        ) : (
          <strong className="settings-v340-row-title">{label}</strong>
        )}
        {description ? <span className="settings-v340-row-desc">{description}</span> : null}
        {hint ? <span className="settings-v340-row-hint">{hint}</span> : null}
      </div>
      <div className="settings-v340-row-control">{children}</div>
    </div>
  );
}

export function SettingsSegmentedControl<T extends string>({
  id,
  value,
  options,
  ariaLabel,
  onChange,
  disabled = false,
  layout = "wrap"
}: {
  id?: string;
  value: T;
  options: Array<{ value: T; label: string }>;
  ariaLabel: string;
  onChange: (value: T) => void;
  disabled?: boolean;
  layout?: "wrap" | "three-option-responsive";
}) {
  const buttonRefs = useRef<Array<HTMLButtonElement | null>>([]);

  function handleKeyDown(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    if (disabled) return;
    const isNext = event.key === "ArrowRight" || event.key === "ArrowDown";
    const isPrevious = event.key === "ArrowLeft" || event.key === "ArrowUp";
    if (!isNext && !isPrevious && event.key !== "Home" && event.key !== "End") return;
    event.preventDefault();
    const nextIndex = event.key === "Home"
      ? 0
      : event.key === "End"
        ? options.length - 1
        : (index + (isNext ? 1 : -1) + options.length) % options.length;
    const next = options[nextIndex];
    onChange(next.value);
    window.requestAnimationFrame(() => buttonRefs.current[nextIndex]?.focus());
  }

  return (
    <div
      id={id}
      role="radiogroup"
      tabIndex={-1}
      data-settings-segmented-control
      aria-label={ariaLabel}
      aria-disabled={disabled || undefined}
      className={cn(
        "settings-v340-segmented",
        layout === "three-option-responsive" && "is-responsive",
        disabled && "is-disabled"
      )}
    >
      {options.map((option, index) => {
        const selected = option.value === value;
        return (
          <button
            key={option.value}
            ref={(element) => { buttonRefs.current[index] = element; }}
            type="button"
            role="radio"
            aria-checked={selected}
            disabled={disabled}
            tabIndex={disabled ? -1 : selected ? 0 : -1}
            className={cn(
              "settings-v340-segment",
              layout === "three-option-responsive" && "is-responsive",
              selected && "is-selected",
              selected ? selectedFocusVisibleState : focusVisibleState
            )}
            onClick={() => { if (!disabled) onChange(option.value); }}
            onKeyDown={(event) => handleKeyDown(event, index)}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}

export function SettingsSegmentedRow<T extends string>({
  id,
  label,
  description,
  searchKeywords,
  hint,
  value,
  options,
  onChange,
  disabled = false,
  controlWidth = "default",
  stacked = false
}: {
  id: string;
  label: string;
  description?: string;
  searchKeywords?: string;
  hint?: string;
  value: T;
  options: Array<{ value: T; label: string }>;
  onChange: (value: T) => void;
  disabled?: boolean;
  controlWidth?: "default" | "wide";
  stacked?: boolean;
}) {
  return (
    <SettingsRow
      label={label}
      description={description}
      searchKeywords={searchKeywords}
      hint={hint}
      controlWidth={controlWidth}
      className={stacked ? "is-stacked-control" : undefined}
    >
      <SettingsSegmentedControl
        id={id}
        value={value}
        options={options}
        ariaLabel={label}
        disabled={disabled}
        onChange={onChange}
      />
    </SettingsRow>
  );
}

export function SettingsSwitch({
  id,
  label,
  description,
  checked,
  onChange,
  disabled = false,
  className
}: {
  id: string;
  label: string;
  description?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  className?: string;
}) {
  return (
    <SettingsRow id={id} label={label} description={description} className={className}>
      <SettingsSwitchControl id={id} label={label} checked={checked} onChange={onChange} disabled={disabled} />
    </SettingsRow>
  );
}

export function SettingsSwitchControl({
  id,
  label,
  checked,
  onChange,
  disabled = false
}: {
  id: string;
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <label
      htmlFor={id}
      data-settings-switch-control
      className={cn(
        "relative flex min-h-[var(--zc-control-height-current)] w-fit items-center justify-end justify-self-end",
        disabled ? "cursor-not-allowed opacity-60" : "cursor-pointer"
      )}
    >
      <input
        id={id}
        type="checkbox"
        role="switch"
        className="peer sr-only"
        checked={checked}
        disabled={disabled}
        aria-checked={checked}
        aria-label={label}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span
        aria-hidden="true"
        data-settings-switch-track
        className={cn(
          switchTrack,
          "peer-checked:border-[var(--zc-primary)] peer-checked:bg-[var(--zc-primary-soft)]",
          "peer-focus-visible:bg-[var(--zc-focus-soft)] peer-focus-visible:border-[var(--zc-focus)]",
          "peer-disabled:cursor-not-allowed peer-disabled:!border-[var(--zc-control-border)] peer-disabled:!bg-[var(--zc-surface-subtle)]"
        )}
      />
      <span
        aria-hidden="true"
        data-settings-switch-thumb
        className={cn(switchThumb, "peer-checked:translate-x-4 peer-checked:bg-[var(--zc-primary)] peer-disabled:!bg-[var(--zc-control-border)]")}
      />
    </label>
  );
}

export function SettingsSelect<T extends string>({
  id,
  label,
  description,
  value,
  options,
  onChange,
  disabled = false
}: {
  id: string;
  label: string;
  description?: string;
  value: T;
  options: Array<{ value: T; label: string }>;
  onChange: (value: T) => void;
  disabled?: boolean;
}) {
  const controlRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const [open, setOpen] = useState(false);
  const [closing, setClosing] = useState(false);
  const [activeIndex, setActiveIndex] = useState(0);
  const [menuAbove, setMenuAbove] = useState(false);
  const [menuStyle, setMenuStyle] = useState<CSSProperties>({});
  const closeTimerRef = useRef<number | null>(null);
  const selectedIndex = Math.max(0, options.findIndex((option) => option.value === value));
  const selectedOption = options.find((option) => option.value === value) ?? options[0];
  const menuId = `${id}-listbox`;

  useLayoutEffect(() => {
    if (!open) return undefined;
    setActiveIndex(selectedIndex);

    function updateMenuPosition(event?: Event) {
      if (event?.target === menuRef.current) return;
      const trigger = triggerRef.current;
      if (!trigger) return;
      const rect = trigger.getBoundingClientRect();
      const viewportWidth = Math.max(window.innerWidth || 0, 320);
      const viewportHeight = Math.max(window.innerHeight || 0, 240);
      const width = Math.min(Math.max(rect.width, 176), viewportWidth - 16);
      const availableBelow = viewportHeight - rect.bottom - 12;
      const availableAbove = rect.top - 12;
      const openUp = availableBelow < 180 && availableAbove > availableBelow;
      const maxHeight = Math.min(320, Math.max(0, openUp ? availableAbove : availableBelow));
      const left = Math.max(8, Math.min(rect.left, viewportWidth - width - 8));
      // Anchor the near edge even when there are only a few options.
      const anchor = openUp ? { bottom: viewportHeight - rect.top + 4 } : { top: rect.bottom + 4 };
      setMenuAbove(openUp);
      setMenuStyle({ left, ...anchor, width, maxHeight, position: "fixed" });
    }

    function handleOutsidePointerDown(event: PointerEvent) {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (controlRef.current?.contains(target) || menuRef.current?.contains(target)) return;
      dismissMenu(false);
    }

    function handleOutsideFocus(event: FocusEvent) {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (controlRef.current?.contains(target) || menuRef.current?.contains(target)) return;
      dismissMenu(false);
    }

    updateMenuPosition();
    document.addEventListener("pointerdown", handleOutsidePointerDown);
    document.addEventListener("focusin", handleOutsideFocus);
    window.addEventListener("resize", updateMenuPosition);
    document.addEventListener("scroll", updateMenuPosition, true);
    return () => {
      document.removeEventListener("pointerdown", handleOutsidePointerDown);
      document.removeEventListener("focusin", handleOutsideFocus);
      window.removeEventListener("resize", updateMenuPosition);
      document.removeEventListener("scroll", updateMenuPosition, true);
    };
  }, [open, selectedIndex]);

  useEffect(() => {
    if (!open) return;
    setActiveIndex((current) => Math.min(current, Math.max(0, options.length - 1)));
  }, [open, options.length]);

  useLayoutEffect(() => {
    if (!open || closing) return;
    // Focus remains on the combobox, so the browser cannot scroll the active option for us.
    const menu = menuRef.current;
    const option = menu?.children[activeIndex];
    if (!menu || !(option instanceof HTMLElement)) return;
    const inset = (menu.firstElementChild as HTMLElement).offsetTop;
    const top = option.offsetTop - inset;
    const bottom = option.offsetTop + option.offsetHeight + inset;
    if (top < menu.scrollTop) menu.scrollTop = top;
    else if (bottom > menu.scrollTop + menu.clientHeight) menu.scrollTop = bottom - menu.clientHeight;
  }, [open, closing, activeIndex, menuStyle.maxHeight, options.length]);

  useEffect(() => {
    if (!open) return;
    playOverlayEnter(menuRef.current, "select", {
      above: menuAbove,
      origin: menuAbove ? "bottom left" : "top left"
    });
  }, [open, menuAbove]);

  useEffect(() => {
    if (!closing) return;
    void playOverlayExit(menuRef.current, "menu");
  }, [closing]);

  useEffect(() => () => {
    if (closeTimerRef.current !== null) window.clearTimeout(closeTimerRef.current);
  }, []);

  function cancelPendingClose() {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
    setClosing(false);
  }

  function openMenu() {
    cancelPendingClose();
    setActiveIndex(selectedIndex);
    setOpen(true);
  }

  function closeNow(restoreFocus = true) {
    cancelPendingClose();
    setOpen(false);
    if (restoreFocus) triggerRef.current?.focus({ preventScroll: true });
  }

  function dismissMenu(restoreFocus = true) {
    if (!open || closing || closeTimerRef.current !== null) return;
    if (prefersReducedMotion()) {
      closeNow(restoreFocus);
      return;
    }
    // Move the keyboard out before the panel becomes inert; keeping focus in a
    // closing layer would leave Tab/Enter aimed at an invisible control.
    if (restoreFocus) triggerRef.current?.focus({ preventScroll: true });
    setClosing(true);
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = null;
      setClosing(false);
      setOpen(false);
    }, 130);
  }

  function chooseOption(index: number) {
    const option = options[index];
    if (!option || disabled) return;
    onChange(option.value);
    closeNow();
  }

  function handleTriggerKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (disabled || !options.length) return;
    const isOpen = open;
    if (event.key === "Escape" && isOpen) {
      event.preventDefault();
      dismissMenu();
      return;
    }
    if ((event.key === "Enter" || event.key === " " || event.key === "Spacebar") && !isOpen) {
      event.preventDefault();
      openMenu();
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!isOpen) {
        openMenu();
        return;
      }
      const delta = event.key === "ArrowDown" ? 1 : -1;
      setActiveIndex((current) => (current + delta + options.length) % options.length);
      return;
    }
    if (!isOpen) return;
    if (event.key === "Home" || event.key === "End") {
      event.preventDefault();
      setActiveIndex(event.key === "Home" ? 0 : options.length - 1);
    } else if (event.key === "Enter" || event.key === " " || event.key === "Spacebar") {
      event.preventDefault();
      chooseOption(activeIndex);
    }
  }

  function handleTriggerClick() {
    if (disabled || !options.length) return;
    if (open && (closing || closeTimerRef.current !== null)) {
      // A second click during the exit reverses it instead of starting a
      // second, conflicting dismissal. The menu is still mounted, so replay
      // the entrance explicitly (the open-state effect will not fire again).
      cancelPendingClose();
      playOverlayEnter(menuRef.current, "select", {
        above: menuAbove,
        origin: menuAbove ? "bottom left" : "top left"
      });
      return;
    }
    if (open) {
      dismissMenu();
    } else {
      openMenu();
    }
  }

  return (
    <SettingsRow label={label} description={description}>
      <div ref={controlRef} data-settings-select-control className={cn("relative min-w-0", open && "z-30")}>
        <select
          id={id}
          tabIndex={-1}
          aria-hidden="true"
          data-settings-select-native
          className="pointer-events-none absolute h-px w-px overflow-hidden opacity-0"
          value={value}
          disabled={disabled}
          onChange={(event) => onChange(event.target.value as T)}
        >
          {options.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
        </select>
        <button
          ref={triggerRef}
          id={`${id}-trigger`}
          type="button"
          role="combobox"
          data-settings-select-trigger
          aria-label={label}
          aria-haspopup="listbox"
          aria-autocomplete="none"
          aria-expanded={open}
          aria-controls={menuId}
          aria-activedescendant={open && options[activeIndex] ? `${id}-option-${activeIndex}` : undefined}
          disabled={disabled || options.length === 0}
          className={cn(settingsSelect, "settings-v340-select", open && "is-open")}
          onClick={handleTriggerClick}
          onKeyDown={handleTriggerKeyDown}
        >
          <span data-settings-select-value title={selectedOption?.label} className="min-w-0 truncate">{selectedOption?.label ?? "—"}</span>
          <ChevronDown size={15} aria-hidden="true" className={cn("shrink-0 text-[var(--zc-text-tertiary)] transition-transform duration-[var(--zc-duration-fast)]", open && "rotate-180")} />
        </button>
        {open && typeof document !== "undefined" ? createPortal(
          <div
            ref={menuRef}
            id={menuId}
            role="listbox"
            aria-label={label}
            data-settings-select-menu
            data-closing={closing ? "true" : undefined}
            aria-hidden={closing ? true : undefined}
            inert={closing ? true : undefined}
            className="settings-v340-select-menu fixed z-[120] grid gap-1 overflow-y-auto overscroll-contain rounded-[var(--zc-radius-floating)] border border-[var(--zc-border-strong)] bg-[var(--zc-surface-overlay)] p-1.5 shadow-[var(--zc-shadow-menu)]"
            style={menuStyle}
          >
            {options.map((option, index) => {
              const selected = option.value === value;
              const active = index === activeIndex;
              return (
                <button
                  key={option.value}
                  id={`${id}-option-${index}`}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  tabIndex={-1}
                  data-settings-select-option
                  data-active={active || undefined}
                  className={cn(
                    "flex h-[29px] min-h-[29px] w-full items-center justify-between gap-3 rounded-[var(--zc-radius-control)] px-2 py-0 text-left text-[11.75px] text-[var(--zc-text-primary)]",
                    "transition-[background,color,outline] duration-[var(--zc-duration-fast)] ease-[var(--zc-ease-standard)]",
                    "hover:bg-[var(--zc-surface-hover)]",
                    active && (selected ? selectedFocusSurface : focusSurface),
                    selected && !active && selectedSurface,
                    selected && "font-semibold"
                  )}
                  onMouseMove={() => { if (!active) setActiveIndex(index); }}
                  onClick={() => chooseOption(index)}
                >
                  <span title={option.label} className="min-w-0 truncate">{option.label}</span>
                  {selected ? <Check size={14} aria-hidden="true" className="shrink-0 text-[var(--zc-primary-text)]" /> : <span aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />}
                </button>
              );
            })}
          </div>,
          document.body
        ) : null}
      </div>
    </SettingsRow>
  );
}

export function SettingsTextField({
  id,
  label,
  description,
  value,
  onChange,
  type = "text",
  placeholder,
  list,
  min,
  max,
  maxLength,
  disabled = false
}: {
  id?: string;
  label: string;
  description?: string;
  value: string;
  onChange: (value: string) => void;
  type?: string;
  placeholder?: string;
  list?: string;
  min?: number;
  max?: number;
  maxLength?: number;
  disabled?: boolean;
}) {
  return (
    <label data-settings-item data-settings-search-label={label} data-settings-search-description={description} className="settings-v340-field">
      <span className="settings-v340-field-label">{label}</span>
      {description ? <span className="settings-v340-field-desc">{description}</span> : null}
      <input id={id} className={cn(settingsField, "w-full")} type={type} value={value} placeholder={placeholder} list={list} min={min} max={max} maxLength={maxLength} disabled={disabled} onChange={(event) => onChange(event.target.value)} />
    </label>
  );
}

export function SettingsDisclosure({
  title,
  description,
  children,
  defaultOpen = false,
  open,
  onOpenChange
}: {
  title: string;
  description?: string;
  children: ReactNode;
  defaultOpen?: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
}) {
  return (
    <details
      open={open ?? (defaultOpen || undefined)}
      onToggle={(event) => onOpenChange?.(event.currentTarget.open)}
      data-settings-search-label={title}
      data-settings-search-description={description}
      data-settings-disclosure
      className="settings-v340-disclosure"
    >
      <summary className={cn("settings-v340-disclosure-summary", focusVisibleState)}>
        <span className="settings-v340-section-head-text">
          <span className="settings-v340-disclosure-title">{title}</span>
          {description ? <span className="settings-v340-disclosure-desc">{description}</span> : null}
        </span>
        <span aria-hidden="true" className="settings-v340-disclosure-caret">›</span>
      </summary>
      <div className="settings-v340-disclosure-body">{children}</div>
    </details>
  );
}

export function SettingsEmptyState({
  title,
  description,
  action
}: {
  title: string;
  description?: string;
  action?: ReactNode;
}) {
  return (
    <div data-settings-empty className="settings-v340-empty">
      <div>
        <strong>{title}</strong>
        {description ? <span>{description}</span> : null}
      </div>
      {action ? <div>{action}</div> : null}
    </div>
  );
}

export function SettingsInlineMessage({
  tone = "info",
  children,
  role,
  status
}: {
  tone?: "info" | "success" | "warning" | "danger";
  children: ReactNode;
  role?: "status" | "alert";
  status?: string;
}) {
  const toneClass = tone === "danger"
    ? "border-[var(--zc-danger-border)] bg-[var(--zc-danger-soft)] text-[var(--zc-danger-text)]"
    : tone === "warning"
      ? "border-[var(--zc-warning-border)] bg-[var(--zc-warning-soft)] text-[var(--zc-warning-text)]"
      : tone === "success"
        ? "border-[var(--zc-success-border)] bg-[var(--zc-success-soft)] text-[var(--zc-success-text)]"
        : "border-[var(--zc-info-border)] bg-[var(--zc-info-soft)] text-[var(--zc-info-text)]";
  return <div className={cn("rounded-[var(--zc-radius-field)] border px-3 py-2 text-sm leading-6", toneClass)} role={role} data-settings-status={status}>{children}</div>;
}
