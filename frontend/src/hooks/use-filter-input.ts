import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ChangeEvent,
  type KeyboardEvent,
} from "react";

/** Keep typing local while router navigation is pending. Never commit an unfinished composition. */
export function useFilterInput(
  applied: string,
  onApply: (value: string) => void,
  normalize: (value: string) => string = (value) => value.trim(),
  delayMs = 300,
) {
  const [text, setText] = useState(applied);
  const [previous, setPrevious] = useState(applied);
  const [composing, setComposing] = useState(false);
  const pending = normalize(text) !== applied;
  if (previous !== applied) {
    setPrevious(applied);
    if (pending) setText(applied);
  }

  const commit = () => {
    if (pending && !composing) onApply(text.trim());
  };
  // Revalidation can replace the callback while a draft is waiting. Keep
  // the typed value with the timer, but apply it to the latest filters.
  const apply = useRef(onApply);
  useLayoutEffect(() => {
    apply.current = onApply;
  }, [onApply]);
  useEffect(() => {
    if (!pending || composing) return;
    const timer = window.setTimeout(() => apply.current(text.trim()), delayMs);
    return () => window.clearTimeout(timer);
  }, [text, pending, composing, delayMs]);

  const change = (next: string) => {
    setText(next);
    if (!next.trim() && applied && !composing) onApply("");
  };

  return {
    pending,
    draft: pending && !composing ? text.trim() : undefined,
    change,
    reset: () => setText(""),
    input: {
      value: text,
      onChange: (event: ChangeEvent<HTMLInputElement>) => {
        const next = event.target.value;
        change(next);
        if (
          !composing &&
          next.trim() &&
          (event.nativeEvent as InputEvent).inputType === "insertFromPaste" &&
          normalize(next) !== applied
        ) {
          onApply(next.trim());
        }
      },
      onKeyDown: (event: KeyboardEvent<HTMLInputElement>) => {
        if (event.key === "Enter" && !event.nativeEvent.isComposing) commit();
      },
      onCompositionStart: () => setComposing(true),
      onCompositionEnd: () => setComposing(false),
      onBlur: commit,
    },
  };
}
