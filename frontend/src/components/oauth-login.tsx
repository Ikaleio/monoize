import { useEffect, useRef, useState, type ReactNode } from "react";
import { Link, useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { LoaderCircle } from "lucide-react";
import { AuthCard } from "@/components/auth-card";
import { Button } from "@/components/ui/button";
import { StatusAlert } from "@/components/ui/status";
import { Skeleton } from "@/components/ui/skeleton";
import type { useCaptcha } from "@/hooks/use-captcha";
import { useAuth } from "@/hooks/use-auth";
import { usePublicSettings } from "@/lib/swr";
import { DashboardApiError } from "@/lib/api";
import { SessionConfirmationError } from "@/lib/login-session";
import {
  oauthError,
  providerName,
  startOAuth,
  usePendingIdentity,
  type OAuthProvider,
  type PendingIdentity,
  type ProviderId,
} from "@/lib/oauth";
import { cn } from "@/lib/utils";
import { IdentityMark, OAuthBrand } from "./oauth-brand";

/** External sign-in shares the same entry point for new and returning accounts. */
export function LoginProviders({
  providers,
  invite,
  captcha,
  disabled,
}: {
  providers: OAuthProvider[];
  invite: string;
  captcha: ReturnType<typeof useCaptcha>;
  disabled: boolean;
}) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState<ProviderId>();
  const [error, setError] = useState("");
  if (!providers.length) return null;
  async function start(id: ProviderId) {
    if (!captcha.ready()) return;
    setBusy(id);
    setError("");
    try {
      await startOAuth(id, "login", invite, captcha.captchaToken);
    } catch (reason) {
      if (captcha.active) captcha.resetCaptcha();
      setBusy(undefined);
      setError(oauthError(reason));
    }
  }
  return (
    <div className="mt-5 space-y-4">
      <div className="flex items-center gap-3 text-xs text-muted-foreground">
        <span className="h-px flex-1 bg-border" />
        {t("oauth.other")}
        <span className="h-px flex-1 bg-border" />
      </div>
      {error && <StatusAlert variant="destructive" description={t(error)} />}
      <div className="grid grid-cols-2 gap-2">
        {providers.map(({ id, name }, index) => {
          const full = providers.length % 2 === 1 && index === 0;
          const title = providerName(id, name);
          const label = t("oauth.continue", { provider: title });
          return (
            <Button
              type="button"
              variant={id === "apple" ? "default" : "outline"}
              key={id}
              className={cn(
                "min-w-0 gap-2 px-2 max-sm:h-11 [&_svg]:size-[18px]",
                full && "col-span-2",
              )}
              aria-label={label}
              title={label}
              disabled={disabled || captcha.unavailable || !!busy}
              onClick={() => void start(id)}
            >
              {busy === id ? (
                <LoaderCircle className="animate-spin" aria-hidden />
              ) : (
                <OAuthBrand id={id} size={18} />
              )}
              <span className="truncate">{full ? label : title}</span>
            </Button>
          );
        })}
      </div>
    </div>
  );
}

function Waiting({ error }: { error?: string }) {
  const { t } = useTranslation();
  return (
    <AuthCard>
      {error ? (
        <>
          <StatusAlert
            variant="destructive"
            description={t(error, {
              defaultValue: t("apiErrors.oauth_provider"),
            })}
          />
          <Button asChild variant="outline" className="mt-4 w-full">
            <Link to="/login" replace>
              {t("oauth.back")}
            </Link>
          </Button>
        </>
      ) : (
        <div className="space-y-3" aria-busy>
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
      )}
    </AuthCard>
  );
}

/** Redeem one pending sign-in even if React remounts effects in development. */
export function FinishOAuth({
  render,
}: {
  render: (challenge: string) => ReactNode;
}) {
  const { finishOAuth } = useAuth();
  const [challenge, setChallenge] = useState("");
  const [error, setError] = useState("");
  const started = useRef(false);
  const navigate = useNavigate();
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void finishOAuth()
      .then((ticket) => {
        if (ticket) setChallenge(ticket);
        else void navigate("/dashboard", { replace: true });
      })
      .catch((reason) => {
        if (reason instanceof SessionConfirmationError)
          setError(reason.messageKey);
        else if (
          reason instanceof DashboardApiError &&
          reason.code === "account_disabled"
        )
          setError("auth.errors.accountDisabled");
        else setError(oauthError(reason));
      });
  }, [finishOAuth, navigate]);
  return challenge ? render(challenge) : <Waiting error={error} />;
}

export type JoinMode = "create" | "existing";

/** A verified external profile is not permission to merge it with an existing account. */
export function OAuthJoin({
  render,
}: {
  render: (mode: JoinMode, profile: PendingIdentity) => ReactNode;
}) {
  const { t } = useTranslation();
  const { loading } = useAuth();
  const { data: profile, error } = usePendingIdentity(!loading);
  const settings = usePublicSettings();
  // Session adoption clears SWR before the form can redirect to the dashboard.
  const [choice, setChoice] = useState<{
    mode: JoinMode;
    profile: PendingIdentity;
  }>();
  if (choice) return render(choice.mode, choice.profile);
  if (error || settings.error)
    return <Waiting error={oauthError(error || settings.error)} />;
  if (!profile || !settings.data) return <Waiting />;
  const provider = settings.data.login_providers.find(
    (p) => p.id === profile.identity.provider,
  );
  if (!provider) return <Waiting error="apiErrors.oauth_config" />;
  const signup =
    provider.signup && settings.data.registration_mode !== "closed";
  return (
    <AuthCard>
      <div className="flex items-center gap-3 rounded-md border p-3">
        <IdentityMark identity={profile.identity} />
        <div className="min-w-0">
          <div className="text-sm font-medium">
            {providerName(provider.id, provider.name)}
          </div>
          {profile.identity.display_name && (
            <div className="truncate text-sm text-muted-foreground">
              {profile.identity.display_name}
            </div>
          )}
        </div>
      </div>
      <p className="my-4 text-sm text-muted-foreground">
        {t(signup ? "oauth.choose" : "oauth.existingOnly")}
      </p>
      <div className="grid gap-2">
        <Button
          variant="primary"
          onClick={() => setChoice({ mode: "existing", profile })}
        >
          {t("oauth.useExisting")}
        </Button>
        {signup && (
          <Button
            variant="outline"
            onClick={() => setChoice({ mode: "create", profile })}
          >
            {t("oauth.create")}
          </Button>
        )}
        <Button asChild variant="link">
          <Link to="/login" replace>
            {t("oauth.back")}
          </Link>
        </Button>
      </div>
    </AuthCard>
  );
}
