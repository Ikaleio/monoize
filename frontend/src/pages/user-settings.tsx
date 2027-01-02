import { useEffect, useId, useRef, useState } from "react";
import { useLocation } from "react-router-dom";
import { mutate } from "swr";
import { EmailCodeField } from "@/components/email-code-field";
import { SessionNotice } from "@/components/session-notice";
import { StatusBadge } from "@/components/ui/status";
import { useEmailCode } from "@/hooks/use-email-code";
import { sendVerificationCode, verifyEmail } from "@/lib/api-mail";
import { useTranslation } from "react-i18next";
import { Save } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Field,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Separator } from "@/components/ui/separator";
import { Avatar, AvatarFallback, AvatarImage } from "@/components/ui/avatar";
import { useUnsavedChangesGuard } from "@/hooks/use-unsaved-changes-guard";
import { useAuth } from "@/hooks/use-auth";
import {
  PageWrapper,
  StaggerList,
  StaggerItem,
  motion,
  transitions,
} from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import type { User } from "@/lib/api";
import { isValidEmail } from "@/lib/email";
import { SessionConfirmationError } from "@/lib/login-session";
import { apiErrorMessage, apiErrorParam, toastApiError } from "@/lib/api-error";
import { updateMeOptimistic, usePublicSettings, SWR_KEYS } from "@/lib/swr";
import { getGravatarUrl } from "@/lib/utils";
import { UserGroupAccessBadge } from "@/components/GroupsBadge";
import { TwoFactorSettings } from "@/components/two-factor-settings";
import { OAuthAccounts } from "@/components/oauth-accounts";
import { useAccountMethods } from "@/lib/oauth";
import { PasskeySettings } from "@/components/passkey-settings";
import { AccessTokenSettings } from "@/components/access-token-settings";

const MIN_PASSWORD_LENGTH = 8;
const SAVED_FEEDBACK_MS = 2000;

interface PasswordErrors {
  current?: string;
  next?: string;
  confirm?: string;
}

interface ProfileEmailForm {
  email: string;
  setEmail: (value: string) => void;
  emailError: string;
  setEmailError: (value: string) => void;
  savingEmail: boolean;
  savedEmail: boolean;
  setSavedEmail: (value: boolean) => void;
  emailDirty: boolean;
  handleSaveEmail: (
    event: React.FormEvent,
    input: HTMLInputElement | null,
  ) => Promise<void>;
}

function useProfileEmail(user: User | null): ProfileEmailForm {
  const { t } = useTranslation();
  const [email, setEmail] = useState(user?.email || "");
  const [emailError, setEmailError] = useState("");
  const [savingEmail, setSavingEmail] = useState(false);
  const [savedEmail, setSavedEmail] = useState(false);

  const handleSaveEmail = async (
    event: React.FormEvent,
    input: HTMLInputElement | null,
  ) => {
    event.preventDefault();
    const emailValue = email.trim();
    if (emailValue && !isValidEmail(emailValue)) {
      setEmailError(t("userSettings.errors.invalidEmail"));
      input?.focus();
      return;
    }
    setEmailError("");
    setSavingEmail(true);
    try {
      const updated = await updateMeOptimistic(
        { email: emailValue || null },
        user ?? undefined,
      );
      setEmail(updated.email ?? "");
      setSavedEmail(true);
      setTimeout(() => setSavedEmail(false), SAVED_FEEDBACK_MS);
    } catch (error) {
      if (apiErrorParam(error) === "email") {
        setEmailError(t("userSettings.errors.invalidEmail"));
        input?.focus();
      } else {
        toastApiError(error, t);
      }
    } finally {
      setSavingEmail(false);
    }
  };

  return {
    email,
    setEmail,
    emailError,
    setEmailError,
    savingEmail,
    savedEmail,
    setSavedEmail,
    emailDirty: email.trim() !== (user?.email ?? ""),
    handleSaveEmail,
  };
}

interface PasswordInputs {
  current: HTMLInputElement | null;
  next: HTMLInputElement | null;
  confirm: HTMLInputElement | null;
}

interface PasswordFormState {
  currentPassword: string;
  setCurrentPassword: (value: string) => void;
  newPassword: string;
  setNewPassword: (value: string) => void;
  confirmPassword: string;
  setConfirmPassword: (value: string) => void;
  passwordErrors: PasswordErrors;
  setPasswordErrors: React.Dispatch<React.SetStateAction<PasswordErrors>>;
  saving: boolean;
  saved: boolean;
  dirty: boolean;
  handleSavePassword: (
    event: React.FormEvent,
    inputs: PasswordInputs,
  ) => Promise<void>;
}

function usePasswordForm(
  changePassword: (
    currentPassword: string,
    newPassword: string,
  ) => Promise<void>,
): PasswordFormState {
  const methods = useAccountMethods();
  const { t } = useTranslation();
  const [currentPassword, setCurrentPassword] = useState("");
  const [newPassword, setNewPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [passwordErrors, setPasswordErrors] = useState<PasswordErrors>({});
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);

  const showPasswordErrors = (
    errors: PasswordErrors,
    inputs: PasswordInputs,
  ) => {
    setPasswordErrors(errors);
    if (errors.current) inputs.current?.focus();
    else if (errors.next) inputs.next?.focus();
    else if (errors.confirm) inputs.confirm?.focus();
  };

  const handleSavePassword = async (
    event: React.FormEvent,
    inputs: PasswordInputs,
  ) => {
    event.preventDefault();
    const errors: PasswordErrors = {};
    if (!currentPassword && methods.data?.has_password !== false)
      errors.current = t("userSettings.errors.currentPasswordRequired");
    if (newPassword.length < MIN_PASSWORD_LENGTH)
      errors.next = t("userSettings.passwordTooShort");
    if (newPassword !== confirmPassword)
      errors.confirm = t("userSettings.passwordMismatch");
    showPasswordErrors(errors, inputs);
    if (errors.current || errors.next || errors.confirm) return;

    setSaving(true);
    try {
      await changePassword(currentPassword, newPassword);
      void methods.mutate();
      setCurrentPassword("");
      setNewPassword("");
      setConfirmPassword("");
      setSaved(true);
      setTimeout(() => setSaved(false), SAVED_FEEDBACK_MS);
    } catch (error) {
      if (error instanceof SessionConfirmationError) {
        setCurrentPassword("");
        setNewPassword("");
        setConfirmPassword("");
        return;
      }
      const param = apiErrorParam(error);
      if (param === "current_password") {
        showPasswordErrors(
          { current: t("userSettings.errors.invalidCurrentPassword") },
          inputs,
        );
      } else if (param === "new_password") {
        showPasswordErrors({ next: t("auth.errors.invalidPassword") }, inputs);
      } else {
        toastApiError(error, t);
      }
    } finally {
      setSaving(false);
    }
  };

  return {
    currentPassword,
    setCurrentPassword,
    newPassword,
    setNewPassword,
    confirmPassword,
    setConfirmPassword,
    passwordErrors,
    setPasswordErrors,
    saving,
    saved,
    dirty: Boolean(currentPassword || newPassword || confirmPassword),
    handleSavePassword,
  };
}

function useEmailVerification(
  user: User | null,
  emailDirty: boolean,
  savingEmail: boolean,
) {
  const { t } = useTranslation();
  const { data: settings } = usePublicSettings();
  const [busy, setBusy] = useState(false);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState("");
  const emailCode = useEmailCode(
    user?.email ?? "",
    user ? `monoize:verify-email:${user.id}` : undefined,
  );
  const enabled = !!settings?.email_enabled;
  const saved = Boolean(enabled && user?.email && !emailDirty && !savingEmail);
  const verify = saved && !user?.email_verified;
  const enterCode = verify && emailCode.sent;

  async function verifyAddress(send: boolean) {
    if (busy || !verify || (!send && !emailCode.validate())) return;
    setError("");
    setBusy(true);
    setSending(send);
    try {
      if (send) {
        const result = await sendVerificationCode();
        emailCode.sentCode(result.retry_after_seconds);
      } else {
        const updated = await verifyEmail(emailCode.code.trim());
        emailCode.clearStored();
        await mutate(SWR_KEYS.ME, updated, false);
        void mutate(SWR_KEYS.USERS);
      }
    } catch (err) {
      if (!emailCode.handleError(err)) setError(apiErrorMessage(err, t));
    } finally {
      setBusy(false);
      setSending(false);
    }
  }

  return {
    enabled,
    saved,
    verify,
    enterCode,
    busy,
    sending,
    error,
    setError,
    emailCode,
    verifyAddress,
  };
}

function ProfileEmail({
  user,
  form,
}: {
  user: User | null;
  form: ProfileEmailForm;
}) {
  const { t } = useTranslation();
  const emailId = useId();
  const emailRef = useRef<HTMLInputElement>(null);
  const {
    enabled,
    saved,
    verify,
    enterCode,
    busy,
    sending,
    error,
    setError,
    emailCode,
    verifyAddress,
  } = useEmailVerification(user, form.emailDirty, form.savingEmail);

  function submit(event: React.FormEvent) {
    event.preventDefault();
    if (verify) void verifyAddress(!enterCode);
    else if (form.emailDirty && !form.savingEmail) {
      emailCode.clearStored();
      void form.handleSaveEmail(event, emailRef.current);
    }
  }

  return (
    <form noValidate onSubmit={submit} className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <Label htmlFor={emailId}>{t("userSettings.email")}</Label>
        {saved && user && (
          <StatusBadge
            role="status"
            variant={user.email_verified ? "success" : "warning"}
          >
            {t(user.email_verified ? "mail.verified" : "mail.unverified")}
          </StatusBadge>
        )}
      </div>
      <div className="flex items-center gap-2">
        <Input
          ref={emailRef}
          id={emailId}
          type="email"
          autoComplete="email"
          className="min-w-0"
          value={form.email}
          readOnly={busy || form.savingEmail}
          aria-invalid={!!form.emailError}
          onChange={(event) => {
            form.setEmail(event.target.value);
            form.setSavedEmail(false);
            form.setEmailError("");
            setError("");
          }}
        />
        {!saved && (
          <Button type="submit" disabled={form.savingEmail || !form.emailDirty}>
            <Save aria-hidden />
            {t(
              form.savingEmail
                ? "common.saving"
                : form.savedEmail
                  ? "common.saved"
                  : "common.save",
            )}
          </Button>
        )}
        {verify && !enterCode && (
          <Button type="submit" disabled={busy}>
            {t(busy ? "mail.sending" : "mail.verify")}
          </Button>
        )}
      </div>
      <FieldDescription>
        {t(enabled ? "mail.profileHint" : "userSettings.emailDescription")}
      </FieldDescription>
      {form.emailError && <FieldError>{form.emailError}</FieldError>}
      {enterCode && (
        <div className="max-w-md space-y-3 pt-2">
          <EmailCodeField
            state={emailCode}
            busy={busy}
            resending={sending}
            resend={() => void verifyAddress(true)}
            onCodeChange={() => setError("")}
          />
          <Button type="submit" disabled={busy}>
            {t(busy && !sending ? "common.loading" : "mail.confirm")}
          </Button>
        </div>
      )}
      {error && <FieldError>{error}</FieldError>}
    </form>
  );
}

function ProfileCard({
  user,
  form,
}: {
  user: User | null;
  form: ProfileEmailForm;
}) {
  const { t } = useTranslation();
  const gravatarUrl = getGravatarUrl(user?.email, 96);
  return (
    <Card>
      <CardHeader className="max-md:p-4 max-md:pb-3">
        <CardTitle>{t("userSettings.profile")}</CardTitle>
      </CardHeader>
      <CardContent className="space-y-4 max-md:space-y-3 max-md:p-4 max-md:pt-0">
        <div className="flex items-center gap-4">
          <Avatar className="h-16 w-16 max-md:size-12">
            {gravatarUrl && (
              <AvatarImage src={gravatarUrl} alt={user?.username} />
            )}
            <AvatarFallback className="text-lg">
              {user?.username?.[0]?.toUpperCase() || "U"}
            </AvatarFallback>
          </Avatar>
          <div className="min-w-0 space-y-1">
            <p className="break-all font-medium">{user?.username}</p>
            {user && <UserGroupAccessBadge user={user} />}
          </div>
        </div>
        <Separator />
        <ProfileEmail user={user} form={form} />
      </CardContent>
    </Card>
  );
}

function PasswordSessionNotice() {
  const { passwordSessionError } = useAuth();
  if (!passwordSessionError?.transient) return null;
  return (
    <CardContent className="max-md:p-4 max-md:pt-0">
      <SessionNotice
        outcome="auth.passwordSaved"
        failure={passwordSessionError}
      />
    </CardContent>
  );
}

function CurrentPasswordField({
  form,
  currentPasswordRef,
}: {
  form: PasswordFormState;
  currentPasswordRef: React.RefObject<HTMLInputElement | null>;
}) {
  const { t } = useTranslation();
  const currentPasswordId = useId();
  return (
    <Field data-invalid={form.passwordErrors.current ? true : undefined}>
      <FieldLabel htmlFor={currentPasswordId}>
        {t("userSettings.currentPassword")}
      </FieldLabel>
      <Input
        ref={currentPasswordRef}
        id={currentPasswordId}
        type="password"
        autoComplete="current-password"
        value={form.currentPassword}
        onChange={(e) => {
          form.setCurrentPassword(e.target.value);
          form.setPasswordErrors((errors) => ({
            ...errors,
            current: undefined,
          }));
        }}
        aria-invalid={form.passwordErrors.current ? true : undefined}
      />
      {form.passwordErrors.current && (
        <FieldError>{form.passwordErrors.current}</FieldError>
      )}
    </Field>
  );
}

function PasswordForm({ form }: { form: PasswordFormState }) {
  const { t } = useTranslation();
  const formId = useId();
  const { data } = useAccountMethods();
  const newPasswordId = `${formId}-new-password`;
  const confirmPasswordId = `${formId}-confirm-password`;
  const currentPasswordRef = useRef<HTMLInputElement>(null);
  const newPasswordRef = useRef<HTMLInputElement>(null);
  const confirmPasswordRef = useRef<HTMLInputElement>(null);
  if (!data || (!data.has_password && !data.verified)) return null;
  return (
    <form
      onSubmit={(event) =>
        void form.handleSavePassword(event, {
          current: currentPasswordRef.current,
          next: newPasswordRef.current,
          confirm: confirmPasswordRef.current,
        })
      }
      noValidate
    >
      <CardContent className="max-md:p-4 max-md:pt-0">
        <FieldGroup className="max-md:gap-4">
          {data.has_password && (
            <CurrentPasswordField
              form={form}
              currentPasswordRef={currentPasswordRef}
            />
          )}
          <Field data-invalid={form.passwordErrors.next ? true : undefined}>
            <FieldLabel htmlFor={newPasswordId}>
              {t("userSettings.newPassword")}
            </FieldLabel>
            <Input
              ref={newPasswordRef}
              id={newPasswordId}
              type="password"
              autoComplete="new-password"
              value={form.newPassword}
              onChange={(e) => {
                form.setNewPassword(e.target.value);
                form.setPasswordErrors((errors) => ({
                  ...errors,
                  next: undefined,
                }));
              }}
              aria-invalid={form.passwordErrors.next ? true : undefined}
            />
            {!form.passwordErrors.next && (
              <FieldDescription>
                {t("userSettings.passwordRequirements")}
              </FieldDescription>
            )}
            {form.passwordErrors.next && (
              <FieldError>{form.passwordErrors.next}</FieldError>
            )}
          </Field>
          <Field data-invalid={form.passwordErrors.confirm ? true : undefined}>
            <FieldLabel htmlFor={confirmPasswordId}>
              {t("userSettings.confirmPassword")}
            </FieldLabel>
            <Input
              ref={confirmPasswordRef}
              id={confirmPasswordId}
              type="password"
              autoComplete="new-password"
              value={form.confirmPassword}
              onChange={(e) => {
                form.setConfirmPassword(e.target.value);
                form.setPasswordErrors((errors) => ({
                  ...errors,
                  confirm: undefined,
                }));
              }}
              aria-invalid={form.passwordErrors.confirm ? true : undefined}
            />
            {form.passwordErrors.confirm && (
              <FieldError>{form.passwordErrors.confirm}</FieldError>
            )}
          </Field>
        </FieldGroup>
      </CardContent>
      <PasswordSessionNotice />
      <CardFooter className="flex-wrap gap-3 max-md:p-4 max-md:pt-0">
        <Button type="submit" disabled={form.saving || !form.dirty}>
          <Save data-icon="inline-start" />
          {form.saving
            ? t("common.saving")
            : form.saved
              ? t("common.saved")
              : t(
                  data.has_password
                    ? "userSettings.changePassword"
                    : "oauth.setPassword",
                )}
        </Button>
        <FieldDescription>
          {t("userSettings.securityDescription")}
        </FieldDescription>
      </CardFooter>
    </form>
  );
}

function SecurityCard({
  user,
  form,
}: {
  user: User | null;
  form: PasswordFormState;
}) {
  const { t } = useTranslation();
  return (
    <Card>
      <CardHeader className="max-md:p-4 max-md:pb-3">
        <CardTitle>{t("userSettings.security")}</CardTitle>
      </CardHeader>
      <CardContent className="space-y-5 max-md:space-y-3 max-md:p-4 max-md:pt-0">
        {user && <OAuthAccounts username={user.username} />}
        <div id="passkeys" tabIndex={-1} className="scroll-mt-4">
          <PasskeySettings key={`passkeys-${user?.id}`} />
        </div>
        <Separator />
        <TwoFactorSettings key={user?.id} />
        <Separator />
      </CardContent>
      <PasswordForm form={form} />
    </Card>
  );
}

export function UserSettingsPage() {
  const { t } = useTranslation();
  const { user, changePassword } = useAuth();
  const emailForm = useProfileEmail(user);
  const passwordForm = usePasswordForm(changePassword);
  const { hash } = useLocation();
  useEffect(() => {
    if (hash !== "#access-tokens" && hash !== "#passkeys") return;
    const target = document.getElementById(hash.slice(1));
    target?.focus({ preventScroll: true });
    target?.scrollIntoView({ block: "start" });
  }, [hash]);
  const guard = useUnsavedChangesGuard(
    emailForm.emailDirty || passwordForm.dirty,
  );

  return (
    <PageWrapper className="md:space-y-6">
      {guard}
      <motion.div
        className="max-md:hidden"
        initial={{ opacity: 0, y: -10 }}
        animate={{ opacity: 1, y: 0 }}
        transition={transitions.normal}
      >
        <PageHeader title={t("userSettings.title")} />
      </motion.div>

      <StaggerList className="grid gap-3 md:gap-6">
        <StaggerItem>
          <ProfileCard user={user} form={emailForm} />
        </StaggerItem>

        <StaggerItem>
          <SecurityCard user={user} form={passwordForm} />
        </StaggerItem>

        {user && (
          <StaggerItem>
            <div id="access-tokens" tabIndex={-1} className="scroll-mt-4">
              <AccessTokenSettings key={user.id} user={user} />
            </div>
          </StaggerItem>
        )}
      </StaggerList>
    </PageWrapper>
  );
}
