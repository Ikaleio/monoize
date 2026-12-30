import { useId, useRef, useState } from "react";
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
import { apiErrorParam, toastApiError } from "@/lib/api-error";
import { updateMeOptimistic } from "@/lib/swr";
import { getGravatarUrl } from "@/lib/utils";
import { UserGroupAccessBadge } from "@/components/GroupsBadge";
import { TwoFactorSettings } from "@/components/two-factor-settings";
import { PasskeySettings } from "@/components/passkey-settings";
import { AccessTokenSettings } from "@/components/access-token-settings";

const MIN_PASSWORD_LENGTH = 8;
const SAVED_FEEDBACK_MS = 2000;

/** Same rule as the backend `normalize_email` (dashboard-ui-layout.spec.md US6). */
function isValidEmail(email: string): boolean {
  if (email.length > 254 || /\s/.test(email)) return false;
  const at = email.indexOf("@");
  if (at <= 0 || email.indexOf("@", at + 1) !== -1) return false;
  const domain = email.slice(at + 1);
  return domain.includes(".") && domain.split(".").every(Boolean);
}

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
    if (!currentPassword)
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
      setCurrentPassword("");
      setNewPassword("");
      setConfirmPassword("");
      setSaved(true);
      setTimeout(() => setSaved(false), SAVED_FEEDBACK_MS);
    } catch (error) {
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

function ProfileCard({
  user,
  form,
}: {
  user: User | null;
  form: ProfileEmailForm;
}) {
  const { t } = useTranslation();
  const emailId = useId();
  const emailRef = useRef<HTMLInputElement>(null);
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
        <form
          onSubmit={(event) =>
            void form.handleSaveEmail(event, emailRef.current)
          }
          noValidate
          className="max-md:grid max-md:grid-cols-[minmax(0,1fr)_auto] max-md:gap-2 md:space-y-2"
        >
          <Label htmlFor={emailId} className="col-span-2">
            {t("userSettings.email")}
          </Label>
          <Input
            ref={emailRef}
            id={emailId}
            type="email"
            autoComplete="email"
            value={form.email}
            onChange={(e) => {
              form.setEmail(e.target.value);
              form.setSavedEmail(false);
              form.setEmailError("");
            }}
            aria-invalid={form.emailError ? true : undefined}
          />
          <FieldDescription className="col-span-2">
            {t("userSettings.emailDescription")}
          </FieldDescription>
          {form.emailError && (
            <FieldError className="col-span-2">{form.emailError}</FieldError>
          )}
          <Button
            type="submit"
            disabled={form.savingEmail || !form.emailDirty}
            size="sm"
            className="max-md:col-start-2 max-md:row-start-2 max-md:h-9"
          >
            <Save data-icon="inline-start" aria-hidden="true" />
            {form.savingEmail
              ? t("common.saving")
              : form.savedEmail
                ? t("common.saved")
                : t("common.save")}
          </Button>
        </form>
      </CardContent>
    </Card>
  );
}

function PasswordForm({ form }: { form: PasswordFormState }) {
  const { t } = useTranslation();
  const formId = useId();
  const currentPasswordId = `${formId}-current-password`;
  const newPasswordId = `${formId}-new-password`;
  const confirmPasswordId = `${formId}-confirm-password`;
  const currentPasswordRef = useRef<HTMLInputElement>(null);
  const newPasswordRef = useRef<HTMLInputElement>(null);
  const confirmPasswordRef = useRef<HTMLInputElement>(null);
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
      <CardFooter className="flex-wrap gap-3 max-md:p-4 max-md:pt-0">
        <Button type="submit" disabled={form.saving || !form.dirty}>
          <Save data-icon="inline-start" />
          {form.saving
            ? t("common.saving")
            : form.saved
              ? t("common.saved")
              : t("userSettings.changePassword")}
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
        <PasskeySettings key={`passkeys-${user?.id}`} />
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
            <AccessTokenSettings key={user.id} user={user} />
          </StaggerItem>
        )}
      </StaggerList>
    </PageWrapper>
  );
}
