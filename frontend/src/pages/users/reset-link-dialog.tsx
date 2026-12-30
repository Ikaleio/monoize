import { useEffect, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { Check, Copy } from "lucide-react";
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
import { useCopyToClipboard } from "@/hooks/use-copy-to-clipboard";
import type { User } from "@/lib/api";
import { toastApiError } from "@/lib/api-error";
import { createResetLink, type PasswordResetLink } from "@/lib/api-mail";
import { formatDateTime } from "@/lib/format-time";

export function ResetLinkDialog({
  user,
  trigger,
  onClose,
}: {
  user: User;
  trigger: RefObject<HTMLButtonElement | null>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { copy, copied } = useCopyToClipboard();
  const copyRef = useRef<HTMLButtonElement>(null);
  const [result, setResult] = useState<PasswordResetLink>();
  const [busy, setBusy] = useState(false);
  const link = result
    ? `${window.location.origin}/reset-password#token=${encodeURIComponent(result.token)}`
    : "";
  const guardDismiss = Boolean(result) || busy;

  useEffect(() => {
    if (result) copyRef.current?.focus();
  }, [result]);

  async function create() {
    setBusy(true);
    try {
      setResult(await createResetLink(user.id));
    } catch (error) {
      toastApiError(error, t);
    } finally {
      setBusy(false);
    }
  }
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        onInteractOutside={(event) => {
          if (guardDismiss) event.preventDefault();
        }}
        onEscapeKeyDown={(event) => {
          if (guardDismiss) event.preventDefault();
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          trigger.current?.focus();
        }}
      >
        <DialogHeader>
          <DialogTitle className="[overflow-wrap:anywhere]">
            {t("mail.resetLink")} · {user.username}
          </DialogTitle>
          <DialogDescription role="status">
            {result
              ? t("mail.shareLink", { date: formatDateTime(result.expires_at) })
              : t("mail.createHint")}
          </DialogDescription>
        </DialogHeader>
        {result && (
          <div className="min-w-0 rounded-md border bg-muted p-3">
            <code
              dir="ltr"
              className="block min-w-0 select-all break-all text-sm"
            >
              {link}
            </code>
          </div>
        )}
        <DialogFooter className="p-1.5">
          {result ? (
            <>
              <Button type="button" variant="outline" onClick={onClose}>
                {t("common.close")}
              </Button>
              <Button
                ref={copyRef}
                type="button"
                autoFocus
                onClick={() => void copy(link)}
              >
                {copied ? <Check aria-hidden /> : <Copy aria-hidden />}
                {t(copied ? "common.copied" : "codes.copyOneLink")}
              </Button>
            </>
          ) : (
            <>
              <DialogCancel disabled={busy} />
              <Button
                type="button"
                disabled={busy}
                onClick={() => void create()}
              >
                {t(busy ? "common.creating" : "mail.createLink")}
              </Button>
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
