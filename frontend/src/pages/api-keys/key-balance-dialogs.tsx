import { useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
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
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useAuth } from "@/hooks/use-auth";
import { DashboardApiError, type ApiKey } from "@/lib/api";
import { apiErrorMessage, toastApiError } from "@/lib/api-error";
import {
  formatNanoUsd,
  formatUsdDecimal,
  usdDecimalToNano,
} from "@/lib/exact-decimal";
import {
  transferToSubAccountAndRefresh,
  updateApiKeyOptimistic,
} from "@/lib/key-mutations";

function TransferPreviewLine({
  unlimited,
  accountNano,
  keyNano,
  deltaNano,
}: {
  unlimited: boolean;
  accountNano: bigint;
  keyNano: bigint;
  deltaNano: bigint;
}) {
  const { t } = useTranslation();
  return (
    <p className="text-sm tabular-nums">
      {unlimited
        ? t("apiKeys.transferPreviewUnlimited", {
            keyBefore: formatNanoUsd(keyNano, 2),
            keyAfter: formatNanoUsd(keyNano + deltaNano, 2),
          })
        : t("apiKeys.transferPreview", {
            accountBefore: formatNanoUsd(accountNano, 2),
            accountAfter: formatNanoUsd(accountNano - deltaNano, 2),
            keyBefore: formatNanoUsd(keyNano, 2),
            keyAfter: formatNanoUsd(keyNano + deltaNano, 2),
          })}
    </p>
  );
}

interface TransferDialogProps {
  apiKey: ApiKey | null;
  onClose: () => void;
}

/** User wallet → key sub-account transfer with a before/after preview. */
export function TransferDialog({ apiKey, onClose }: TransferDialogProps) {
  const { t } = useTranslation();
  const { user, refreshUser } = useAuth();
  const [amount, setAmount] = useState("");
  const [serverError, setServerError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const amountNano = usdDecimalToNano(amount);
  const amountValid = amountNano !== null && amountNano > 0n;
  const unlimited = user?.balance_unlimited ?? false;
  const accountNano = BigInt(user?.balance_nano_usd ?? "0");
  const keyNano = BigInt(apiKey?.sub_account_balance_nano_usd ?? "0");
  const exceeds = amountValid && !unlimited && amountNano > accountNano;
  const amountError =
    amount.trim() !== "" && !amountValid
      ? t("apiKeys.transferAmountInvalid")
      : exceeds
        ? t("apiKeys.transferExceedsBalance", {
            balance: formatNanoUsd(accountNano, 2),
          })
        : serverError;

  const close = () => {
    setAmount("");
    setServerError(null);
    onClose();
  };

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!apiKey || !amountValid || exceeds) return;
    setSubmitting(true);
    setServerError(null);
    try {
      await transferToSubAccountAndRefresh(apiKey.id, amount.trim());
      await refreshUser();
      toast.success(t("apiKeys.transferSuccess"));
      close();
    } catch (error) {
      if (
        error instanceof DashboardApiError &&
        error.code === "insufficient_balance"
      ) {
        setServerError(apiErrorMessage(error, t));
        await refreshUser();
      } else {
        toastApiError(error, t, t("apiKeys.transferFailed"));
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog open={apiKey !== null} onOpenChange={(open) => !open && close()}>
      <DialogContent dirty={amount.trim() !== ""} className="sm:max-w-md">
        <form
          noValidate
          onSubmit={(event) => void handleSubmit(event)}
          className="space-y-4"
        >
          <DialogHeader>
            <DialogTitle>{t("apiKeys.transferTitle")}</DialogTitle>
            <DialogDescription>
              {t("apiKeys.transferDescription", { name: apiKey?.name })}
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-2">
            <Label htmlFor="transfer-amount">
              {t("apiKeys.transferAmount")}
            </Label>
            <Input
              id="transfer-amount"
              type="text"
              inputMode="decimal"
              value={amount}
              aria-invalid={amountError ? true : undefined}
              onChange={(event) => {
                setAmount(event.target.value);
                setServerError(null);
              }}
              placeholder="1.00"
            />
            <p className="text-sm text-muted-foreground">
              {t("apiKeys.transferAmountHelp")}
            </p>
            {amountError ? <FieldError>{amountError}</FieldError> : null}
          </div>
          <TransferPreviewLine
            unlimited={unlimited}
            accountNano={accountNano}
            keyNano={keyNano}
            deltaNano={amountValid ? amountNano : 0n}
          />
          <DialogFooter>
            <DialogCancel />
            <Button
              type="submit"
              disabled={!amountValid || exceeds || submitting}
            >
              {t("apiKeys.transfer")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function BalanceDeltaHint({
  currentNano,
  nextNano,
}: {
  currentNano: bigint;
  nextNano: bigint | null;
}) {
  const { t } = useTranslation();
  if (nextNano === null || nextNano === currentNano) return null;
  const diff = nextNano - currentNano;
  return (
    <p className="text-sm tabular-nums text-muted-foreground">
      {formatNanoUsd(currentNano, 2)} → {formatNanoUsd(nextNano, 2)} ·{" "}
      {diff < 0n
        ? t("apiKeys.adjustRefundNote", { amount: formatNanoUsd(-diff, 2) })
        : t("apiKeys.adjustIncreaseNote", { amount: formatNanoUsd(diff, 2) })}
    </p>
  );
}

interface AdjustBalanceDialogProps {
  apiKey: ApiKey | null;
  keys: ApiKey[];
  onClose: () => void;
  onReload: () => Promise<ApiKey[] | undefined>;
}

/** Admin compare-and-set adjustment of a key's sub-account balance. */
export function AdjustBalanceDialog({
  apiKey,
  keys,
  onClose,
  onReload,
}: AdjustBalanceDialogProps) {
  const { t } = useTranslation();
  const { refreshUser } = useAuth();
  const [newBalance, setNewBalance] = useState("");
  const [expectedNano, setExpectedNano] = useState<string | null>(null);
  const [conflict, setConflict] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const currentNano = BigInt(
    expectedNano ?? apiKey?.sub_account_balance_nano_usd ?? "0",
  );
  const nextNano = usdDecimalToNano(newBalance, true);
  const inputError =
    newBalance.trim() !== "" && nextNano === null
      ? t("apiKeys.newBalanceInvalid")
      : conflict;
  const unchanged = nextNano === null || nextNano === currentNano;

  const close = () => {
    setNewBalance("");
    setExpectedNano(null);
    setConflict(null);
    onClose();
  };

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!apiKey || nextNano === null || unchanged) return;
    setSubmitting(true);
    setConflict(null);
    try {
      await updateApiKeyOptimistic(
        apiKey.id,
        {
          sub_account_balance_nano_usd: nextNano.toString(),
          expected_sub_account_balance_nano_usd: currentNano.toString(),
        },
        keys,
      );
      await refreshUser();
      toast.success(t("apiKeys.adjustSuccess"));
      close();
    } catch (error) {
      if (
        error instanceof DashboardApiError &&
        error.code === "balance_changed"
      ) {
        const fresh = (await onReload())?.find((key) => key.id === apiKey.id);
        if (fresh) {
          setExpectedNano(fresh.sub_account_balance_nano_usd);
          setConflict(
            t("apiKeys.balanceChanged", {
              amount: formatUsdDecimal(fresh.sub_account_balance_usd, 2),
            }),
          );
        } else {
          toastApiError(error, t);
        }
      } else {
        toastApiError(error, t, t("apiKeys.failedUpdate"));
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog open={apiKey !== null} onOpenChange={(open) => !open && close()}>
      <DialogContent dirty={newBalance.trim() !== ""} className="sm:max-w-md">
        <form
          noValidate
          onSubmit={(event) => void handleSubmit(event)}
          className="space-y-4"
        >
          <DialogHeader>
            <DialogTitle>{t("apiKeys.adjustTitle")}</DialogTitle>
            <DialogDescription>
              {t("apiKeys.adjustDescription", { name: apiKey?.name })}
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-2">
            <Label>{t("apiKeys.currentBalance")}</Label>
            <p className="text-sm tabular-nums">
              {formatNanoUsd(currentNano, 2)}
            </p>
          </div>
          <div className="space-y-2">
            <Label htmlFor="adjust-balance">{t("apiKeys.newBalance")}</Label>
            <Input
              id="adjust-balance"
              type="text"
              inputMode="decimal"
              value={newBalance}
              aria-invalid={inputError ? true : undefined}
              onChange={(event) => setNewBalance(event.target.value)}
              placeholder="0.00"
            />
            <BalanceDeltaHint currentNano={currentNano} nextNano={nextNano} />
            {inputError ? <FieldError>{inputError}</FieldError> : null}
          </div>
          <DialogFooter>
            <DialogCancel />
            <Button type="submit" disabled={unchanged || submitting}>
              {submitting ? t("common.saving") : t("common.save")}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
