import { LoaderCircle } from "lucide-react";
import { WallpaperImage } from "../appearance/AppearanceLayer";
import { useAppearance } from "../appearance/preferences";
import { useLayoutEffect, useEffect, useMemo, useState, type ReactNode } from "react";
import { tauriApi } from "../api/tauriApi";
import { makeTranslator } from "../i18n";
import { maturityCopy } from "../i18n/maturityCopy";
import { useAppStore } from "../store/useAppStore";
import { cn, overlaySurface, buttonPrimary } from "../utils/tw";
import { prefersDarkScheme, readableError } from "../utils/viewHelpers";
import { BrandMark } from "./ui/BrandMark";

export const DATABASE_BOOTSTRAP_LOADING_DELAY_MS = 350;

export function DatabaseBootstrapper({ children }: { children: ReactNode }) {
  const isSearchWindowMode = new URLSearchParams(window.location.search).get("mode") === "search";
  const language = useAppStore((state) => state.language);
  const t = useMemo(() => makeTranslator(language), [language]);
  const copy = useMemo(() => maturityCopy(language), [language]);
  const [databaseError, setDatabaseError] = useState("");
  const [isDatabaseReady, setIsDatabaseReady] = useState(false);
  const [showLoading, setShowLoading] = useState(false);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let cancelled = false;
    let loadingTimer: number | undefined;

    if (isSearchWindowMode) {
      setDatabaseError("");
      setShowLoading(false);
      setIsDatabaseReady(true);
      return () => {
        cancelled = true;
      };
    }

    setDatabaseError("");
    setIsDatabaseReady(false);
    setShowLoading(false);
    loadingTimer = window.setTimeout(() => {
      if (!cancelled) setShowLoading(true);
    }, DATABASE_BOOTSTRAP_LOADING_DELAY_MS);

    async function initializeDatabase() {
      try {
        await tauriApi.initDatabase();
        if (cancelled) return;
        if (loadingTimer !== undefined) window.clearTimeout(loadingTimer);
        setDatabaseError("");
        setShowLoading(false);
        setIsDatabaseReady(true);
      } catch (error) {
        if (cancelled) return;
        if (loadingTimer !== undefined) window.clearTimeout(loadingTimer);
        setIsDatabaseReady(false);
        setShowLoading(false);
        setDatabaseError(readableError(error));
      }
    }

    void initializeDatabase();

    return () => {
      cancelled = true;
      if (loadingTimer !== undefined) window.clearTimeout(loadingTimer);
    };
  }, [attempt, isSearchWindowMode]);

  if (databaseError) {
    return (
      <DatabaseUnavailableState
        title={t("databaseUnavailable")}
        description={copy.databaseDescription}
        technicalError={databaseError}
        retryLabel={copy.retry}
        troubleshootingLabel={copy.troubleshooting}
        troubleshootingDescription={copy.troubleshootingDescription}
        technicalDetailsLabel={copy.technicalDetails}
        onRetry={() => setAttempt((current) => current + 1)}
      />
    );
  }

  if (!isDatabaseReady) {
    return showLoading ? <DatabaseLoadingState title={copy.startupLoadingTitle} description={copy.startupLoadingDescription} /> : null;
  }

  return <>{children}</>;
}

function BootstrapFrame({ children }: { children: ReactNode }) {
  // Before initialization only read preferences. Photo restoration belongs to AppShell.
  const appearance = useAppearance(state => state.value);
  const theme = useAppStore(state => state.theme);
  const dark = theme === "dark" || (theme === "system" && prefersDarkScheme());
  const glass = appearance.style === "liquid" && !appearance.reduceTransparency;
  useLayoutEffect(() => {
    const root = document.documentElement;
    const previous = root.classList.contains("dark");
    root.classList.toggle("dark", dark);
    return () => { root.classList.toggle("dark", previous); };
  }, [dark]);
  return (
    <main data-bootstrap-glass={glass || undefined} className="relative grid h-screen place-items-center overflow-auto bg-[var(--zc-canvas)] p-6 text-[var(--zc-text-primary)]">
      {glass && <div className="appearance-layer" aria-hidden="true"><WallpaperImage p={appearance} dark={dark} photo="" /></div>}
      <section className={cn(overlaySurface, "relative grid min-w-0 w-full max-w-lg gap-5 p-6 text-center")}>
        {children}
      </section>
    </main>
  );
}

function DatabaseLoadingState({ title, description }: { title: string; description: string }) {
  return (
    <BootstrapFrame>
      <div role="status" aria-live="polite" aria-atomic="true" className="grid gap-5">
        <div className="mx-auto grid h-12 w-12 place-items-center rounded-2xl bg-[var(--zc-surface-selected)]">
          <LoaderCircle size={22} className="animate-spin text-[var(--zc-primary)]" aria-hidden="true" />
        </div>
        <div>
          <h1 className="text-lg font-semibold">{title}</h1>
          <p className="mt-2 text-sm leading-6 text-[var(--zc-text-secondary)]">{description}</p>
        </div>
      </div>
    </BootstrapFrame>
  );
}

function DatabaseUnavailableState({
  title,
  description,
  technicalError,
  retryLabel,
  troubleshootingLabel,
  troubleshootingDescription,
  technicalDetailsLabel,
  onRetry
}: {
  title: string;
  description: string;
  technicalError: string;
  retryLabel: string;
  troubleshootingLabel: string;
  troubleshootingDescription: string;
  technicalDetailsLabel: string;
  onRetry: () => void;
}) {
  return (
    <BootstrapFrame>
      <BrandMark size="app" decorative className="justify-self-center" />
      <div role="alert">
        <h1 className="text-xl font-semibold">{title}</h1>
        <p className="mt-2 text-sm leading-6 text-[var(--zc-text-secondary)]">{description}</p>
      </div>
      <div className="flex flex-wrap justify-center gap-2">
        <button type="button" className={buttonPrimary} onClick={onRetry}>{retryLabel}</button>
      </div>
      <div className="grid gap-2 text-left">
        <details className="rounded-[var(--zc-radius-control)] border border-[var(--zc-divider)] bg-[var(--zc-surface-subtle)] px-3 py-2">
          <summary className="cursor-pointer text-sm font-medium">{troubleshootingLabel}</summary>
          <p className="mt-2 text-sm leading-6 text-[var(--zc-text-secondary)]">{troubleshootingDescription}</p>
        </details>
        <details className="rounded-[var(--zc-radius-control)] border border-[var(--zc-divider)] px-3 py-2" data-database-technical-details>
          <summary className="cursor-pointer text-sm font-medium">{technicalDetailsLabel}</summary>
          <code className="mt-2 block break-all text-xs leading-5 text-[var(--zc-text-tertiary)]">{technicalError}</code>
        </details>
      </div>
    </BootstrapFrame>
  );
}
