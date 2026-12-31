import { Check } from "lucide-react";
import { createContext, useContext } from "react";

export const PlainSelectionContext = createContext<(() => void) | undefined>(undefined);

/** The enclosing option or gridcell owns keyboard focus and aria-selected. */
export function FileSelectionToggle({ selected }: { selected: boolean }) {
  const checkSelectedRow = useContext(PlainSelectionContext);
  const checked = selected && !checkSelectedRow;
  return (
    <span className="shared-file-list-select-cell" data-row-select-toggle="true" aria-hidden="true"
      onClick={selected && checkSelectedRow ? event => {
        event.stopPropagation();
        checkSelectedRow();
      } : undefined}>
      <span className="shared-file-list-checkbox" data-checked={checked ? "true" : "false"}>
        {checked ? <Check size={9} strokeWidth={3} /> : null}
      </span>
    </span>
  );
}
