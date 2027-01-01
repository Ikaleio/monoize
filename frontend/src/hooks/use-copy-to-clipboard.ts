import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { writeClipboard } from "@/lib/clipboard";

const COPIED_FEEDBACK_MS = 2000;

/** Returns a dismissal callback so a page cannot leave its text behind on navigation. */
export const ManualCopyContext = createContext<
  ((text: string) => () => void) | null
>(null);

/** Show success for two seconds, or offer a manual copy when the browser blocks writing. */
export function useCopyToClipboard() {
  const { t } = useTranslation();
  const manual = useContext(ManualCopyContext);
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  const dismiss = useRef<(() => void) | undefined>(undefined);
  const attempt = useRef<number | null>(0);

  useEffect(() => {
    attempt.current = 0;
    return () => {
      attempt.current = null;
      window.clearTimeout(timer.current);
      dismiss.current?.();
    };
  }, []);

  const copy = useCallback(
    async (text: string) => {
      // A capture download can finish after the user leaves the page.
      if (attempt.current === null) return;
      const current = ++attempt.current;
      const success = await writeClipboard(text);
      if (attempt.current !== current) return;
      window.clearTimeout(timer.current);
      setCopied(success);
      if (!success) {
        if (manual) dismiss.current = manual(text);
        else toast.error(t("common.copyFailed"));
        return;
      }
      timer.current = window.setTimeout(
        () => setCopied(false),
        COPIED_FEEDBACK_MS,
      );
    },
    [manual, t],
  );

  return { copied, copy };
}
