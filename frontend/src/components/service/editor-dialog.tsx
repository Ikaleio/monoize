import { useState, type FormEvent, type ReactNode } from "react";
import type { TFunction } from "i18next";
import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogCancel,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { apiErrorMessage } from "@/lib/api-error";
import { cn } from "@/lib/utils";

/**
 * The frame every editor shares: a fixed header and footer around a body that scrolls, one submit
 * button, and a failure beside that button.
 */
export function EditorDialog({
  open,
  title,
  description,
  submitLabel,
  className,
  dirty,
  ready = true,
  describeError = apiErrorMessage,
  onSubmit,
  onClose,
  children,
}: {
  open: boolean;
  title: string;
  description?: ReactNode;
  submitLabel?: string;
  className?: string;
  dirty: boolean;
  /** False while what the user confirms is still loading. */
  ready?: boolean;
  /** Words for a refusal that needs to know what was being saved. */
  describeError?: (error: unknown, t: TFunction) => string;
  /** Returns false when a field is wrong. Resolves after the change is applied. */
  onSubmit: () => Promise<void> | false;
  onClose: () => void;
  children: ReactNode;
}) {
  const { t } = useTranslation();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const saved = onSubmit();
    if (!saved) return;
    setSaving(true);
    setError(null);
    try {
      await saved;
      onClose();
    } catch (reason) {
      setError(describeError(reason, t));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={(next) => !next && !saving && onClose()}>
      <DialogContent
        className={cn(
          "max-h-[calc(100dvh-3rem)] overflow-hidden p-0",
          className,
        )}
        dirty={dirty && !saving}
        aria-describedby={description ? undefined : ""}
        // `autoFocus` would move the focus before the dialog has noted where to return it.
        onOpenAutoFocus={(event) => {
          const field = (
            event.target as HTMLElement
          ).querySelector<HTMLElement>("[data-autofocus]");
          if (!field) return;
          event.preventDefault();
          field.focus();
        }}
      >
        <form
          noValidate
          onSubmit={submit}
          className="flex min-h-0 flex-1 flex-col"
        >
          <DialogHeader className="shrink-0 border-b px-6 py-4">
            <DialogTitle>{title}</DialogTitle>
            {description && (
              <DialogDescription className="[overflow-wrap:anywhere]">
                {description}
              </DialogDescription>
            )}
          </DialogHeader>
          <div className="relative min-h-0 flex-1 overflow-y-auto px-6 py-4">
            {children}
          </div>
          {error && (
            <Alert
              variant="destructive"
              className="mx-6 mb-4 w-auto shrink-0 py-3"
            >
              <AlertDescription className="whitespace-pre-line">
                {error}
              </AlertDescription>
            </Alert>
          )}
          <DialogFooter className="shrink-0 border-t px-6 py-4">
            <DialogCancel disabled={saving} />
            <Button type="submit" disabled={saving || !ready}>
              {saving && <Loader2 className="animate-spin" aria-hidden />}
              {saving ? t("common.saving") : (submitLabel ?? t("common.save"))}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
