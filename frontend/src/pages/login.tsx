import { useCallback, useState, useEffect, useId, useRef, type Dispatch, type RefObject, type SetStateAction } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { Eye, EyeOff, KeyRound } from "lucide-react";
import { MonoizeLogo } from "@/components/MonoizeLogo";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { FieldDescription, FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { DashboardApiError } from "@/lib/api";
import type { PublicSystemSettings } from "@/lib/system-settings";
import { supportsPasskeys } from "@/lib/passkeys";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Skeleton } from "@/components/ui/skeleton";
import { StatusAlert } from "@/components/ui/status";
import { CapCaptcha } from "@/components/CapCaptcha";
import {
  LanguageDropdown,
  ThemeDropdown,
} from "@/components/preference-menus";
import { useAuth } from "@/hooks/use-auth";
import { usePublicSettings } from "@/lib/swr";
import { motion, AnimatePresence } from "framer-motion";
import { AnimatedButton } from "@/components/ui/motion";

const authErrorKeys: Record<string, string> = {
  invalid_credentials: "auth.errors.invalidCredentials",
  invalid_username: "auth.usernameRequirements",
  reserved_username: "auth.errors.reservedUsername",
  invalid_password: "auth.errors.invalidPassword",
  registration_disabled: "auth.errors.registrationDisabled",
  username_exists: "auth.errors.usernameExists",
  account_disabled: "auth.errors.accountDisabled",
  captcha_required: "auth.errors.captchaRequired",
  captcha_invalid: "auth.captchaError",
  captcha_unavailable: "auth.captchaUnavailable",
  two_factor_expired: "apiErrors.two_factor_expired",
  two_factor_locked: "apiErrors.two_factor_locked",
  two_factor_reused: "apiErrors.two_factor_reused",
  invalid_two_factor: "apiErrors.invalid_two_factor",
  passkey_origin: "apiErrors.passkey_origin",
  passkey_invalid: "apiErrors.passkey_invalid",
  passkey_cancelled: "apiErrors.passkey_cancelled",
  passkey_busy: "apiErrors.passkey_busy",
};

const USERNAME_ERROR_CODES = new Set([
  "invalid_username",
  "reserved_username",
  "username_exists",
]);

const USERNAME_PATTERN = /^[a-zA-Z0-9_]{3,22}$/;
const MIN_PASSWORD_LENGTH = 8;

interface FieldErrors {
  username?: string;
  password?: string;
  invite?: string;
}

/** DSA9a: only an in-app path other than /login may be a return target. */
function returnPathFromState(state: unknown): string {
  const from = (
    state as { from?: { pathname?: string; search?: string; hash?: string } } | null
  )?.from;
  const pathname = from?.pathname;
  if (
    !pathname ||
    !pathname.startsWith("/") ||
    pathname.startsWith("//") ||
    pathname === "/login"
  ) {
    return "/dashboard";
  }
  return `${pathname}${from?.search ?? ""}${from?.hash ?? ""}`;
}

const containerVariants = {
  hidden: { opacity: 0 },
  visible: {
    opacity: 1,
    transition: {
      staggerChildren: 0.1,
      delayChildren: 0.2,
    },
  },
};

const itemVariants = {
  hidden: { opacity: 0, y: 20 },
  visible: { opacity: 1, y: 0 },
};

function useCredentials(initialInvite: string) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [invite, setInvite] = useState(initialInvite);
  const [fieldErrors, setFieldErrors] = useState<FieldErrors>({});
  const usernameRef = useRef<HTMLInputElement>(null);
  const passwordRef = useRef<HTMLInputElement>(null);
  const inviteRef = useRef<HTMLInputElement>(null);

  const showFieldErrors = (errors: FieldErrors) => {
    setFieldErrors(errors);
    if (errors.username) usernameRef.current?.focus();
    else if (errors.password) passwordRef.current?.focus();
    else if (errors.invite) inviteRef.current?.focus();
  };

  const validate = (isLogin: boolean, inviteRequired: boolean) => {
    const errors: FieldErrors = {};
    if (!username) errors.username = "auth.errors.usernameRequired";
    else if (!isLogin && !USERNAME_PATTERN.test(username)) errors.username = "auth.usernameRequirements";
    if (!password) errors.password = "auth.errors.passwordRequired";
    else if (!isLogin && password.length < MIN_PASSWORD_LENGTH) errors.password = "auth.errors.invalidPassword";
    if (!isLogin && inviteRequired && !invite.trim()) errors.invite = "apiErrors.invite_required";
    showFieldErrors(errors);
    return !errors.username && !errors.password && !errors.invite;
  };

  return {
    username, setUsername, usernameRef, password, setPassword, passwordRef, invite, setInvite, inviteRef,
    fieldErrors, setFieldErrors, showFieldErrors, validate,
  };
}

function useCaptcha(setError: (key: string) => void) {
  const [captchaToken, setCaptchaToken] = useState("");
  const [captchaHint, setCaptchaHint] = useState("");
  const [captchaResetKey, setCaptchaResetKey] = useState(0);

  const handleCaptchaError = useCallback(() => {
    setError("auth.captchaError");
  }, [setError]);

  const handleCaptchaToken = useCallback((token: string) => {
    setCaptchaToken(token);
    if (token) setCaptchaHint("");
  }, []);

  const resetCaptcha = useCallback(() => {
    setCaptchaToken("");
    setCaptchaResetKey((key) => key + 1);
  }, []);
  return { captchaToken, captchaHint, captchaResetKey, handleCaptchaError, handleCaptchaToken, setCaptchaHint, resetCaptcha };
}

function useLogin(initialInvite: string): LoginState {
  const credentials = useCredentials(initialInvite);
  const { username, password, invite, setPassword, showFieldErrors } = credentials;
  const [signUp, setSignUp] = useState(Boolean(initialInvite));
  const [showPassword, setShowPassword] = useState(false);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(false);
  const { setCaptchaHint, resetCaptcha, ...captcha } = useCaptcha(setError);
  const { captchaToken } = captcha;

  const {
    data: publicSettings,
    error: publicSettingsError,
    isLoading: publicSettingsLoading,
    isValidating: publicSettingsValidating,
    mutate: retryPublicSettings,
  } = usePublicSettings();
  const mode = publicSettings?.registration_mode ?? "closed";
  const isLogin = !signUp || mode === "closed";
  const captchaActive = Boolean(
    publicSettings?.captcha_enabled && publicSettings.cap_api_endpoint,
  );

  const { login, verifyLogin, loginWithPasskey, register, user } = useAuth();
  const [usingPasskey, setUsingPasskey] = useState(false);
  const unavailable = publicSettingsLoading || !publicSettings ||
    (publicSettings.captcha_enabled && !publicSettings.cap_api_endpoint);
  const [challenge, setChallenge] = useState("");
  const [code, setCode] = useState("");
  const verification = code.trim();
  const validCode = /^\d{6}$/.test(verification) || /^[a-f0-9]{24}$/i.test(verification.replace(/[- ]/g, ""));
  const navigate = useNavigate();
  const location = useLocation();
  const returnPath = returnPathFromState(location.state);

  // Every successful sign-in lands here, so there is exactly one redirect path.
  useEffect(() => {
    if (user) {
      navigate(returnPath, { replace: true });
    }
  }, [user, navigate, returnPath]);

  const submit = async (passkey = false) => {
    setError("");

    if (loading) return;
    if (challenge) {
      if (!validCode) return;
    } else {
      if (passkey) showFieldErrors({});
      else if (!credentials.validate(isLogin, mode === "invite")) return;
      if (captchaActive && !captchaToken) {
        setCaptchaHint("auth.errors.captchaRequired");
        return;
      }
    }

    setLoading(true);
    setUsingPasskey(passkey);
    try {
      if (passkey) {
        await loginWithPasskey(captchaToken);
      } else if (challenge) {
        await verifyLogin(challenge, verification);
      } else if (isLogin) {
        const ticket = await login(username, password, captchaToken);
        if (ticket) {
          setPassword("");
          setShowPassword(false);
          resetCaptcha();
          setChallenge(ticket);
        }
      } else {
        await register(username, password, captchaToken, invite.trim() || undefined);
      }
    } catch (err) {
      const code = err instanceof DashboardApiError ? err.code : "";
      const key = Object.hasOwn(authErrorKeys, code)
        ? authErrorKeys[code]
        : "auth.errors.failed";
      if (!isLogin && err instanceof DashboardApiError && (err.param === "invite_code" || code.startsWith("invite_"))) {
        showFieldErrors({ invite: code === "plan_not_available" ? "codes.invitePlanUnavailable" : `apiErrors.${code}` });
      } else if (USERNAME_ERROR_CODES.has(code)) {
        showFieldErrors({ username: key });
      } else if (code === "invalid_password") {
        showFieldErrors({ password: key });
      } else {
        setError(key);
      }
      if (challenge) {
        setCode("");
        if (code === "two_factor_expired" || code === "two_factor_locked") setChallenge("");
      } else {
        resetCaptcha();
        if (captchaActive) setCaptchaHint("auth.captchaReverify");
      }
    } finally {
      setLoading(false);
      setUsingPasskey(false);
    }
  };

  const switchMode = () => {
    setSignUp(isLogin);
    setError("");
    showFieldErrors({});
    setCaptchaHint("");
    resetCaptcha();
  };

  return {
    credentials, mode, isLogin, showPassword, setShowPassword, error, setError, loading, usingPasskey,
    ...captcha, switchMode,
    publicSettings, publicSettingsError, publicSettingsLoading, publicSettingsValidating, retryPublicSettings,
    challenge, setChallenge, code, setCode, validCode, unavailable, submit,
  };
}

interface LoginState {
  credentials: {
    username: string;
    password: string;
    invite: string;
    setUsername: (value: string) => void;
    setPassword: (value: string) => void;
    setInvite: (value: string) => void;
    usernameRef: RefObject<HTMLInputElement | null>;
    passwordRef: RefObject<HTMLInputElement | null>;
    inviteRef: RefObject<HTMLInputElement | null>;
    fieldErrors: FieldErrors;
    setFieldErrors: Dispatch<SetStateAction<FieldErrors>>;
  };
  mode: PublicSystemSettings["registration_mode"];
  isLogin: boolean;
  showPassword: boolean;
  setShowPassword: Dispatch<SetStateAction<boolean>>;
  error: string;
  setError: (value: string) => void;
  loading: boolean;
  usingPasskey: boolean;
  captchaHint: string;
  captchaToken: string;
  captchaResetKey: number;
  handleCaptchaToken: (token: string) => void;
  handleCaptchaError: () => void;
  switchMode: () => void;
  publicSettings?: PublicSystemSettings;
  publicSettingsError: unknown;
  publicSettingsLoading: boolean;
  publicSettingsValidating: boolean;
  retryPublicSettings: () => Promise<unknown>;
  challenge: string;
  setChallenge: (value: string) => void;
  code: string;
  setCode: (value: string) => void;
  validCode: boolean;
  unavailable: boolean;
  submit: (passkey?: boolean) => Promise<void>;
}

export function LoginPage() {
  const { search } = useLocation();
  const invite = new URLSearchParams(search).get("invite")?.trim() ?? "";
  return <LoginScreen key={invite} invite={invite} />;
}

function LoginScreen({ invite }: { invite: string }) {
  const { t } = useTranslation();
  const state = useLogin(invite);
  const { publicSettings, publicSettingsError, challenge, credentials: { username } } = state;
  const siteDescription = publicSettings?.site_description?.trim() ?? "";
  return (
    <div className="h-dvh overflow-y-auto overscroll-contain scrollbar-gutter-stable p-4">
      <div className="flex min-h-full flex-col gap-4">
        <motion.div
          initial={{ opacity: 0, y: -20 }}
          animate={{ opacity: 1, y: 0 }}
          transition={{ duration: 0.3, ease: [0.16, 1, 0.3, 1] }}
          className="flex shrink-0 justify-end gap-2"
        >
          <ThemeDropdown iconOnly />
          <LanguageDropdown iconOnly />
        </motion.div>

        <motion.div
          initial="hidden"
          animate="visible"
          variants={containerVariants}
          className="my-auto w-full max-w-md shrink-0 self-center"
        >
          <Card className="overflow-hidden">
            <CardHeader className="text-center">
              <motion.div
                variants={itemVariants}
                className="mx-auto mb-4 size-14 text-foreground"
              >
                <MonoizeLogo className="h-full w-full" />
              </motion.div>
              <motion.div variants={itemVariants}>
                {publicSettings ? (
                  <CardTitle className="text-2xl">
                    <h1 className="font-display">{publicSettings.site_name}</h1>
                  </CardTitle>
                ) : publicSettingsError ? (
                  <CardTitle className="text-2xl">
                    <h1 className="font-display">Monoize</h1>
                  </CardTitle>
                ) : (
                  <Skeleton className="mx-auto h-8 w-48" />
                )}
              </motion.div>
              {publicSettings ? (
                challenge ? (
                  <CardDescription>{username}</CardDescription>
                ) : siteDescription ? (
                  <motion.div variants={itemVariants}>
                    <CardDescription>{siteDescription}</CardDescription>
                  </motion.div>
                ) : null
              ) : publicSettingsError ? null : (
                <Skeleton className="mx-auto h-4 w-40" />
              )}
            </CardHeader>
            <CardContent>
              {invite && publicSettings?.registration_mode === "closed" && !challenge ? (
                <StatusAlert variant="warning" className="mb-4" description={t("auth.errors.registrationDisabled")} />
              ) : null}
              <LoginForm state={state} />
            </CardContent>
          </Card>
        </motion.div>
      </div>
    </div>
  );
}

function LoginForm({ state }: { state: LoginState }) {
  const { t } = useTranslation();
  const formId = useId();
  const {
    challenge, code, setCode, setChallenge, error, setError, submit, loading, usingPasskey,
    validCode, unavailable, mode, isLogin, switchMode,
  } = state;
  return (
    <>
      <motion.form
        variants={containerVariants}
        onSubmit={(event) => { event.preventDefault(); void submit(); }}
        noValidate
        className="space-y-4"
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
            <CaptchaField state={state} />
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
                <AlertDescription>{t(error)}</AlertDescription>
              </Alert>
            </motion.div>
          )}
        </AnimatePresence>
        <motion.div variants={itemVariants} className="space-y-2">
          <AnimatedButton>
            <Button
              type="submit"
              variant="primary"
              className="w-full"
              disabled={loading || (challenge ? !validCode : unavailable)}
            >
              {loading && !usingPasskey
                ? t("common.loading")
                : isLogin
                  ? t("auth.signIn")
                  : t("auth.signUp")}
            </Button>
          </AnimatedButton>
          {isLogin && !challenge && supportsPasskeys() && (
            <Button type="button" className="w-full" variant="outline" disabled={loading || unavailable} onClick={() => void submit(true)}>
              <KeyRound aria-hidden />{t(usingPasskey ? "common.loading" : "passkeys.signIn")}
            </Button>
          )}
        </motion.div>
      </motion.form>
      {challenge ? (
        <Button type="button" variant="link" className="mt-2 w-full" disabled={loading} onClick={() => {
          setChallenge("");
          setCode("");
          setError("");
        }}>
          {t("twoFactor.back")}
        </Button>
      ) : mode !== "closed" && (
        <Button type="button" variant="link" className="mt-2 w-full" disabled={loading} onClick={switchMode}>
          {t(isLogin ? "auth.signUp" : "auth.signIn")}
        </Button>
      )}
    </>
  );
}

function CredentialFields({ state }: { state: LoginState }) {
  const { t } = useTranslation();
  const { isLogin, showPassword, setShowPassword, mode, credentials } = state;
  const {
    username, usernameRef, setUsername, password, passwordRef, setPassword,
    invite, inviteRef, setInvite, fieldErrors, setFieldErrors,
  } = credentials;
  const usernameId = useId();
  const passwordId = useId();
  const inviteId = useId();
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
          <FieldDescription>
            {t("auth.usernameRequirements")}
          </FieldDescription>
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
              setFieldErrors((current) => ({ ...current, password: undefined }));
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
            aria-label={t(showPassword ? "auth.hidePassword" : "auth.showPassword")}
            aria-pressed={showPassword}
            onClick={() => setShowPassword((current) => !current)}
          >
            {showPassword ? <EyeOff aria-hidden="true" /> : <Eye aria-hidden="true" />}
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
      {!isLogin && (
        <div className="space-y-2">
          <Label htmlFor={inviteId}>{t(mode === "invite" ? "codes.inviteRequired" : "codes.inviteOptional")}</Label>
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
            aria-describedby={fieldErrors.invite ? `${inviteId}-error` : undefined}
            onChange={(event) => {
              setInvite(event.target.value);
              setFieldErrors((current) => ({ ...current, invite: undefined }));
            }}
          />
          {fieldErrors.invite && (
            <FieldError id={`${inviteId}-error`}>{t(fieldErrors.invite, { defaultValue: t("apiErrors.invite_invalid") })}</FieldError>
          )}
        </div>
      )}
    </>
  );
}

function CaptchaField({ state }: { state: LoginState }) {
  const { t, i18n } = useTranslation();
  const {
    publicSettings, publicSettingsError, publicSettingsLoading, publicSettingsValidating, retryPublicSettings,
    captchaHint, captchaToken, captchaResetKey, handleCaptchaToken, handleCaptchaError,
  } = state;
  if (publicSettings && !publicSettings.captcha_enabled) return null;
  return (
    <div className="space-y-2">
      {publicSettingsError && !publicSettings ? (
        <Alert variant="destructive">
          <AlertDescription className="flex flex-wrap items-center justify-between gap-3">
            <span className="min-w-0 flex-1 basis-40">
              {t("auth.settingsLoadFailed")}
            </span>
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={publicSettingsValidating}
              onClick={() => void retryPublicSettings()}
            >
              {t(publicSettingsValidating ? "common.loading" : "common.retry")}
            </Button>
          </AlertDescription>
        </Alert>
      ) : publicSettingsLoading ? (
        <Skeleton className="h-12 w-full rounded-md" />
      ) : publicSettings?.captcha_enabled &&
        !publicSettings.cap_api_endpoint ? (
        <Alert variant="destructive">
          <AlertDescription>
            {t("auth.captchaUnavailable")}
          </AlertDescription>
        </Alert>
      ) : publicSettings?.captcha_enabled &&
        publicSettings.cap_api_endpoint ? (
        <>
          <CapCaptcha
            key={i18n.language}
            apiEndpoint={publicSettings.cap_api_endpoint}
            language={i18n.language}
            resetKey={captchaResetKey}
            onTokenChange={handleCaptchaToken}
            onError={handleCaptchaError}
          />
          {captchaHint && !captchaToken ? (
            <p role="alert" className="text-sm text-error-foreground">
              {t(captchaHint)}
            </p>
          ) : null}
        </>
      ) : null}
    </div>
  );
}
