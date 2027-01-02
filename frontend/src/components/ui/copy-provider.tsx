import { useCallback, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ManualCopyContext } from "@/hooks/use-copy-to-clipboard";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Textarea } from "@/components/ui/textarea";

/** Keep uncopyable values out of notifications and remove them when their owner unmounts. */
export function CopyProvider({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const field = useRef<HTMLTextAreaElement>(null);
  const [request, setRequest] = useState<{ id: symbol; text: string } | null>(
    null,
  );
  const show = useCallback((text: string) => {
    const id = Symbol();
    setRequest({ id, text });
    return () => setRequest((current) => (current?.id === id ? null : current));
  }, []);

  return (
    <ManualCopyContext.Provider value={show}>
      {children}
      {request && (
        <Dialog open onOpenChange={(open) => !open && setRequest(null)}>
          <DialogContent
            onOpenAutoFocus={(event) => {
              event.preventDefault();
              field.current?.focus();
              field.current?.select();
            }}
          >
            <DialogHeader>
              <DialogTitle>{t("common.copyFailed")}</DialogTitle>
              <DialogDescription>
                {t("common.copyManuallyHint")}
              </DialogDescription>
            </DialogHeader>
            <Textarea
              ref={field}
              aria-label={t("common.copyManually")}
              className="font-mono"
              rows={5}
              dir="auto"
              readOnly
              spellCheck={false}
              autoComplete="off"
              value={request.text}
            />
          </DialogContent>
        </Dialog>
      )}
    </ManualCopyContext.Provider>
  );
}
