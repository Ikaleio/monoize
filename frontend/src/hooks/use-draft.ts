import { useState } from "react";

/** Compare serializable form values with the snapshot at first edit, even during SWR refreshes. */
export function useDraft<T>(source: T, normalize: (value: T) => unknown = (value) => value) {
  const [draft, setDraft] = useState<{ initial: string; value: T } | null>(null);
  const update = (value: T) => {
    const initial = draft?.initial ?? JSON.stringify(normalize(source));
    setDraft(initial === JSON.stringify(normalize(value)) ? null : { initial, value });
  };
  return { value: draft ? draft.value : source, dirty: draft !== null, update, reset: () => setDraft(null) };
}
