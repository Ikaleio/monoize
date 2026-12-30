import { useId } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { FieldDescription, FieldError } from "@/components/ui/field";
import { Label } from "@/components/ui/label";
import type { useEmailCode } from "@/hooks/use-email-code";

export function EmailCodeField({
  state,
  busy,
  resending,
  resend,
  onCodeChange,
}: {
  state: ReturnType<typeof useEmailCode>;
  busy: boolean;
  resending?: boolean;
  resend: () => void;
  onCodeChange?: () => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const { input, error, code, setCode, setError, seconds } = state;
  return (
    <div className="min-w-0 space-y-2">
      <Label htmlFor={id}>{t("mail.code")}</Label>
      <div className="flex items-center gap-2">
        <Input
          autoFocus
          id={id}
          ref={input}
          name="email_code"
          inputMode="numeric"
          autoComplete="one-time-code"
          className="min-w-0 flex-1 font-mono tracking-widest"
          readOnly={busy}
          aria-invalid={!!error}
          aria-describedby={id + "-hint"}
          value={code}
          required
          onChange={(event) => {
            setCode(event.target.value);
            setError("");
            onCodeChange?.();
          }}
        />
        <Button
          type="button"
          variant="outline"
          className="shrink-0 whitespace-nowrap tabular-nums"
          disabled={busy || seconds > 0}
          onClick={resend}
        >
          {resending
            ? t("mail.sending")
            : seconds
              ? t("mail.resendIn", { seconds })
              : t("mail.resend")}
        </Button>
      </div>
      {error ? (
        <FieldError id={id + "-hint"}>{t(error)}</FieldError>
      ) : (
        <FieldDescription id={id + "-hint"} role="status">
          {t("mail.codeHint")}
        </FieldDescription>
      )}
    </div>
  );
}
