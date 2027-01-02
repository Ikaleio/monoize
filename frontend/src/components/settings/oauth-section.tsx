import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { StatusAlert } from "@/components/ui/status";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  getOAuthAdminConfig,
  OAUTH_PROVIDERS,
  updateOAuthAdminConfig,
  type OAuthProviderAdminConfig,
  type OAuthProviderId,
} from "@/lib/oauth";

export function OAuthSection() {
  const { t } = useTranslation();
  const [active, setActive] = useState<OAuthProviderId>("linuxdo");
  const [config, setConfig] = useState<OAuthProviderAdminConfig | null>(null);
  const [enabled, setEnabled] = useState(false);
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [minTrustLevel, setMinTrustLevel] = useState("0");
  const [redirectUri, setRedirectUri] = useState("");
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const [ready, setReady] = useState<Record<string, boolean>>({});

  useEffect(() => {
    let cancelled = false;
    setConfig(null);
    setMessage("");
    setError("");
    void getOAuthAdminConfig(active)
      .then((data) => {
        if (cancelled) return;
        setConfig(data);
        setEnabled(data.enabled);
        setClientId(data.client_id);
        setMinTrustLevel(String(data.min_trust_level));
        setRedirectUri(data.redirect_uri);
        setClientSecret("");
        setReady((prev) => ({ ...prev, [active]: data.enabled }));
      })
      .catch(() => {
        if (!cancelled) setError("oauth.load_failed");
      });
    return () => {
      cancelled = true;
    };
  }, [active]);

  const save = async () => {
    setSaving(true);
    setMessage("");
    setError("");
    try {
      const updated = await updateOAuthAdminConfig(active, {
        enabled,
        client_id: clientId,
        ...(clientSecret.trim() ? { client_secret: clientSecret.trim() } : {}),
        min_trust_level: Number.parseInt(minTrustLevel, 10) || 0,
        redirect_uri: redirectUri,
      });
      setConfig(updated);
      setClientSecret("");
      setMessage("oauth.saved");
      setReady((prev) => ({ ...prev, [active]: updated.enabled }));
    } catch {
      setError("oauth.save_failed");
    } finally {
      setSaving(false);
    }
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t("oauth.title")}</CardTitle>
        <CardDescription>{t("oauth.description")}</CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <Tabs value={active} onValueChange={(value) => setActive(value as OAuthProviderId)}>
          <TabsList className="flex-wrap">
            {OAUTH_PROVIDERS.map((provider) => (
              <TabsTrigger key={provider} value={provider} className="gap-1.5">
                <span
                  className={`h-1.5 w-1.5 rounded-full ${
                    ready[provider] ? "bg-green-500" : "bg-muted-foreground/40"
                  }`}
                />
                {t(`oauth.providers.${provider}`)}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>

        {message && <StatusAlert variant="success" description={t(message)} />}
        {error && <StatusAlert variant="destructive" description={t(error)} />}

        {config && (
          <div className="space-y-4">
            <div className="space-y-1.5 rounded-md border bg-muted/40 p-3">
              <Label className="text-xs text-muted-foreground">
                {t("oauth.callbackUrl")}
              </Label>
              <div className="flex flex-wrap items-center gap-2">
                <code className="min-w-0 flex-1 break-all text-xs">{config.callback_url}</code>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => void navigator.clipboard?.writeText(config.callback_url)}
                >
                  {t("oauth.copy")}
                </Button>
              </div>
              <p className="text-xs text-muted-foreground">
                {t(`oauth.hints.${active}`, { defaultValue: t("oauth.setupHint") })}
              </p>
            </div>

            <div className="flex items-center justify-between gap-4">
              <Label htmlFor="oauth-enabled">{t("oauth.enable", { provider: t(`oauth.providers.${active}`) })}</Label>
              <Switch
                id="oauth-enabled"
                checked={enabled}
                onCheckedChange={setEnabled}
              />
            </div>

            <div className="space-y-1.5">
              <Label htmlFor="oauth-client-id">{t("oauth.clientId")}</Label>
              <Input
                id="oauth-client-id"
                value={clientId}
                onChange={(event) => setClientId(event.target.value)}
                placeholder={`${t(`oauth.providers.${active}`)} Client ID`}
                autoComplete="off"
              />
            </div>

            <div className="space-y-1.5">
              <Label htmlFor="oauth-client-secret">
                {t("oauth.clientSecret")}
                {config.client_secret_configured ? ` (${t("oauth.configured")})` : ""}
              </Label>
              <Input
                id="oauth-client-secret"
                type="password"
                value={clientSecret}
                onChange={(event) => setClientSecret(event.target.value)}
                placeholder={config.client_secret_configured ? "••••••••" : `${t(`oauth.providers.${active}`)} Client Secret`}
                autoComplete="new-password"
              />
            </div>

            {active === "linuxdo" && (
              <div className="space-y-1.5">
                <Label htmlFor="oauth-min-trust">{t("oauth.minTrustLevel")}</Label>
                <Input
                  id="oauth-min-trust"
                  type="number"
                  min={0}
                  max={4}
                  value={minTrustLevel}
                  onChange={(event) => setMinTrustLevel(event.target.value)}
                />
              </div>
            )}

            <div className="space-y-1.5">
              <Label htmlFor="oauth-redirect-uri">{t("oauth.redirectUri")}</Label>
              <Input
                id="oauth-redirect-uri"
                value={redirectUri}
                onChange={(event) => setRedirectUri(event.target.value)}
                placeholder={t("oauth.redirectUriPlaceholder")}
                autoComplete="off"
              />
            </div>

            <Button type="button" variant="primary" disabled={saving} onClick={() => void save()}>
              {saving ? t("common.loading") : t("common.save")}
            </Button>
          </div>
        )}
      </CardContent>
    </Card>
  );
}
