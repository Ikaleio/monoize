import { useId, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { CalendarClock, CheckCircle2, Ticket } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogCancel,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Field, FieldError, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { DashboardApiError } from "@/lib/api";
import { redeemCode, type Redemption } from "@/lib/api-codes";
import { apiErrorMessage } from "@/lib/api-error";
import { formatUsdDecimal } from "@/lib/exact-decimal";
import { formatDateTime } from "@/lib/format-time";

function formatExactUsd(value: string): string {
  const decimals = Math.min(9, Math.max(2, value.split(".")[1]?.length ?? 0));
  return formatUsdDecimal(value, decimals);
}

function RedemptionResult({
  result,
  onClose,
}: {
  result: Redemption;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const hasCredit = result.credit_nano_usd !== "0";
  return (
    <>
      <div role="status" className="space-y-3 [overflow-wrap:anywhere]">
        <div className="space-y-3 rounded-lg border bg-muted/40 p-4">
          {hasCredit && (
            <div>
              <p className="text-sm text-muted-foreground">
                {t("codes.receivedCreditLabel")}
              </p>
              <p className="mt-1 flex items-baseline gap-1.5">
                <span className="text-2xl font-semibold tracking-tight tabular-nums text-success">
                  +{formatExactUsd(result.credit_usd)}
                </span>
                <span className="text-sm text-muted-foreground">USD</span>
              </p>
            </div>
          )}
          {result.plan && (
            <div className={hasCredit ? "border-t pt-3" : undefined}>
              <p className="text-sm text-muted-foreground">
                {t("codes.receivedPlanLabel")}
              </p>
              <p className="mt-1 text-lg font-semibold leading-snug text-foreground">
                {result.plan.name}
              </p>
              <p className="mt-1 flex items-center gap-1.5 text-sm tabular-nums text-muted-foreground">
                <CalendarClock aria-hidden className="size-4 shrink-0" />
                <span>
                  {t("codes.planActiveUntil", {
                    expires: formatDateTime(result.plan.expires_at),
                  })}
                </span>
              </p>
            </div>
          )}
        </div>
        <p className="flex items-baseline justify-between gap-3 px-1 text-sm text-muted-foreground">
          <span>{t("codes.newBalanceLabel")}</span>
          <span className="font-medium tabular-nums text-foreground">
            {formatExactUsd(result.balance_usd)} USD
          </span>
        </p>
      </div>
      <DialogFooter className="p-1.5">
        <Button autoFocus onClick={onClose}>
          {t("common.close")}
        </Button>
      </DialogFooter>
    </>
  );
}

function RedeemCodeForm({
  inputRef,
  code,
  pending,
  error,
  onCodeChange,
  onSubmit,
}: {
  inputRef: RefObject<HTMLInputElement | null>;
  code: string;
  pending: boolean;
  error: string;
  onCodeChange: (value: string) => void;
  onSubmit: () => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  return (
    <form
      className="flex flex-col gap-5 p-1"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit();
      }}
    >
      <Field>
        <FieldLabel htmlFor={id}>{t("codes.redemptionCode")}</FieldLabel>
        <Input
          id={id}
          ref={inputRef}
          required
          readOnly={pending}
          value={code}
          autoComplete="off"
          autoCapitalize="characters"
          spellCheck={false}
          className="font-mono"
          aria-invalid={!!error}
          aria-describedby={error ? `${id}-error` : undefined}
          onChange={(event) => onCodeChange(event.target.value)}
        />
        <FieldError id={`${id}-error`}>{error}</FieldError>
      </Field>
      <DialogFooter className="p-1.5">
        <DialogCancel disabled={pending} />
        <Button type="submit" disabled={pending || !code.trim()}>
          {t(pending ? "common.loading" : "codes.redeem")}
        </Button>
      </DialogFooter>
    </form>
  );
}

export function RedeemCode() {
  const { t } = useTranslation();
  const input = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [code, setCode] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState<Redemption>();

  const submit = async () => {
    if (pending || !code.trim()) return;
    setPending(true);
    setError("");
    try {
      setResult(await redeemCode(code.trim()));
    } catch (err) {
      const reason = err instanceof DashboardApiError ? err.code : "";
      if (reason === "active_subscription_exists")
        setError(t("codes.activeSubscription"));
      else if (reason === "plan_not_available")
        setError(t("codes.redeemPlanUnavailable"));
      else setError(apiErrorMessage(err, t));
      input.current?.focus();
    } finally {
      setPending(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (pending) return;
        if (next) {
          setCode("");
          setResult(undefined);
          setError("");
        }
        setOpen(next);
      }}
    >
      <DialogTrigger asChild>
        <Button type="button" variant="outline" className="max-sm:min-h-11">
          <Ticket aria-hidden />
          {t("codes.redeem")}
        </Button>
      </DialogTrigger>
      <DialogContent
        className="max-w-md"
        {...(result ? { "aria-describedby": undefined } : {})}
      >
        <DialogHeader>
          <DialogTitle
            className={result ? "flex items-center gap-2" : undefined}
          >
            {result && (
              <CheckCircle2
                aria-hidden
                className="size-5 shrink-0 text-success"
              />
            )}
            {t(result ? "codes.redeemed" : "codes.redeem")}
          </DialogTitle>
          {!result && (
            <DialogDescription>{t("codes.redeemHelp")}</DialogDescription>
          )}
        </DialogHeader>
        {result ? (
          <RedemptionResult result={result} onClose={() => setOpen(false)} />
        ) : (
          <RedeemCodeForm
            inputRef={input}
            code={code}
            pending={pending}
            error={error}
            onCodeChange={(value) => {
              setCode(value);
              setError("");
            }}
            onSubmit={() => void submit()}
          />
        )}
      </DialogContent>
    </Dialog>
  );
}
