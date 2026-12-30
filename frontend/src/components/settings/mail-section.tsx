import { useEffect, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Eye, EyeOff, Send, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { FieldDescription, FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { NumberField } from "@/components/ui/number-field";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { StatusAlert } from "@/components/ui/status";
import { DashboardApiError, type SystemSettings } from "@/lib/api";
import { apiErrorMessage } from "@/lib/api-error";
import { testSmtp } from "@/lib/api-mail";
import { isValidEmail } from "@/lib/email";
import { isSmtpHostChanged, mailValidationMessage } from "./mail-entries";
import { findSettingEntry } from "./settings-categories";
import { useSettingsRowState } from "./settings-context";
import { SettingBlock, SettingRow, SettingsGroup } from "./settings-layout";
import { SwitchRow } from "./settings-rows";

interface MailSectionProps {
  settings: SystemSettings;
  storedHost?: string;
  onChange: (updates: Partial<SystemSettings>) => void;
  onFieldError?: (entryId: string, message: string) => void;
  saving: boolean;
  invalidPort: boolean;
}

function SecretField({
  id,
  value,
  hostChanged,
  onChange,
}: {
  id: "smtp_password" | "smtp_proxy_url";
  value: string;
  hostChanged?: boolean;
  onChange: (value: string) => void;
}) {
  const { t } = useTranslation();
  const { fieldError } = useSettingsRowState();
  const proxy = id === "smtp_proxy_url";
  const [visible, setVisible] = useState(proxy);
  const stored = proxy ? value.includes(":__set__@") : value === "__set__";
  const reenter = stored && hostChanged;
  const hasError = fieldError?.entryId === id;
  const showHint = stored && !hasError;
  const placeholder = proxy
    ? value.replace(":__set__@", ":••••••@")
    : t("mail.configured");
  const toggleLabel = proxy
    ? visible
      ? "mail.hideProxy"
      : "mail.showProxy"
    : visible
      ? "auth.hidePassword"
      : "auth.showPassword";

  return (
    <SettingRow id={id}>
      <div className="flex min-w-0 items-center gap-2">
        <div className="relative min-w-0 flex-1">
          <Input
            id={id}
            type={visible ? "text" : "password"}
            autoComplete="new-password"
            spellCheck={false}
            className={stored ? "min-w-0" : "min-w-0 pr-10"}
            value={stored ? "" : value}
            placeholder={stored && !reenter ? placeholder : undefined}
            aria-invalid={hasError || undefined}
            aria-describedby={showHint ? `${id}-hint` : undefined}
            onChange={(event) => onChange(event.target.value)}
          />
          {!stored && (
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="absolute right-0 top-1/2 size-9 -translate-y-1/2 touch-manipulation"
              aria-label={t(toggleLabel)}
              aria-pressed={visible}
              onClick={() => setVisible((current) => !current)}
            >
              {visible ? <EyeOff aria-hidden /> : <Eye aria-hidden />}
            </Button>
          )}
        </div>
        {stored && (
          <Button
            type="button"
            variant="outline"
            size="icon"
            className="shrink-0"
            aria-label={t(proxy ? "mail.clearProxy" : "mail.clearPassword")}
            onClick={() => onChange("")}
          >
            <X aria-hidden />
          </Button>
        )}
      </div>
      {showHint && (
        <FieldDescription id={`${id}-hint`} className="mt-2">
          {t(
            proxy
              ? "mail.proxySaved"
              : reenter
                ? "mail.newPassword"
                : "mail.passwordSaved",
          )}
        </FieldDescription>
      )}
    </SettingRow>
  );
}

function TestFailure({
  error,
  settings,
  storedHost,
}: {
  error: unknown;
  settings: SystemSettings;
  storedHost?: string;
}) {
  const { t } = useTranslation();
  if (error instanceof DashboardApiError && error.code === "smtp_test_failed") {
    const stage = t(`mail.stages.${error.param}`, {
      defaultValue: t("apiErrors.smtp_test_failed"),
    });
    const title =
      error.param === "tls" && error.reason
        ? t(`mail.certificate.${error.reason}`, { defaultValue: stage })
        : stage;
    return (
      <StatusAlert variant="destructive">
        <p className="mb-2 text-sm font-medium leading-relaxed">{title}</p>
        <p
          dir="auto"
          className="whitespace-pre-wrap break-words font-mono text-sm [overflow-wrap:anywhere]"
        >
          {error.message}
        </p>
      </StatusAlert>
    );
  }
  const specific = mailValidationMessage(error, settings, storedHost, t);
  const param = error instanceof DashboardApiError ? error.param : null;
  const field = param && findSettingEntry(param);
  return (
    <StatusAlert
      variant="destructive"
      description={
        specific ??
        (field && field.labelKey
          ? t("settings.invalidSettingValue", { label: t(field.labelKey) })
          : apiErrorMessage(error, t))
      }
    />
  );
}

function TestMail({
  settings,
  storedHost,
  onFieldError,
  disabled,
}: {
  settings: SystemSettings;
  storedHost?: string;
  onFieldError?: (entryId: string, message: string) => void;
  disabled: boolean;
}) {
  const { t } = useTranslation();
  const [to, setTo] = useState("");
  const [toError, setToError] = useState("");
  const [sending, setSending] = useState(false);
  const [result, setResult] = useState<{
    settings: SystemSettings;
    error?: unknown;
  }>();
  const toRef = useRef<HTMLInputElement>(null);
  const output = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (result) output.current?.scrollIntoView({ block: "nearest" });
  }, [result]);

  async function send(event: FormEvent) {
    event.preventDefault();
    if (sending || disabled) return;
    const recipient = to.trim();
    if (!isValidEmail(recipient)) {
      setToError(t("userSettings.errors.invalidEmail"));
      toRef.current?.focus();
      return;
    }
    setToError("");
    setResult(undefined);
    setSending(true);
    try {
      await testSmtp(recipient, settings);
      setResult({ settings });
    } catch (error) {
      if (error instanceof DashboardApiError && error.param === "to") {
        setToError(apiErrorMessage(error, t));
        toRef.current?.focus();
        return;
      }
      if (
        error instanceof DashboardApiError &&
        error.code !== "smtp_test_failed" &&
        error.param
      ) {
        const entry = findSettingEntry(error.param);
        if (entry) {
          const message =
            mailValidationMessage(error, settings, storedHost, t) ??
            (entry.labelKey
              ? t("settings.invalidSettingValue", { label: t(entry.labelKey) })
              : apiErrorMessage(error, t));
          onFieldError?.(entry.id, message);
        }
      }
      setResult({ settings, error });
    } finally {
      setSending(false);
    }
  }

  return (
    <SettingRow id="smtp_test">
      <form onSubmit={send} noValidate className="space-y-3">
        <div className="space-y-2">
          <Input
            ref={toRef}
            id="smtp_test"
            type="email"
            autoComplete="email"
            required
            readOnly={sending}
            aria-invalid={Boolean(toError) || undefined}
            aria-describedby={toError ? "smtp_test-error" : undefined}
            value={to}
            onChange={(event) => {
              setTo(event.target.value);
              setToError("");
              setResult(undefined);
            }}
          />
          {toError && <FieldError id="smtp_test-error">{toError}</FieldError>}
        </div>
        <Button type="submit" variant="outline" disabled={disabled || sending}>
          <Send aria-hidden />
          {t(sending ? "mail.sending" : "mail.test")}
        </Button>
        {result?.settings === settings && (
          <div ref={output} className="scroll-mb-32">
            {result.error ? (
              <TestFailure
                error={result.error}
                settings={settings}
                storedHost={storedHost}
              />
            ) : (
              <StatusAlert
                role="status"
                variant="success"
                description={t("mail.testSuccess")}
              />
            )}
          </div>
        )}
      </form>
    </SettingRow>
  );
}

const USUAL_PORT = { tls: 465, starttls: 587, none: 25 };

function ConnectionSettings({
  settings,
  onChange,
  invalidPort,
}: Pick<MailSectionProps, "settings" | "onChange" | "invalidPort">) {
  const { t } = useTranslation();
  const { fieldError, reportValidity } = useSettingsRowState();
  return (
    <>
      <SettingRow id="smtp_host">
        <Input
          id="smtp_host"
          autoComplete="off"
          spellCheck={false}
          aria-invalid={fieldError?.entryId === "smtp_host" || undefined}
          value={settings.smtp_host}
          onChange={(event) => onChange({ smtp_host: event.target.value })}
        />
      </SettingRow>
      <SettingRow id="smtp_port">
        <NumberField
          id="smtp_port"
          min={1}
          max={65535}
          value={settings.smtp_port}
          onValueChange={(port) => {
            if (port !== null) onChange({ smtp_port: port });
          }}
          onValidityChange={(valid) => reportValidity("smtp_port", valid)}
        />
      </SettingRow>
      <SettingBlock id="smtp_security" inRowGroup>
        <SegmentedControl
          ariaLabel={t("mail.encryption")}
          value={settings.smtp_security}
          options={["tls", "starttls", "none"] as const}
          label={(mode) =>
            mode === "none" ? t("mail.unencrypted") : mode.toUpperCase()
          }
          onChange={(smtp_security) => {
            const usual =
              !invalidPort &&
              settings.smtp_port === USUAL_PORT[settings.smtp_security];
            onChange(
              usual
                ? { smtp_security, smtp_port: USUAL_PORT[smtp_security] }
                : { smtp_security },
            );
          }}
          className="self-start max-sm:[&>button]:px-2"
        />
        {settings.smtp_security === "none" && (
          <FieldDescription>{t("mail.unencryptedHint")}</FieldDescription>
        )}
      </SettingBlock>
      {settings.smtp_security !== "none" && (
        <SwitchRow
          id="smtp_accept_invalid_certs"
          checked={settings.smtp_accept_invalid_certs}
          onCheckedChange={(smtp_accept_invalid_certs) =>
            onChange({ smtp_accept_invalid_certs })
          }
        />
      )}
    </>
  );
}

export function MailSection({
  settings,
  storedHost,
  onChange,
  onFieldError,
  saving,
  invalidPort,
}: MailSectionProps) {
  const { t } = useTranslation();
  const { fieldError } = useSettingsRowState();
  return (
    <fieldset disabled={saving} className="min-w-0">
      <SettingsGroup id="mail">
        <SettingRow id="recharge_public_origin">
          <Input
            id="recharge_public_origin"
            autoComplete="off"
            spellCheck={false}
            inputMode="url"
            aria-invalid={
              fieldError?.entryId === "recharge_public_origin" || undefined
            }
            value={settings.recharge_public_origin}
            placeholder={t("settings.rechargePublicOriginPlaceholder")}
            onChange={(event) =>
              onChange({ recharge_public_origin: event.target.value })
            }
          />
        </SettingRow>
        <ConnectionSettings
          settings={settings}
          onChange={onChange}
          invalidPort={invalidPort}
        />
        <SettingRow id="smtp_username">
          <Input
            id="smtp_username"
            autoComplete="off"
            spellCheck={false}
            aria-invalid={fieldError?.entryId === "smtp_username" || undefined}
            value={settings.smtp_username}
            onChange={(event) =>
              onChange({ smtp_username: event.target.value })
            }
          />
        </SettingRow>
        <SecretField
          id="smtp_password"
          value={settings.smtp_password}
          hostChanged={isSmtpHostChanged(settings.smtp_host, storedHost)}
          onChange={(smtp_password) => onChange({ smtp_password })}
        />
        <SettingRow id="smtp_from">
          <Input
            id="smtp_from"
            inputMode="email"
            autoComplete="off"
            aria-invalid={fieldError?.entryId === "smtp_from" || undefined}
            value={settings.smtp_from}
            onChange={(event) => onChange({ smtp_from: event.target.value })}
          />
        </SettingRow>
        <SecretField
          id="smtp_proxy_url"
          value={settings.smtp_proxy_url}
          onChange={(smtp_proxy_url) => onChange({ smtp_proxy_url })}
        />
        <SwitchRow
          id="email_verification_required"
          checked={settings.email_verification_required}
          onCheckedChange={(email_verification_required) =>
            onChange({ email_verification_required })
          }
        />
        <TestMail
          settings={settings}
          storedHost={storedHost}
          onFieldError={onFieldError}
          disabled={invalidPort || saving}
        />
      </SettingsGroup>
    </fieldset>
  );
}
