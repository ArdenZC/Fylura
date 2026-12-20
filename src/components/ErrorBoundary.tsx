import { Component, type ReactNode } from "react";
import { useI18nContext, useNavigationContext } from "../contexts/AppContexts";
import { maturityCopy, type MaturityCopy } from "../i18n/maturityCopy";
import { buttonSecondary, cn, focusVisibleState, buttonPrimary } from "../utils/tw";

interface Props {
  children: ReactNode;
  fallbackLabel?: string;
}

interface BoundaryProps extends Props {
  copy: MaturityCopy;
  fallbackActionLabel: string;
  onFallback: () => void;
}

interface State {
  error: Error | null;
}

class RecoverableViewErrorBoundary extends Component<BoundaryProps, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  private retry = () => {
    this.setState({ error: null });
  };

  private fallback = () => {
    this.setState({ error: null });
    this.props.onFallback();
  };

  render() {
    const { error } = this.state;
    if (error) {
      const { copy } = this.props;
      return (
        <section className="grid h-full min-h-0 min-w-0 grid-cols-1 place-items-center overflow-auto overscroll-contain px-4 py-6" role="alert" data-view-error-boundary>
          <div className="grid w-full max-w-xl gap-4 rounded-[var(--zc-radius-panel)] border border-[var(--zc-border)] bg-[var(--zc-surface)] p-5 shadow-[var(--zc-shadow-raised)]">
            <div>
              <strong className="block text-base font-semibold text-[var(--zc-text-primary)]">
                {this.props.fallbackLabel ?? copy.viewErrorTitle}
              </strong>
              <p className="mt-2 text-sm leading-6 text-[var(--zc-text-secondary)]">{copy.viewErrorDescription}</p>
            </div>
            <div className="flex flex-wrap gap-2">
              <button type="button" className={buttonPrimary} onClick={this.retry}>{copy.retry}</button>
              <button type="button" className={buttonSecondary} onClick={this.fallback}>{this.props.fallbackActionLabel}</button>
            </div>
            <details className="rounded-[var(--zc-radius-control)] border border-[var(--zc-divider)] px-3 py-2" data-view-error-technical-details>
              <summary className={cn("cursor-pointer text-xs font-medium text-[var(--zc-text-secondary)]", focusVisibleState)}>{copy.technicalDetails}</summary>
              <code tabIndex={0} className={cn("mt-2 block max-h-[30dvh] overflow-auto whitespace-pre-wrap break-all text-xs leading-5 text-[var(--zc-text-tertiary)]", focusVisibleState)}>{error.message}</code>
            </details>
          </div>
        </section>
      );
    }

    return this.props.children;
  }
}

export function ViewErrorBoundary(props: Props) {
  const { language } = useI18nContext();
  const { view, setView } = useNavigationContext();
  const copy = maturityCopy(language);
  const overviewFailed = view === "scanner";
  return (
    <RecoverableViewErrorBoundary
      {...props}
      copy={copy}
      fallbackActionLabel={overviewFailed ? copy.openSettings : copy.backToOverview}
      onFallback={() => setView(overviewFailed ? "settings" : "scanner")}
    />
  );
}
