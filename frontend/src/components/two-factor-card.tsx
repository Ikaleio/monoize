import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { Copy, Download, ShieldCheck } from "lucide-react";
import { QRCodeSVG } from "qrcode.react";
import { toast } from "sonner";
import { mutate } from "swr";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import { useAuth } from "@/hooks/use-auth";
import { api, DashboardApiError } from "@/lib/api";
import { apiErrorMessage } from "@/lib/api-error";
import { SWR_KEYS } from "@/lib/swr";

type Step =
  | { action: "setup" | "disable" | "regenerate" }
  | { action: "confirm"; secret: string; uri: string }
  | { action: "saved"; codes: string[] };

function download(codes: string[]) {
  const href = URL.createObjectURL(
    new Blob([codes.join("\n") + "\n"], { type: "text/plain" }),
  );
  const link = document.createElement("a");
  link.href = href;
  link.download = "monoize-recovery-codes.txt";
  link.click();
  setTimeout(() => URL.revokeObjectURL(href), 1000);
}

export function TwoFactorCard() {
  const { t } = useTranslation();
  const { user, refreshUser } = useAuth();
  const [step, setStep] = useState<Step | null>(null);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const id = useId();
  const password = step?.action === "setup";
  const enabled = user?.two_factor_enabled;

  function close() {
    setStep(null);
    setInput("");
    setError("");
  }

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      toast.success(t("common.copied"));
    } catch {
      toast.error(t("common.copyFailed"));
    }
  }

  async function submit(event: React.FormEvent) {
    event.preventDefault();
    if (!user || !step || step.action === "saved" || busy) return;
    setBusy(true);
    setError("");
    try {
      if (step.action === "setup") {
        const setup = await api.setupTwoFactor(input);
        setStep({ action: "confirm", ...setup });
      } else {
        const next = step.action !== "disable";
        if (next !== enabled) {
          await mutate(
            SWR_KEYS.ME,
            { ...user, two_factor_enabled: next },
            false,
          );
        }
        const result = await api.manageTwoFactor(step.action, input.trim());
        if (result.recovery_codes) {
          setStep({ action: "saved", codes: result.recovery_codes });
        } else {
          close();
          toast.success(t("twoFactor.disabled"));
        }
        void mutate(SWR_KEYS.USERS);
      }
    } catch (err) {
      if (
        err instanceof DashboardApiError &&
        ["two_factor_expired", "two_factor_locked"].includes(err.code)
      ) {
        close();
        toast.error(apiErrorMessage(err, t));
      } else {
        if (user) await mutate(SWR_KEYS.ME, user, false);
        setError(apiErrorMessage(err, t));
      }
    } finally {
      setInput("");
      setBusy(false);
      void refreshUser();
    }
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex flex-wrap items-center gap-2">
          <ShieldCheck className="size-5" aria-hidden />
          {t("twoFactor.title")}
          {user && (
            <Badge variant={enabled ? "default" : "secondary"}>
              {t(enabled ? "common.enabled" : "common.disabled")}
            </Badge>
          )}
        </CardTitle>
        <CardDescription>{t("twoFactor.description")}</CardDescription>
      </CardHeader>
      <CardContent className="flex flex-wrap gap-2">
        {!user ? (
          <Skeleton className="h-9 w-40" />
        ) : enabled ? (
          <>
            <Button
              variant="outline"
              onClick={() => setStep({ action: "regenerate" })}
            >
              {t("twoFactor.regenerate")}
            </Button>
            <Button
              variant="outline"
              className="text-error-foreground"
              onClick={() => setStep({ action: "disable" })}
            >
              {t("twoFactor.disable")}
            </Button>
          </>
        ) : (
          <Button onClick={() => setStep({ action: "setup" })}>
            {t("twoFactor.setup")}
          </Button>
        )}
      </CardContent>
      <Dialog
        open={!!step}
        onOpenChange={(open) => {
          if (!open && !busy) close();
        }}
      >
        {step && (
          <DialogContent dirty={step.action === "saved"}>
            <DialogHeader>
              <DialogTitle>{t(`twoFactor.${step.action}`)}</DialogTitle>
              <DialogDescription>
                {t(`twoFactor.${step.action}Hint`)}
              </DialogDescription>
            </DialogHeader>
            {step.action === "saved" ? (
              <>
                <div className="grid gap-1 rounded-md border bg-muted p-3 text-center font-mono text-sm tabular-nums select-all">
                  {step.codes.map((code) => (
                    <div key={code}>{code}</div>
                  ))}
                </div>
                <div className="flex flex-wrap gap-2">
                  <Button
                    variant="outline"
                    onClick={() => void copy(step.codes.join("\n"))}
                  >
                    <Copy />
                    {t("twoFactor.copy")}
                  </Button>
                  <Button
                    variant="outline"
                    onClick={() => download(step.codes)}
                  >
                    <Download />
                    {t("twoFactor.download")}
                  </Button>
                </div>
                <DialogFooter>
                  <Button onClick={close}>{t("twoFactor.done")}</Button>
                </DialogFooter>
              </>
            ) : (
              <form onSubmit={submit} className="space-y-4">
                {step.action === "confirm" && (
                  <div className="space-y-2">
                    <QRCodeSVG
                      value={step.uri}
                      size={196}
                      marginSize={4}
                      className="mx-auto"
                      title={t("twoFactor.title")}
                    />
                    <p className="text-sm text-muted-foreground">
                      {t("twoFactor.secret")}
                    </p>
                    <div className="flex items-center gap-2 rounded-md border px-3 py-1">
                      <code className="flex-1 break-all text-sm select-all">
                        {step.secret}
                      </code>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        aria-label={t("common.copy")}
                        onClick={() => void copy(step.secret)}
                      >
                        <Copy />
                      </Button>
                    </div>
                  </div>
                )}
                <div className="space-y-2">
                  <Label htmlFor={id}>
                    {t(
                      password
                        ? "userSettings.currentPassword"
                        : "twoFactor.code",
                    )}
                  </Label>
                  <Input
                    key={step.action}
                    id={id}
                    autoFocus
                    required
                    disabled={busy}
                    type={password ? "password" : "text"}
                    autoComplete={
                      password ? "current-password" : "one-time-code"
                    }
                    inputMode={password ? "text" : "numeric"}
                    maxLength={password ? undefined : 6}
                    placeholder={password ? undefined : "000000"}
                    value={input}
                    aria-invalid={!!error}
                    onChange={(e) => {
                      setInput(e.target.value);
                      setError("");
                    }}
                  />
                  {error && <FieldError>{error}</FieldError>}
                </div>
                <DialogFooter>
                  <Button
                    type="button"
                    variant="outline"
                    disabled={busy}
                    onClick={close}
                  >
                    {t("common.cancel")}
                  </Button>
                  <Button
                    type="submit"
                    variant={
                      step.action === "disable" ? "destructive" : "default"
                    }
                    disabled={
                      busy || (password ? !input : !/^\d{6}$/.test(input))
                    }
                  >
                    {t(
                      busy
                        ? "common.loading"
                        : password
                          ? "twoFactor.next"
                          : `twoFactor.${step.action}`,
                    )}
                  </Button>
                </DialogFooter>
              </form>
            )}
          </DialogContent>
        )}
      </Dialog>
    </Card>
  );
}
