import { useState, useEffect, useRef } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { DashboardApiError } from "@/lib/api";
import { sendSignupCode } from "@/lib/api-mail";
import { isValidEmail } from "@/lib/email";
import { SessionConfirmationError } from "@/lib/login-session";
import { useAuth } from "./use-auth";
import { useCaptcha } from "./use-captcha";
import { useEmailCode } from "./use-email-code";

const authErrorKeys: Record<string, string> = {
  oauth_expired: "apiErrors.oauth_expired",
  oauth_linked: "apiErrors.oauth_linked",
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
const SIGNUP_DRAFT_KEY = "monoize:signup-draft";
const SIGNUP_CODE_KEY = "monoize:signup-email";
const SIGNUP_DRAFT_TTL_MS = 10 * 60 * 1000;

interface SignupDraft {
  username: string;
  email: string;
  invite: string;
  sentAt: number;
}

function readSignupDraft(initialInvite: string): SignupDraft | null {
  try {
    const raw = window.sessionStorage.getItem(SIGNUP_DRAFT_KEY);
    if (!raw) return null;
    const draft = JSON.parse(raw) as Partial<SignupDraft>;
    if (
      typeof draft.username !== "string" ||
      typeof draft.email !== "string" ||
      typeof draft.invite !== "string" ||
      typeof draft.sentAt !== "number" ||
      Date.now() - draft.sentAt > SIGNUP_DRAFT_TTL_MS
    ) {
      window.sessionStorage.removeItem(SIGNUP_DRAFT_KEY);
      return null;
    }
    if (initialInvite && draft.invite && draft.invite !== initialInvite) {
      return null;
    }
    return draft as SignupDraft;
  } catch {
    return null;
  }
}

function writeSignupDraft(draft: SignupDraft | null) {
  try {
    if (draft) {
      window.sessionStorage.setItem(SIGNUP_DRAFT_KEY, JSON.stringify(draft));
    } else {
      window.sessionStorage.removeItem(SIGNUP_DRAFT_KEY);
    }
  } catch {
    // Ignore storage errors in restricted contexts.
  }
}

interface FieldErrors {
  username?: string;
  password?: string;
  invite?: string;
  email?: string;
}

/** DSA9a: only an in-app path other than /login may be a return target. */
function returnPathFromState(state: unknown): string {
  const from = (
    state as {
      from?: { pathname?: string; search?: string; hash?: string };
    } | null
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

function useCredentials(
  initialInvite: string,
  restored: SignupDraft | null,
  suggested = "",
) {
  const [username, setUsername] = useState(
    () => restored?.username ?? suggested,
  );
  const [password, setPassword] = useState("");
  const [invite, setInvite] = useState(
    () => initialInvite || restored?.invite || "",
  );
  const [email, setEmail] = useState(() => restored?.email ?? "");
  const emailRef = useRef<HTMLInputElement>(null);
  const [fieldErrors, setFieldErrors] = useState<FieldErrors>({});
  const usernameRef = useRef<HTMLInputElement>(null);
  const passwordRef = useRef<HTMLInputElement>(null);
  const inviteRef = useRef<HTMLInputElement>(null);

  const showFieldErrors = (errors: FieldErrors) => {
    setFieldErrors(errors);
    if (errors.username) usernameRef.current?.focus();
    else if (errors.password) passwordRef.current?.focus();
    else if (errors.invite) inviteRef.current?.focus();
    else if (errors.email) emailRef.current?.focus();
  };

  const validate = (
    isLogin: boolean,
    inviteRequired: boolean,
    needsEmail: boolean,
    passwordless: boolean,
  ) => {
    const errors: FieldErrors = {};
    if (!username) errors.username = "auth.errors.usernameRequired";
    else if (!isLogin && !USERNAME_PATTERN.test(username))
      errors.username = "auth.usernameRequirements";
    if (!passwordless && !password)
      errors.password = "auth.errors.passwordRequired";
    else if (!passwordless && !isLogin && password.length < MIN_PASSWORD_LENGTH)
      errors.password = "auth.errors.invalidPassword";
    if (!isLogin && inviteRequired && !invite.trim())
      errors.invite = "apiErrors.invite_required";
    if (needsEmail && !isValidEmail(email.trim()))
      errors.email = "userSettings.errors.invalidEmail";
    showFieldErrors(errors);
    return !Object.keys(errors).length;
  };

  const validateEmailSend = (inviteRequired: boolean) => {
    const errors: FieldErrors = {};
    if (inviteRequired && !invite.trim())
      errors.invite = "apiErrors.invite_required";
    if (!isValidEmail(email.trim()))
      errors.email = "userSettings.errors.invalidEmail";
    showFieldErrors(errors);
    return !Object.keys(errors).length;
  };

  return {
    username,
    setUsername,
    usernameRef,
    password,
    setPassword,
    passwordRef,
    invite,
    setInvite,
    inviteRef,
    email,
    setEmail,
    emailRef,
    fieldErrors,
    setFieldErrors,
    showFieldErrors,
    validate,
    validateEmailSend,
  };
}

export interface LoginOptions {
  joining?: "create" | "existing";
  suggested?: string;
  challenge?: string;
  initialError?: string;
}

function useLoginState(initialInvite: string, options: LoginOptions) {
  const [restored] = useState(() =>
    options.joining || options.challenge
      ? null
      : readSignupDraft(initialInvite),
  );
  const credentials = useCredentials(
    initialInvite,
    restored,
    options.suggested,
  );
  const [signUp, setSignUp] = useState(
    options.joining
      ? options.joining === "create"
      : Boolean(initialInvite || restored),
  );
  const [showPassword, setShowPassword] = useState(false);
  const [error, setError] = useState<
    string | { outcome: string; failure: SessionConfirmationError }
  >(options.initialError ?? "");
  const [loading, setLoading] = useState(false);
  const [usingPasskey, setUsingPasskey] = useState(false);
  const [sendingCode, setSendingCode] = useState(false);
  const captcha = useCaptcha(setError);
  const publicSettings = captcha.settings.data;
  const mode = publicSettings?.registration_mode ?? "closed";
  const passwordSignup = mode !== "closed" && !!publicSettings?.password_signup;
  const isLogin =
    !signUp ||
    mode === "closed" ||
    (!passwordSignup && options.joining !== "create");
  const passwordless = !isLogin && options.joining === "create";
  const needsEmail = !isLogin && !!publicSettings?.email_verification_required;
  const emailCode = useEmailCode(credentials.email, SIGNUP_CODE_KEY);
  const [resending, setResending] = useState(false);
  const [challenge, setChallenge] = useState(options.challenge ?? "");
  const [code, setCode] = useState("");
  const verification = code.trim();
  const validCode =
    /^\d{6}$/.test(verification) ||
    /^[a-f0-9]{24}$/i.test(verification.replace(/[- ]/g, ""));

  function switchMode() {
    setSignUp(isLogin);
    setError("");
    credentials.showFieldErrors({});
    setResending(false);
    captcha.setCaptchaHint("");
    captcha.resetCaptcha();
    if (!isLogin) {
      writeSignupDraft(null);
      emailCode.clearStored();
    }
  }

  return {
    credentials,
    showPassword,
    setShowPassword,
    loading,
    setLoading,
    usingPasskey,
    setUsingPasskey,
    sendingCode,
    setSendingCode,
    captcha,
    publicSettings,
    isLogin,
    mode,
    passwordless,
    passwordSignup,
    joining: options.joining,
    needsEmail,
    emailCode,
    code,
    setCode,
    challenge,
    setChallenge,
    validCode,
    verification,
    error,
    setError,
    resending,
    setResending,
    switchMode,
  };
}

function handleLoginError(
  state: ReturnType<typeof useLoginState>,
  err: unknown,
  usedCaptcha: boolean,
) {
  const {
    isLogin,
    credentials: { showFieldErrors },
    captcha,
    challenge,
    setCode,
    setChallenge,
    setError,
  } = state;
  if (err instanceof SessionConfirmationError) {
    // Registration, invite redemption, and any one-time challenges have already committed.
    if (!isLogin) state.switchMode();
    else {
      captcha.resetCaptcha();
      captcha.setCaptchaHint("");
    }
    state.credentials.setPassword("");
    state.setShowPassword(false);
    setCode("");
    setChallenge("");
    setError({
      outcome: !isLogin
        ? "auth.accountCreated"
        : challenge
          ? "auth.twoFactorAccepted"
          : "auth.signInAccepted",
      failure: err,
    });
    return;
  }
  const code = err instanceof DashboardApiError ? err.code : "";
  const key = Object.hasOwn(authErrorKeys, code)
    ? authErrorKeys[code]
    : "auth.errors.failed";
  if (
    !isLogin &&
    err instanceof DashboardApiError &&
    (err.param === "invite_code" || code.startsWith("invite_"))
  ) {
    showFieldErrors({
      invite:
        code === "plan_not_available"
          ? "codes.invitePlanUnavailable"
          : `apiErrors.${code}`,
    });
  } else if (USERNAME_ERROR_CODES.has(code)) {
    showFieldErrors({ username: key });
  } else if (code === "invalid_password") {
    showFieldErrors({ password: key });
  } else if (state.needsEmail && state.emailCode.handleError(err)) {
    state.setResending(false);
    if (code === "email_rate_limited" && usedCaptcha && captcha.active) {
      captcha.resetCaptcha();
      captcha.setCaptchaHint("");
      return;
    }
  } else if (
    state.needsEmail &&
    (code === "invalid_email" ||
      code === "email_in_use" ||
      code === "email_required")
  ) {
    showFieldErrors({ email: `apiErrors.${code}` });
  } else {
    setError(code.startsWith("email_") ? `apiErrors.${code}` : key);
  }
  if (challenge) {
    setCode("");
    if (code === "two_factor_expired" || code === "two_factor_locked")
      setChallenge("");
  } else if (usedCaptcha && captcha.active) {
    captcha.resetCaptcha();
    captcha.setCaptchaHint("auth.captchaReverify");
  }
}

function useLoginRedirect(signedIn: boolean, joining: LoginOptions["joining"]) {
  const navigate = useNavigate();
  const location = useLocation();
  const returnPath =
    joining === "existing"
      ? "/settings?oauth=confirm"
      : returnPathFromState(location.state);

  // Every successful sign-in lands here, so there is exactly one redirect path.
  useEffect(() => {
    if (signedIn) {
      navigate(returnPath, { replace: true });
    }
  }, [signedIn, navigate, returnPath]);
}

export function useLogin(initialInvite: string, options: LoginOptions = {}) {
  const state = useLoginState(initialInvite, options);
  const {
    credentials,
    isLogin,
    mode,
    challenge,
    captcha,
    needsEmail,
    emailCode,
  } = state;
  const { username, password, invite, email } = credentials;
  const {
    login,
    verifyLogin,
    loginWithPasskey,
    register,
    user,
    passwordSessionError,
    clearPasswordSessionError,
  } = useAuth();
  useLoginRedirect(!!user, options.joining);

  async function submit(action: "submit" | "passkey" | "resend" = "submit") {
    if (state.loading || (!challenge && captcha.unavailable)) return;
    state.setError("");
    const passkey = action === "passkey";
    const send =
      needsEmail && (!emailCode.sent || state.resending || action === "resend");
    const useChallenge = !challenge && (!needsEmail || send);
    if (challenge) {
      if (!state.validCode) return;
    } else {
      if (passkey) credentials.showFieldErrors({});
      else if (action === "resend") {
        if (!credentials.validateEmailSend(mode === "invite")) return;
      } else if (
        !credentials.validate(
          isLogin,
          mode === "invite",
          needsEmail,
          state.passwordless,
        )
      )
        return;
      if (needsEmail && !send && !emailCode.validate()) return;
      if (action === "resend" && captcha.active && !captcha.captchaToken) {
        state.setResending(true);
        return;
      }
      if (useChallenge && !captcha.ready()) return;
    }
    const inviteCode = invite.trim() || undefined;
    clearPasswordSessionError();
    state.setLoading(true);
    state.setUsingPasskey(passkey);
    state.setSendingCode(send);
    try {
      if (passkey) {
        await loginWithPasskey(captcha.captchaToken);
      } else if (challenge) {
        await verifyLogin(challenge, state.verification);
      } else if (isLogin) {
        const ticket = await login(username, password, captcha.captchaToken);
        if (ticket) {
          credentials.setPassword("");
          state.setShowPassword(false);
          captcha.resetCaptcha();
          state.setChallenge(ticket);
        }
      } else if (send) {
        const trimmedEmail = email.trim();
        const result = await sendSignupCode(
          trimmedEmail,
          captcha.captchaToken,
          inviteCode,
        );
        writeSignupDraft({
          username,
          email: trimmedEmail,
          invite: inviteCode ?? "",
          sentAt: Date.now(),
        });
        emailCode.sentCode(result.retry_after_seconds);
        state.setResending(false);
        captcha.resetCaptcha();
      } else {
        await register({
          username,
          oauth: state.passwordless || undefined,
          password: state.passwordless ? "" : password,
          invite_code: inviteCode,
          ...(needsEmail
            ? { email: email.trim(), email_code: emailCode.code.trim() }
            : { captcha_token: captcha.captchaToken }),
        });
        writeSignupDraft(null);
        emailCode.clearStored();
      }
    } catch (err) {
      handleLoginError(state, err, useChallenge);
    } finally {
      state.setLoading(false);
      state.setUsingPasskey(false);
      state.setSendingCode(false);
    }
  }
  return { ...state, submit, passwordSessionError };
}

export type LoginState = ReturnType<typeof useLogin>;
