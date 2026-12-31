export interface VaultPaginationSources {
  viewSource: string;
  storeSource: string;
  componentSources?: Record<string, string>;
}

export function findVaultPaginationArchitectureViolations(
  sources: VaultPaginationSources
): string[];

export function findLibraryPaginationArchitectureViolations(
  sources: Record<"mode" | "owner" | "controller" | "interaction" | "list" | "grid" | "storeSource", string>
): string[];
