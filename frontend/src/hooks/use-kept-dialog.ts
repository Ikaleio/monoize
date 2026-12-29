import { useState } from "react";

/**
 * The state of a dialog about one item. A closed dialog keeps its item until the next one, so that
 * it can animate out and return the focus. `key` starts each opening with fresh fields.
 */
export function useKeptDialog<T>(none: T) {
  const [state, setState] = useState({ open: false, key: 0, item: none });
  return {
    ...state,
    show: (item: T) =>
      setState((current) => ({ open: true, key: current.key + 1, item })),
    close: () => setState((current) => ({ ...current, open: false })),
  };
}
