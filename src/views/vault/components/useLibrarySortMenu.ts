import { useCallback, useMemo, useRef, useState, type KeyboardEvent } from "react";
import type { Translator } from "../../../types/ui";

export function useLibrarySortMenu(t: Translator) {
  const [isSortOpen, setIsSortOpen] = useState(false);
  const sortButtonRef = useRef<HTMLButtonElement | null>(null);
  const sortOptions = useMemo(() => [
    { key: "modified" as const, label: t("librarySortModified") },
    { key: "created" as const, label: t("librarySortCreated") },
    { key: "name" as const, label: t("librarySortName") },
    { key: "size" as const, label: t("librarySortSize") },
    { key: "confidence" as const, label: t("librarySortConfidence") },
    { key: "relevance" as const, label: t("librarySortRelevance") }
  ], [t]);

  const closeSortPopover = useCallback(() => {
    setIsSortOpen(false);
    requestAnimationFrame(() => sortButtonRef.current?.focus());
  }, []);

  const onSortKeyDown = useCallback((event: KeyboardEvent<HTMLDivElement>) => {
    if (!isSortOpen || event.key !== "Escape" || event.nativeEvent.isComposing) return;
    event.preventDefault();
    event.stopPropagation();
    closeSortPopover();
  }, [isSortOpen, closeSortPopover]);

  return { isSortOpen, setIsSortOpen, sortOptions, sortButtonRef, closeSortPopover, onSortKeyDown };
}
