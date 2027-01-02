import { useEffect, useRef, useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { Check, Link2, LoaderCircle } from "lucide-react";
import { Button } from "@/components/ui/button";
import { StatusAlert } from "@/components/ui/status";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { Skeleton } from "@/components/ui/skeleton";
import { IdentityMark, OAuthBrand } from "./oauth-brand";
import { api } from "@/lib/api";
import { usePublicSettings } from "@/lib/swr";
import {
  providerIds,
  providerName,
  startOAuth,
  useAccountMethods,
  usePendingIdentity,
  oauthError,
  type ProviderId,
  type AccountMethods,
} from "@/lib/oauth";

function useLinkedAccounts() {
  const navigate = useNavigate();
  const { search } = useLocation();
  const query = new URLSearchParams(search);
  const confirming = query.get("oauth") === "confirm";
  const methods = useAccountMethods();
  const profile = usePendingIdentity(confirming);
  const [failure, setError] = useState<string | null>(null);
  const message = query.get("oauth_error") || profile.error || methods.error;
  const [busy, setBusy] = useState<ProviderId>();
  function dismiss() {
    setError(null);
    void navigate("/settings", { replace: true });
  }
  async function start(id: ProviderId, verify = false) {
    setBusy(id);
    setError(null);
    try {
      await startOAuth(id, verify ? "verify" : "link");
    } catch (reason) {
      setError(oauthError(reason));
      setBusy(undefined);
    }
  }
  async function change(id: ProviderId, link: boolean) {
    const identity = profile.data?.identity;
    if (link && !identity) return;
    if (!methods.data) return;
    const update = (data: AccountMethods) => {
      const linked = data.linked.filter(
        (entry) => entry.identity.provider !== id,
      );
      if (link && identity) linked.push({ identity, enabled: true });
      return { ...data, linked };
    };
    setBusy(id);
    setError(null);
    try {
      await methods.mutate(
        async (data) => {
          if (link) await api.request("/auth/oauth/link", { method: "POST" });
          else
            await api.request("/auth/oauth/identities/" + id, {
              method: "DELETE",
            });
          return data && update(data);
        },
        { optimisticData: update(methods.data), rollbackOnError: true },
      );
      if (link) dismiss();
    } catch (reason) {
      setError(oauthError(reason));
    } finally {
      setBusy(undefined);
    }
  }
  return {
    methods,
    profile,
    confirming,
    dismiss,
    start,
    change,
    busy,
    focus: query.has("oauth") || query.has("oauth_error"),
    error: failure || (message ? oauthError(message) : null),
  };
}

function LinkConfirmation({
  username,
  accounts,
  title,
}: {
  username: string;
  accounts: ReturnType<typeof useLinkedAccounts>;
  title: string;
}) {
  const { t } = useTranslation();
  const identity = accounts.profile.data?.identity;
  if (!identity)
    return accounts.profile.isLoading ? (
      <Skeleton className="h-20 w-full" />
    ) : (
      <Button variant="outline" onClick={accounts.dismiss}>
        {t("common.cancel")}
      </Button>
    );
  return (
    <div className="flex flex-wrap items-center gap-3 rounded-md border bg-muted/30 p-3">
      <IdentityMark identity={identity} />
      <div className="min-w-0 flex-1 basis-52 break-words text-sm">
        <div className="font-medium">
          {title} {identity.display_name}
        </div>
        <p className="text-muted-foreground">
          {t("oauth.confirm", { username })}
        </p>
      </div>
      <div className="flex gap-2">
        <Button
          size="sm"
          variant="outline"
          disabled={!!accounts.busy}
          onClick={accounts.dismiss}
        >
          {t("common.cancel")}
        </Button>
        <Button
          size="sm"
          variant="primary"
          disabled={!!accounts.busy}
          onClick={() => void accounts.change(identity.provider, true)}
        >
          {t("oauth.link")}
        </Button>
      </div>
    </div>
  );
}

/** List disabled links too, so users can remove them after a provider is retired. */
export function OAuthAccounts({ username }: { username: string }) {
  const { t } = useTranslation();
  const accounts = useLinkedAccounts();
  const { methods, profile, busy, confirming, focus, error } = accounts;
  const { data } = methods;
  const { data: settings } = usePublicSettings();
  const providers = settings?.login_providers ?? [];
  const root = useRef<HTMLElement>(null);
  const [removing, setRemoving] = useState<ProviderId>();
  const title = (id: ProviderId) =>
    providerName(id, providers.find((p) => p.id === id)?.name);
  const ready = !!data;
  useEffect(() => {
    if (!focus || !ready) return;
    root.current?.focus({ preventScroll: true });
    root.current?.scrollIntoView({ block: "center" });
  }, [focus, ready]);
  if (!data && !error)
    return providers.length ? <Skeleton className="h-24 w-full" /> : null;
  const ids = providerIds.filter(
    (id) =>
      providers.some((p) => p.id === id) ||
      data?.linked.some((p) => p.identity.provider === id),
  );
  if (!ids.length && !focus && !error) return null;
  const pending = profile.data?.identity.provider;
  const needVerification = data && !data.has_password && !data.verified;
  return (
    <section
      ref={root}
      tabIndex={-1}
      className="space-y-3 border-b pb-4 outline-none"
    >
      <h3 className="text-sm font-medium">{t("oauth.accounts")}</h3>
      {error && (
        <StatusAlert
          variant="destructive"
          description={t(error, {
            defaultValue: t("apiErrors.oauth_provider"),
          })}
        />
      )}
      {confirming && (
        <LinkConfirmation
          username={username}
          accounts={accounts}
          title={pending ? title(pending) : ""}
        />
      )}
      {needVerification && !confirming && (
        <p className="text-sm text-muted-foreground">{t("oauth.verifyHint")}</p>
      )}
      {data?.verified && (
        <StatusAlert variant="success" description={t("oauth.verified")} />
      )}
      <div className="divide-y">
        {ids
          .filter((id) => id !== pending)
          .map((id) => {
            const entry = data?.linked.find((p) => p.identity.provider === id);
            const enabled = entry?.enabled;
            return (
              <div
                key={id}
                className="flex flex-wrap items-center gap-x-3 gap-y-2 py-3 first:pt-0 last:pb-0"
              >
                <LinkedProfile id={id} name={title(id)} entry={entry} />
                <div className="ml-auto flex shrink-0 gap-2">
                  {needVerification && enabled && (
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={!!busy || confirming}
                      onClick={() => void accounts.start(id, true)}
                    >
                      {t("oauth.verify")}
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant={entry ? "ghost" : "outline"}
                    aria-label={t(
                      entry ? "oauth.unlinkWith" : "oauth.linkWith",
                      {
                        provider: title(id),
                      },
                    )}
                    disabled={!!busy || confirming}
                    onClick={() =>
                      entry ? setRemoving(id) : void accounts.start(id)
                    }
                  >
                    {busy === id ? (
                      <LoaderCircle className="animate-spin" />
                    ) : (
                      !entry && <Link2 aria-hidden />
                    )}
                    {t(entry ? "oauth.unlink" : "oauth.link")}
                  </Button>
                </div>
              </div>
            );
          })}
      </div>
      <ConfirmDeleteDialog
        open={!!removing}
        onOpenChange={(next) => {
          if (!next) setRemoving(undefined);
        }}
        title={t("oauth.unlinkWith", { provider: removing && title(removing) })}
        description={t("oauth.unlinkHint")}
        confirmLabel={t("oauth.unlink")}
        onConfirm={() => removing && accounts.change(removing, false)}
      />
    </section>
  );
}

function LinkedProfile({
  id,
  name,
  entry,
}: {
  id: ProviderId;
  name: string;
  entry?: AccountMethods["linked"][number];
}) {
  const { t } = useTranslation();
  const { identity, enabled } = entry ?? {};
  return (
    <div className="flex min-w-0 flex-1 basis-36 items-center gap-3">
      {identity ? (
        <IdentityMark identity={identity} />
      ) : (
        <div className="flex size-9 shrink-0 items-center justify-center rounded-full bg-muted/60">
          <OAuthBrand id={id} />
        </div>
      )}
      <div className="min-w-0">
        <div className="truncate text-sm font-medium">{name}</div>
        {identity && (
          <div className="flex items-center gap-1 text-xs text-muted-foreground">
            {enabled && (
              <Check aria-hidden className="size-3.5 shrink-0 text-success" />
            )}
            <span className="truncate">
              {!enabled
                ? t("oauth.off")
                : identity.display_name || t("oauth.linked")}
            </span>
          </div>
        )}
      </div>
    </div>
  );
}
