import { useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { CaptchaField } from "@/components/auth-card";
import { Button } from "@/components/ui/button";
import { FieldDescription, FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { StatusAlert } from "@/components/ui/status";
import { useCaptcha } from "@/hooks/use-captcha";
import { useRetryAfter } from "@/hooks/use-email-code";
import { DashboardApiError } from "@/lib/api";
import { requestPasswordReset } from "@/lib/api-mail";
import { isValidEmail } from "@/lib/email";

const CAPTCHA_ERROR_KEYS: Record<string, string> = {
  captcha_required: "auth.errors.captchaRequired",
  captcha_invalid: "auth.captchaError",
  captcha_unavailable: "auth.captchaUnavailable",
};

function classifyResetError(err: unknown): {
  emailError?: string;
  error?: string;
  retryAfter?: number;
} {
  if (!(err instanceof DashboardApiError))
    return { error: "auth.errors.failed" };
  const retryAfter =
    err.retryAfterSeconds > 0 ? err.retryAfterSeconds : undefined;
  if (
    err.param === "email" ||
    err.code === "invalid_email" ||
    err.code === "email_required"
  ) {
    return { emailError: `apiErrors.${err.code}`, retryAfter };
  }
  if (Object.hasOwn(CAPTCHA_ERROR_KEYS, err.code)) {
    return { error: CAPTCHA_ERROR_KEYS[err.code], retryAfter };
  }
  return { error: `apiErrors.${err.code}`, retryAfter };
}

function usePasswordResetRequest() {
  const emailRef = useRef<HTMLInputElement>(null);
  const [email, setEmail] = useState("");
  const [sent, setSent] = useState(false);
  const [busy, setBusy] = useState(false);
  const [emailError, setEmailError] = useState("");
  const [error, setError] = useState("");
  const captcha = useCaptcha(setError);
  const retry = useRetryAfter();
  const disabled = captcha.settings.data?.email_enabled === false;

  async function request(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy || disabled || retry.seconds) return;
    setEmailError("");
    setError("");
    if (!isValidEmail(email.trim())) {
      setEmailError("userSettings.errors.invalidEmail");
      emailRef.current?.focus();
      return;
    }
    if (!captcha.ready()) return;
    setBusy(true);
    try {
      await requestPasswordReset(email.trim(), captcha.captchaToken);
      setSent(true);
    } catch (err) {
      const classified = classifyResetError(err);
      if (classified.retryAfter) retry.start(classified.retryAfter);
      if (classified.emailError) {
        setEmailError(classified.emailError);
        emailRef.current?.focus();
      } else if (classified.error) {
        setError(classified.error);
      }
    } finally {
      setBusy(false);
      captcha.resetCaptcha();
    }
  }

  return {
    emailRef,
    email,
    setEmail,
    sent,
    busy,
    emailError,
    setEmailError,
    error,
    setError,
    captcha,
    retry,
    disabled,
    request,
  };
}

export function PasswordResetRequest({
  onBack,
  notice,
}: {
  onBack: () => void;
  notice?: ReactNode;
}) {
  const { t } = useTranslation();
  const id = useId();
  const {
    emailRef,
    email,
    setEmail,
    sent,
    busy,
    emailError,
    setEmailError,
    error,
    setError,
    captcha,
    retry,
    disabled,
    request,
  } = usePasswordResetRequest();

  return (
    <div className="space-y-4">
      {!sent && !disabled && notice}
      <h2 className="text-base font-semibold">{t("mail.reset")}</h2>
      {disabled ? (
        <FieldDescription>{t("mail.contactAdmin")}</FieldDescription>
      ) : sent ? (
        <StatusAlert
          role="status"
          variant="success"
          description={t("mail.requested")}
        />
      ) : (
        <form onSubmit={request} className="space-y-4" noValidate>
          <div className="space-y-2">
            <Label htmlFor={id}>{t("userSettings.email")}</Label>
            <Input
              ref={emailRef}
              autoFocus
              type="email"
              id={id}
              name="email"
              autoComplete="email"
              required
              value={email}
              readOnly={busy}
              aria-invalid={Boolean(emailError) || undefined}
              aria-describedby={emailError ? `${id}-error` : `${id}-hint`}
              onChange={(event) => {
                setEmail(event.target.value);
                setEmailError("");
                setError("");
              }}
            />
            {emailError ? (
              <FieldError id={`${id}-error`}>
                {t(emailError, {
                  defaultValue: t("userSettings.errors.invalidEmail"),
                })}
              </FieldError>
            ) : (
              <FieldDescription id={`${id}-hint`}>
                {t("mail.recoveryHint")}
              </FieldDescription>
            )}
          </div>
          <CaptchaField state={captcha} />
          {error && (
            <FieldError>
              {t(error, { defaultValue: t("auth.errors.failed") })}
            </FieldError>
          )}
          <Button
            type="submit"
            variant="primary"
            className="w-full"
            disabled={busy || captcha.unavailable || retry.seconds > 0}
          >
            {retry.seconds
              ? t("mail.resendIn", { seconds: retry.seconds })
              : t(busy ? "mail.sending" : "mail.request")}
          </Button>
        </form>
      )}
      <Button
        type="button"
        variant="link"
        className="w-full"
        disabled={busy}
        onClick={onBack}
      >
        {t("mail.back")}
      </Button>
    </div>
  );
}
