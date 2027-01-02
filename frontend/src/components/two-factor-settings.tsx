import { useId, useRef, useState, type FormEvent } from "react";
import { Check, Copy, Download } from "lucide-react";
import { QRCodeSVG } from "qrcode.react";
import { useAccountMethods } from "@/lib/oauth";
import { useTranslation } from "react-i18next";
import { mutate } from "swr";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { CopyButton } from "@/components/ui/copy-button";
import {
  Dialog,
  DialogCancel,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Field, FieldError, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { useAuth } from "@/hooks/use-auth";
import { useCopyToClipboard } from "@/hooks/use-copy-to-clipboard";
import { api, DashboardApiError, type User } from "@/lib/api";
import { apiErrorMessage, toastApiError } from "@/lib/api-error";
import { SWR_KEYS } from "@/lib/swr";

type Step =
  | { action: "setup" | "disable" | "regenerate" }
  | { action: "confirm"; secret: string; uri: string }
  | { action: "saved"; codes: string[] };

function RecoveryCodes({ codes, onDone }: { codes: string[]; onDone: () => void }) {
  const { t } = useTranslation();
  const { copy, copied } = useCopyToClipboard();
  const text = codes.join("\n");

  return (
    <AlertDialog
      open
      onOpenChange={(open) => {
        if (!open) onDone();
      }}
    >
      <AlertDialogContent onEscapeKeyDown={(event) => event.preventDefault()}>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("twoFactor.saved")}</AlertDialogTitle>
          <AlertDialogDescription>{t("twoFactor.savedHint")}</AlertDialogDescription>
        </AlertDialogHeader>
        <div className="grid select-all gap-1 rounded-md bg-muted p-3 text-center font-mono text-sm tabular-nums">
          {codes.map((code) => (
            <div key={code}>{code}</div>
          ))}
        </div>
        <div className="flex flex-wrap justify-center gap-2">
          <Button variant="outline" onClick={() => void copy(text)}>
            {copied ? <Check /> : <Copy />}
            {t(copied ? "common.copied" : "twoFactor.copy")}
          </Button>
          <Button variant="outline" asChild>
            <a
              download="monoize-recovery-codes.txt"
              href={`data:text/plain;charset=utf-8,${encodeURIComponent(text)}`}
            >
              <Download />
              {t("twoFactor.download")}
            </a>
          </Button>
        </div>
        <AlertDialogFooter>
          <AlertDialogAction>{t("twoFactor.done")}</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

function useTwoFactorSettings() {
  const { data: methods } = useAccountMethods();
  const { t } = useTranslation();
  const { user, refreshUser } = useAuth();
  const [step, setStep] = useState<Step | null>(null);
  const [input, setInput] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const id = useId();
  const field = useRef<HTMLInputElement>(null);
  const password = step?.action === "setup";
  const valid = password ? (methods?.verified || input.length > 0) : /^\d{6}$/.test(input);

  function close() {
    setStep(null);
    setInput("");
    setError("");
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!user || !step || step.action === "saved" || !valid || busy) return;
    setBusy(true);
    setError("");
    try {
      const { action } = step;
      if (action === "setup") {
        const setup = await api.setupTwoFactor(input);
        setStep({ action: "confirm", ...setup });
        return;
      }
      const next = { ...user, two_factor_enabled: action !== "disable" };
      await mutate<User>(
        SWR_KEYS.ME,
        async () => {
          const { recovery_codes } = await api.manageTwoFactor(action, input);
          setStep(recovery_codes ? { action: "saved", codes: recovery_codes } : null);
          return next;
        },
        { optimisticData: next, rollbackOnError: true },
      );
      void mutate(SWR_KEYS.USERS);
    } catch (err) {
      if (
        err instanceof DashboardApiError &&
        ["two_factor_expired", "two_factor_locked"].includes(err.code)
      ) {
        close();
        toastApiError(err, t);
        void refreshUser();
      } else {
        setError(apiErrorMessage(err, t));
        field.current?.focus();
      }
    } finally {
      setInput("");
      setBusy(false);
    }
  }

  return { methods, user, step, setStep, input, setInput, error, setError, busy, close, submit, id, field, valid, password };
}

export function TwoFactorSettings() {
  const { t } = useTranslation();
  const { methods, user, step, setStep, input, setInput, error, setError, busy, close, submit, id, field, valid, password } = useTwoFactorSettings();
  return (
    <div className="flex flex-wrap items-center justify-between gap-3">
      <span className="text-sm font-medium">{t("twoFactor.title")}</span>
      {!user ? (
        <Skeleton className="h-9 w-32" />
      ) : user.two_factor_enabled ? (
        <div className="flex flex-wrap gap-2">
          <Button variant="outline" onClick={() => setStep({ action: "regenerate" })}>
            {t("twoFactor.regenerate")}
          </Button>
          <Button
            variant="outline"
            className="text-error-foreground"
            onClick={() => setStep({ action: "disable" })}
          >
            {t("twoFactor.turnOff")}
          </Button>
        </div>
      ) : (
        <Button variant="outline" disabled={!methods?.has_password && !methods?.verified} onClick={() => setStep({ action: "setup" })}>
          {t("twoFactor.turnOn")}
        </Button>
      )}
      {step?.action === "saved" ? (
        <RecoveryCodes codes={step.codes} onDone={close} />
      ) : (
        <Dialog
          open={step !== null}
          onOpenChange={(open) => {
            if (!open && !busy) close();
          }}
        >
          {step && (
            <DialogContent
              aria-describedby={password ? undefined : `${id}-hint`}
              className="max-h-[calc(100dvh-2rem)] sm:max-h-[calc(100dvh-3rem)]"
            >
              <DialogHeader>
                <DialogTitle>{t(`twoFactor.${step.action}`)}</DialogTitle>
                {!password && (
                  <DialogDescription id={`${id}-hint`}>
                    {t(`twoFactor.${step.action}Hint`)}
                  </DialogDescription>
                )}
              </DialogHeader>
              <form noValidate onSubmit={submit} className="flex min-h-0 flex-col gap-4">
                <div className="space-y-4 overflow-y-auto overscroll-contain p-1 scrollbar-gutter-stable">
                  {step.action === "confirm" && (
                    <>
                      <QRCodeSVG
                        value={step.uri}
                        size={196}
                        marginSize={4}
                        className="mx-auto"
                        title={t("twoFactor.setup")}
                      />
                      <div className="flex items-center gap-2 rounded-md border px-3 py-1">
                        <code className="min-w-0 flex-1 select-all break-all text-sm">{step.secret}</code>
                        <CopyButton value={step.secret} />
                      </div>
                    </>
                  )}
                  {password && !methods?.has_password ? <p className="text-sm">{error || t("oauth.verified")}</p> : <Field data-invalid={!!error}>
                    <FieldLabel htmlFor={id}>
                      {t(password ? "userSettings.currentPassword" : "twoFactor.code")}
                    </FieldLabel>
                    <Input
                      key={step.action}
                      id={id}
                      ref={field}
                      autoFocus
                      readOnly={busy}
                      type={password ? "password" : "text"}
                      autoComplete={password ? "current-password" : "one-time-code"}
                      inputMode={password ? "text" : "numeric"}
                      maxLength={password ? undefined : 6}
                      value={input}
                      aria-invalid={!!error}
                      onChange={(event) => {
                        setInput(event.target.value);
                        setError("");
                      }}
                    />
                    {error && <FieldError>{error}</FieldError>}
                  </Field>}
                </div>
                <DialogFooter>
                  <DialogCancel disabled={busy} />
                  <Button
                    type="submit"
                    variant={step.action === "disable" ? "destructive" : "default"}
                    disabled={busy || !valid}
                  >
                    {t(busy ? "common.loading" : password ? "twoFactor.next" : "common.confirm")}
                  </Button>
                </DialogFooter>
              </form>
            </DialogContent>
          )}
        </Dialog>
      )}
    </div>
  );
}
