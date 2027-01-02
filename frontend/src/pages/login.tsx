import { useEffect, useId, useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { motion, AnimatePresence } from "framer-motion";
import { Eye, EyeOff, Github, KeyRound, Send } from "lucide-react";
import { AuthCard, CaptchaField } from "@/components/auth-card";
import { EmailCodeField } from "@/components/email-code-field";
import { PasswordResetRequest } from "@/components/password-reset-request";
import { Button } from "@/components/ui/button";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { AnimatedButton } from "@/components/ui/motion";
import { StatusAlert } from "@/components/ui/status";
import { FieldDescription, FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { useAuth } from "@/hooks/use-auth";
import { useLogin, type LoginState } from "@/hooks/use-login";
import { isValidEmail } from "@/lib/email";
import {
  consumeOAuthCallback,
  getOAuthPublicProviders,
  startOAuthLogin,
  type OAuthProviderId,
  type OAuthProviderPublicConfig,
} from "@/lib/oauth";
import { supportsPasskeys } from "@/lib/passkeys";

export function LoginPage() {
  const { search } = useLocation();
  const navigate = useNavigate();
  const { adoptExternalSession } = useAuth();
  const [oauthError, setOauthError] = useState("");
  const invite = new URLSearchParams(search).get("invite")?.trim() ?? "";

  useEffect(() => {
    const callback = consumeOAuthCallback();
    if (!callback) return;
    if (callback.kind === "error") {
      setOauthError(`oauth.errors.${callback.code}`);
      return;
    }
    void adoptExternalSession(callback.token)
      .then(() => navigate("/dashboard", { replace: true }))
      .catch(() => setOauthError("oauth.session_failed"));
  }, [adoptExternalSession, navigate]);

  return (
    <LoginScreen
      key={invite}
      invite={invite}
      oauthError={oauthError}
      onOauthError={setOauthError}
    />
  );
}

function LoginScreen({
  invite,
  oauthError,
  onOauthError,
}: {
  invite: string;
  oauthError: string;
  onOauthError: (error: string) => void;
}) {
  const { t } = useTranslation();
  const state = useLogin(invite);
  const [forgot, setForgot] = useState(false);
  const [providers, setProviders] = useState<OAuthProviderPublicConfig[]>([]);
  const [oauthLoading, setOauthLoading] = useState<OAuthProviderId | null>(null);
  const { publicSettings, challenge, credentials, isLogin, captcha } = state;
  useEffect(() => {
    void getOAuthPublicProviders()
      .then(setProviders)
      .catch(() => setProviders([]));
  }, []);
  const enabledProviders = providers.filter((entry) => entry.enabled);
  function toggleForgot() {
    captcha.resetCaptcha();
    captcha.setCaptchaHint("");
    state.setError("");
    setForgot(!forgot);
  }
  return (
    <AuthCard description={challenge ? credentials.username : undefined}>
      {forgot ? (
        <PasswordResetRequest onBack={toggleForgot} />
      ) : (
        <>
          {invite &&
            publicSettings?.registration_mode === "closed" &&
            !challenge && (
              <StatusAlert
                variant="warning"
                className="mb-4"
                description={t("auth.errors.registrationDisabled")}
              />
            )}
          {oauthError && (
            <StatusAlert
              variant="destructive"
              className="mb-4"
              description={t(oauthError, {
                defaultValue: t("oauth.sign_in_failed"),
              })}
            />
          )}
          <LoginForm state={state} />
          {enabledProviders.length > 0 && isLogin && !challenge && (
            <div className="mt-4 space-y-3">
              <div className="flex items-center gap-2 text-xs text-muted-foreground">
                <span className="h-px flex-1 bg-border" />
                <span>{t("oauth.or")}</span>
                <span className="h-px flex-1 bg-border" />
              </div>
              {enabledProviders.map((entry) => {
                const providerName = t(`oauth.providers.${entry.provider}`);
                const Icon =
                  entry.provider === "github"
                    ? Github
                    : entry.provider === "telegram"
                      ? Send
                      : null;
                return (
                  <Button
                    key={entry.provider}
                    type="button"
                    variant="outline"
                    className="w-full gap-2"
                    disabled={state.loading || oauthLoading !== null}
                    onClick={() => {
                      setOauthLoading(entry.provider);
                      void startOAuthLogin(
                        entry.provider,
                        new URLSearchParams(window.location.search).get("sharecode") ??
                          "",
                      )
                        .then((url) => window.location.assign(url))
                        .catch(() => {
                          setOauthLoading(null);
                          onOauthError("oauth.start_failed");
                        });
                    }}
                  >
                    {Icon && <Icon className="h-4 w-4" />}
                    {t("oauth.signIn", { provider: providerName })}
                  </Button>
                );
              })}
            </div>
          )}
          {isLogin &&
            !challenge &&
            publicSettings &&
            (publicSettings.email_enabled ? (
              <Button
                type="button"
                variant="link"
                className="mt-1 w-full text-primary"
                disabled={state.loading}
                onClick={toggleForgot}
              >
                {t("mail.forgot")}
              </Button>
            ) : (
              <FieldDescription className="mt-3 text-center">
                {t("mail.contactAdmin")}
              </FieldDescription>
            ))}
        </>
      )}
    </AuthCard>
  );
}

function LoginForm({ state }: { state: LoginState }) {
  const { t } = useTranslation();
  const formId = useId();
  const {
    challenge,
    code,
    setCode,
    setChallenge,
    error,
    setError,
    submit,
    loading,
    mode,
    isLogin,
    switchMode,
  } = state;
  return (
    <>
      <motion.form
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
        noValidate
        className="space-y-4 max-sm:space-y-3"
      >
        {challenge ? (
          <div className="space-y-2">
            <Label htmlFor={formId + "-code"}>{t("twoFactor.loginCode")}</Label>
            <Input
              autoFocus
              id={formId + "-code"}
              autoComplete="one-time-code"
              autoCapitalize="characters"
              spellCheck={false}
              value={code}
              maxLength={64}
              className="text-center font-mono"
              aria-invalid={error ? true : undefined}
              onChange={(event) => {
                setCode(event.target.value);
                setError("");
              }}
            />
          </div>
        ) : (
          <>
            <CredentialFields state={state} />
            {(!state.needsEmail ||
              !state.emailCode.sent ||
              state.resending) && <CaptchaField state={state.captcha} />}
          </>
        )}
        <AnimatePresence mode="wait">
          {error && (
            <motion.div
              initial={{ opacity: 0, y: -10, height: 0 }}
              animate={{ opacity: 1, y: 0, height: "auto" }}
              exit={{ opacity: 0, y: -10, height: 0 }}
              transition={{ duration: 0.2 }}
            >
              <Alert variant="destructive">
                <AlertDescription>
                  {t(error, { defaultValue: t("auth.errors.failed") })}
                </AlertDescription>
              </Alert>
            </motion.div>
          )}
        </AnimatePresence>
        <LoginActions state={state} />
      </motion.form>
      {challenge ? (
        <Button
          type="button"
          variant="link"
          className="mt-2 w-full"
          disabled={loading}
          onClick={() => {
            setChallenge("");
            setCode("");
            setError("");
          }}
        >
          {t("twoFactor.back")}
        </Button>
      ) : (
        mode !== "closed" && (
          <Button
            type="button"
            variant="link"
            className="mt-2 w-full"
            disabled={loading}
            onClick={switchMode}
          >
            {t(isLogin ? "auth.signUp" : "auth.signIn")}
          </Button>
        )
      )}
    </>
  );
}

function LoginActions({ state }: { state: LoginState }) {
  const { t } = useTranslation();
  const {
    loading,
    usingPasskey,
    sendingCode,
    challenge,
    isLogin,
    validCode,
    submit,
    needsEmail,
    emailCode,
    credentials,
    captcha: { unavailable },
  } = state;
  const inlineResending = sendingCode && emailCode.sent && !state.resending;
  const canUseExistingCode =
    !isLogin &&
    !challenge &&
    needsEmail &&
    !emailCode.sent &&
    isValidEmail(credentials.email.trim());
  return (
    <motion.div className="space-y-2">
      <AnimatedButton>
        <Button
          type="submit"
          variant="primary"
          className="w-full"
          disabled={loading || (challenge ? !validCode : unavailable)}
        >
          {loading && !usingPasskey && !inlineResending
            ? t("common.loading")
            : isLogin
              ? t("auth.signIn")
              : t(
                  needsEmail && (!emailCode.sent || state.resending)
                    ? "mail.sendCode"
                    : "auth.signUp",
                )}
        </Button>
      </AnimatedButton>
      {canUseExistingCode && (
        <Button
          type="button"
          variant="link"
          className="w-full"
          disabled={loading}
          onClick={() => {
            state.setError("");
            state.captcha.setCaptchaHint("");
            emailCode.useExisting();
          }}
        >
          {t("mail.backToCode")}
        </Button>
      )}
      {needsEmail && emailCode.sent && state.resending && (
        <Button
          type="button"
          variant="link"
          className="w-full"
          disabled={loading}
          onClick={() => {
            state.setResending(false);
            state.captcha.resetCaptcha();
            state.captcha.setCaptchaHint("");
            state.setError("");
          }}
        >
          {t("mail.backToCode")}
        </Button>
      )}
      {isLogin && !challenge && supportsPasskeys() && (
        <Button
          type="button"
          className="w-full"
          variant="outline"
          disabled={loading || unavailable}
          onClick={() => void submit("passkey")}
        >
          <KeyRound aria-hidden />
          {t(usingPasskey ? "common.loading" : "passkeys.signIn")}
        </Button>
      )}
    </motion.div>
  );
}

function CredentialFields({ state }: { state: LoginState }) {
  const { t } = useTranslation();
  const { isLogin, showPassword, setShowPassword, credentials } = state;
  const {
    username,
    usernameRef,
    setUsername,
    password,
    passwordRef,
    setPassword,
    fieldErrors,
    setFieldErrors,
  } = credentials;
  const usernameId = useId();
  const passwordId = useId();

  return (
    <>
      <div className="space-y-2">
        <Label htmlFor={usernameId}>{t("auth.username")}</Label>
        <Input
          ref={usernameRef}
          id={usernameId}
          name="username"
          type="text"
          autoComplete="username"
          value={username}
          onChange={(e) => {
            setUsername(e.target.value);
            setFieldErrors((current) => ({ ...current, username: undefined }));
          }}
          required
          aria-invalid={fieldErrors.username ? true : undefined}
          className="transition-all"
        />
        {!isLogin && !fieldErrors.username && (
          <FieldDescription>{t("auth.usernameRequirements")}</FieldDescription>
        )}
        {fieldErrors.username && (
          <FieldError>{t(fieldErrors.username)}</FieldError>
        )}
      </div>
      <div className="space-y-2">
        <Label htmlFor={passwordId}>{t("auth.password")}</Label>
        <div className="relative">
          <Input
            ref={passwordRef}
            id={passwordId}
            name="password"
            type={showPassword ? "text" : "password"}
            autoComplete={isLogin ? "current-password" : "new-password"}
            value={password}
            onChange={(e) => {
              setPassword(e.target.value);
              setFieldErrors((current) => ({
                ...current,
                password: undefined,
              }));
            }}
            required
            aria-invalid={fieldErrors.password ? true : undefined}
            className="pr-11 transition-all"
          />
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="absolute right-0 top-1/2 size-9 -translate-y-1/2 touch-manipulation"
            aria-label={t(
              showPassword ? "auth.hidePassword" : "auth.showPassword",
            )}
            aria-pressed={showPassword}
            onClick={() => setShowPassword((current) => !current)}
          >
            {showPassword ? (
              <EyeOff aria-hidden="true" />
            ) : (
              <Eye aria-hidden="true" />
            )}
          </Button>
        </div>
        {!isLogin && !fieldErrors.password && (
          <FieldDescription>{t("auth.passwordRequirements")}</FieldDescription>
        )}
        {fieldErrors.password && (
          <FieldError>{t(fieldErrors.password)}</FieldError>
        )}
      </div>
      {!isLogin && <SignUpFields state={state} />}
    </>
  );
}

function SignUpFields({ state }: { state: LoginState }) {
  const { t } = useTranslation();
  const { mode, needsEmail, emailCode, loading, submit, credentials } = state;
  const {
    invite,
    inviteRef,
    setInvite,
    email,
    emailRef,
    setEmail,
    fieldErrors,
    setFieldErrors,
  } = credentials;
  const inviteId = useId();
  const emailId = useId();
  return (
    <>
      <div className="space-y-2">
        <Label htmlFor={inviteId}>
          {t(
            mode === "invite" ? "codes.inviteRequired" : "codes.inviteOptional",
          )}
        </Label>
        <Input
          id={inviteId}
          name="invite_code"
          ref={inviteRef}
          autoComplete="off"
          autoCapitalize="characters"
          spellCheck={false}
          className="font-mono"
          required={mode === "invite"}
          value={invite}
          aria-invalid={fieldErrors.invite ? true : undefined}
          aria-describedby={
            fieldErrors.invite ? `${inviteId}-error` : undefined
          }
          onChange={(event) => {
            setInvite(event.target.value);
            setFieldErrors((current) => ({ ...current, invite: undefined }));
          }}
        />
        {fieldErrors.invite && (
          <FieldError id={`${inviteId}-error`}>
            {t(fieldErrors.invite, {
              defaultValue: t("apiErrors.invite_invalid"),
            })}
          </FieldError>
        )}
      </div>
      {needsEmail && (
        <div className="space-y-2">
          <Label htmlFor={emailId}>{t("userSettings.email")}</Label>
          <Input
            id={emailId}
            ref={emailRef}
            name="email"
            type="email"
            autoComplete="email"
            required
            value={email}
            readOnly={loading}
            aria-invalid={!!fieldErrors.email}
            onChange={(event) => {
              setEmail(event.target.value);
              state.setResending(false);
              setFieldErrors((current) => ({ ...current, email: undefined }));
            }}
          />
          {fieldErrors.email && <FieldError>{t(fieldErrors.email)}</FieldError>}
        </div>
      )}
      {needsEmail && emailCode.sent && !state.resending && (
        <EmailCodeField
          state={emailCode}
          busy={loading}
          resending={state.sendingCode}
          resend={() => void submit("resend")}
        />
      )}
    </>
  );
}
