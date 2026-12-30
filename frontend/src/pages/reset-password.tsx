import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type FormEvent,
} from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useNavigate } from "react-router-dom";
import { AuthCard } from "@/components/auth-card";
import { PasswordResetRequest } from "@/components/password-reset-request";
import { Button } from "@/components/ui/button";
import { FieldDescription, FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { StatusAlert } from "@/components/ui/status";
import { DashboardApiError } from "@/lib/api";
import { apiErrorMessage } from "@/lib/api-error";
import { resetPassword } from "@/lib/api-mail";
import { clearResetToken, initialResetToken } from "@/lib/reset-token";
import { usePublicSettings } from "@/lib/swr";

interface ResetErrors {
  password?: string;
  confirm?: string;
  form?: string;
}

function tokenFromHash(hash: string): string {
  return hash ? (new URLSearchParams(hash.slice(1)).get("token") ?? "") : "";
}

function ResetSuccess() {
  const { t } = useTranslation();
  return (
    <div className="space-y-4">
      <StatusAlert
        variant="success"
        role="status"
        title={t("mail.changed")}
        description={t("mail.signedOut")}
      />
      <FieldDescription>{t("mail.securityHint")}</FieldDescription>
      <div className="flex flex-wrap gap-x-4 gap-y-2 text-sm text-primary underline underline-offset-4">
        <a href="/settings#passkeys">{t("passkeys.title")}</a>
        <a href="/settings#access-tokens">{t("accessTokens.title")}</a>
      </div>
      <Button asChild variant="primary" className="w-full">
        <a href="/login">{t("auth.signIn")}</a>
      </Button>
    </div>
  );
}

function validateNewPassword(
  form: FormData,
  t: (key: string) => string,
): { password: string } | { field: "password" | "confirm"; message: string } {
  const password = String(form.get("new_password"));
  if (password.length < 8) {
    return { field: "password", message: t("userSettings.passwordTooShort") };
  }
  if (password !== form.get("confirm_password")) {
    return { field: "confirm", message: t("userSettings.passwordMismatch") };
  }
  return { password };
}

function NewPassword({
  token,
  finish,
}: {
  token: string;
  finish: (success: boolean) => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const passwordRef = useRef<HTMLInputElement>(null);
  const confirmRef = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const [errors, setErrors] = useState<ResetErrors>({});

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    const checked = validateNewPassword(new FormData(event.currentTarget), t);
    if ("field" in checked) {
      setErrors({ [checked.field]: checked.message });
      (checked.field === "password"
        ? passwordRef
        : confirmRef
      ).current?.focus();
      return;
    }
    setBusy(true);
    setErrors({});
    try {
      await resetPassword(token, checked.password);
      finish(true);
    } catch (err) {
      if (err instanceof DashboardApiError && err.code === "reset_link_invalid")
        finish(false);
      else if (
        err instanceof DashboardApiError &&
        (err.code === "invalid_password" || err.param === "new_password")
      ) {
        setErrors({ password: t("auth.errors.invalidPassword") });
        passwordRef.current?.focus();
      } else {
        setErrors({ form: apiErrorMessage(err, t) });
      }
    } finally {
      setBusy(false);
    }
  }

  return (
    <form className="space-y-4" noValidate onSubmit={submit}>
      <h2 className="text-base font-semibold">{t("mail.reset")}</h2>
      <div className="space-y-2">
        <Label htmlFor={id}>{t("userSettings.newPassword")}</Label>
        <Input
          ref={passwordRef}
          id={id}
          autoFocus
          type="password"
          name="new_password"
          autoComplete="new-password"
          required
          readOnly={busy}
          aria-invalid={Boolean(errors.password) || undefined}
          aria-describedby={errors.password ? `${id}-error` : `${id}-hint`}
          onChange={() =>
            setErrors((current) => ({
              ...current,
              password: undefined,
              form: undefined,
            }))
          }
        />
        {errors.password ? (
          <FieldError id={`${id}-error`}>{errors.password}</FieldError>
        ) : (
          <FieldDescription id={`${id}-hint`}>
            {t("auth.passwordRequirements")}
          </FieldDescription>
        )}
      </div>
      <div className="space-y-2">
        <Label htmlFor={id + "-confirm"}>
          {t("userSettings.confirmPassword")}
        </Label>
        <Input
          ref={confirmRef}
          id={id + "-confirm"}
          type="password"
          name="confirm_password"
          autoComplete="new-password"
          required
          readOnly={busy}
          aria-invalid={Boolean(errors.confirm) || undefined}
          aria-describedby={errors.confirm ? `${id}-confirm-error` : undefined}
          onChange={() =>
            setErrors((current) => ({
              ...current,
              confirm: undefined,
              form: undefined,
            }))
          }
        />
        {errors.confirm && (
          <FieldError id={`${id}-confirm-error`}>{errors.confirm}</FieldError>
        )}
      </div>
      {errors.form && <FieldError>{errors.form}</FieldError>}
      <Button
        type="submit"
        variant="primary"
        className="w-full"
        disabled={busy}
      >
        {t(busy ? "common.saving" : "mail.reset")}
      </Button>
    </form>
  );
}

export default function ResetPasswordPage() {
  const { t } = useTranslation();
  const { data: publicSettings } = usePublicSettings();
  const [token, setToken] = useState(
    () => initialResetToken() || tokenFromHash(location.hash),
  );
  const [success, setSuccess] = useState(false);
  const { pathname, search } = useLocation();
  const navigate = useNavigate();

  useLayoutEffect(() => {
    clearResetToken();
    if (location.hash) {
      history.replaceState(history.state, "", pathname + search);
    }
    // Pasting a second link into this tab can be a fragment-only navigation.
    function onHashChange() {
      if (!location.hash || location.pathname !== pathname) return;
      setSuccess(false);
      setToken(tokenFromHash(location.hash));
      void navigate({ pathname, search }, { replace: true });
    }
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, [pathname, search, navigate]);

  const emailDisabled = publicSettings?.email_enabled === false;

  return (
    <AuthCard>
      {success ? (
        <ResetSuccess />
      ) : token ? (
        <NewPassword
          key={token}
          token={token}
          finish={(ok) => {
            setToken("");
            setSuccess(ok);
          }}
        />
      ) : emailDisabled ? (
        <div className="space-y-4">
          <StatusAlert
            variant="warning"
            description={t("mail.resetLinkInvalidContactAdmin")}
          />
          <Button
            type="button"
            variant="link"
            className="w-full"
            onClick={() => void navigate("/login", { replace: true })}
          >
            {t("mail.back")}
          </Button>
        </div>
      ) : (
        <PasswordResetRequest
          notice={
            <StatusAlert
              variant="warning"
              description={t("apiErrors.reset_link_invalid")}
            />
          }
          onBack={() => void navigate("/login", { replace: true })}
        />
      )}
    </AuthCard>
  );
}
