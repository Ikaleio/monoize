import { useId, useState } from "react";
import { Link, useLocation } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { motion, AnimatePresence } from "framer-motion";
import { Eye, EyeOff, KeyRound } from "lucide-react";
import { AuthCard, CaptchaField } from "@/components/auth-card";
import { EmailCodeField } from "@/components/email-code-field";
import { PasswordResetRequest } from "@/components/password-reset-request";
import { SessionNotice } from "@/components/session-notice";
import { Button } from "@/components/ui/button";
import { AnimatedButton } from "@/components/ui/motion";
import { Skeleton } from "@/components/ui/skeleton";
import { StatusAlert } from "@/components/ui/status";
import { FieldDescription, FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  FinishOAuth,
  LoginProviders,
  OAuthJoin,
} from "@/components/oauth-login";
import { oauthError } from "@/lib/oauth";
import {
  useLogin,
  type LoginState,
  type LoginOptions,
} from "@/hooks/use-login";
import { isValidEmail } from "@/lib/email";
import { supportsPasskeys } from "@/lib/passkeys";

export function LoginPage() {
  const { search } = useLocation();
  const params = new URLSearchParams(search);
  const invite = params.get("invite")?.trim() ?? "";
  const error = params.get("oauth_error");
  if (params.get("oauth") === "signin")
    return (
      <FinishOAuth
        render={(challenge) => (
          <LoginScreen invite="" options={{ challenge }} />
        )}
      />
    );
  if (params.get("oauth") === "join")
    return (
      <OAuthJoin
        render={(joining, profile) => (
          <LoginScreen
            invite={joining === "create" ? profile.invite : ""}
            options={{
              joining,
              suggested: joining === "create" ? profile.suggested : "",
            }}
          />
        )}
      />
    );
  return (
    <LoginScreen
      key={search}
      invite={invite}
      options={{ initialError: error ? oauthError(error) : "" }}
    />
  );
}

function LoginScreen({
  invite,
  options,
}: {
  invite: string;
  options: LoginOptions;
}) {
  const { t } = useTranslation();
  const state = useLogin(invite, options);
  const [forgot, setForgot] = useState(false);
  const { publicSettings, challenge, credentials, isLogin, captcha } = state;
  const plainHttp =
    window.location.protocol === "http:" && !window.isSecureContext;
  if (
    plainHttp &&
    (captcha.settings.isLoading || publicSettings?.cookie_secure)
  ) {
    return (
      <AuthCard>
        {publicSettings?.cookie_secure ? (
          <StatusAlert
            variant="warning"
            description={t("auth.httpsRequired")}
          />
        ) : (
          <Skeleton className="h-24 w-full" />
        )}
      </AuthCard>
    );
  }
  function toggleForgot() {
    captcha.resetCaptcha();
    captcha.setCaptchaHint("");
    state.setError("");
    setForgot(!forgot);
  }
  return (
    <AuthCard description={challenge ? credentials.username : undefined}>
      {plainHttp && (
        <StatusAlert
          variant="warning"
          role="status"
          className="mb-4"
          description={t("auth.httpWarning")}
        />
      )}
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
          {isLogin && state.passwordSessionError && (
            <SessionNotice
              className="mb-4"
              outcome="auth.passwordChanged"
              failure={state.passwordSessionError}
            />
          )}
          {options.joining && !challenge && (
            <p className="mb-4 text-center text-sm text-muted-foreground">
              {t(
                options.joining === "existing"
                  ? "oauth.loginFirst"
                  : "oauth.chooseName",
              )}
            </p>
          )}
          <LoginForm state={state} />
          {!challenge &&
            !options.joining &&
            publicSettings &&
            (isLogin || !state.emailCode.sent) && (
              <LoginProviders
                providers={publicSettings.login_providers.filter(
                  (p) => isLogin || p.signup,
                )}
                captcha={captcha}
                invite={credentials.invite.trim()}
                disabled={state.loading}
              />
            )}
          {!challenge && <LoginFooter state={state} onForgot={toggleForgot} />}
        </>
      )}
    </AuthCard>
  );
}

function LoginFooter({
  state,
  onForgot,
}: {
  state: LoginState;
  onForgot: () => void;
}) {
  const { t } = useTranslation();
  const {
    joining,
    publicSettings,
    isLogin,
    loading,
    passwordSignup,
    switchMode,
  } = state;
  if (!publicSettings) return null;
  return (
    <div className="mt-4 flex flex-wrap items-center justify-center gap-x-4 gap-y-1 text-sm">
      {joining ? (
        <Button asChild variant="link" className="h-8 px-0 text-primary">
          <Link to="/login" replace>
            {t("oauth.back")}
          </Link>
        </Button>
      ) : (
        passwordSignup && (
          <Button
            type="button"
            variant="link"
            className="h-8 px-0 text-primary"
            disabled={loading}
            onClick={switchMode}
          >
            {t(isLogin ? "auth.signUp" : "auth.signIn")}
          </Button>
        )
      )}
      {isLogin &&
        (publicSettings.email_enabled ? (
          <Button
            type="button"
            variant="link"
            className="h-8 px-0 text-muted-foreground"
            disabled={loading}
            onClick={onForgot}
          >
            {t("mail.forgot")}
          </Button>
        ) : (
          <span className="text-muted-foreground">
            {t("mail.contactAdmin")}
          </span>
        ))}
    </div>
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
              {typeof error === "string" ? (
                <StatusAlert
                  variant="destructive"
                  description={t(error, {
                    defaultValue: t("auth.errors.failed"),
                  })}
                />
              ) : (
                <SessionNotice {...error} />
              )}
            </motion.div>
          )}
        </AnimatePresence>
        <LoginActions state={state} />
      </motion.form>
      {challenge && (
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
    <motion.div
      className={
        isLogin &&
        !challenge &&
        supportsPasskeys() &&
        !!state.publicSettings?.login_providers.length
          ? "grid grid-cols-[minmax(0,1fr)_auto] gap-2"
          : "space-y-2"
      }
    >
      <AnimatedButton>
        <Button
          type="submit"
          variant="primary"
          className="w-full max-sm:h-11"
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
          className="w-full max-sm:h-11"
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
      {!state.passwordless && (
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
            <FieldDescription>
              {t("auth.passwordRequirements")}
            </FieldDescription>
          )}
          {fieldErrors.password && (
            <FieldError>{t(fieldErrors.password)}</FieldError>
          )}
        </div>
      )}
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
