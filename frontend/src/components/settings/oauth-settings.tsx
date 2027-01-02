import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, LockKeyhole } from "lucide-react";
import { OAuthBrand } from "@/components/oauth-brand";
import { Switch } from "@/components/ui/switch";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Label } from "@/components/ui/label";
import { CopyButton } from "@/components/ui/copy-button";
import { SegmentedControl } from "@/components/ui/segmented-control";
import { cn } from "@/lib/utils";
import type { SystemSettings } from "@/lib/api";
import {
  emptyProvider,
  providerIds,
  providerName,
  type OAuthConfig,
  type ProviderId,
} from "@/lib/oauth";
import { SettingsGroup, SettingBlock } from "./settings-layout";
import { SiteOriginLink } from "./site-origin-link";

interface ProviderProps {
  id: ProviderId;
  config: OAuthConfig;
  update: (change: Partial<OAuthConfig>) => void;
  origin: string;
}

function Credentials({ id, config, update, origin }: ProviderProps) {
  const { t } = useTranslation();
  const prefix = useId();
  const apple = id === "apple";
  const stored = config.client_secret === "__set__";
  const callback =
    origin.trim().replace(/\/+$/, "") +
    "/api/dashboard/auth/oauth/" +
    id +
    "/callback";
  function field(
    key: "name" | "client_id" | "issuer" | "team_id" | "key_id",
    label: string,
    placeholder?: string,
  ) {
    return (
      <div className="min-w-0 space-y-2">
        <Label htmlFor={prefix + key}>{label}</Label>
        <Input
          id={prefix + key}
          autoComplete="off"
          spellCheck={false}
          value={config[key]}
          placeholder={placeholder}
          maxLength={key === "name" ? 40 : undefined}
          onChange={(e) => update({ [key]: e.target.value })}
        />
      </div>
    );
  }
  const secret = {
    id: prefix + "secret",
    autoComplete: "new-password",
    spellCheck: false,
    placeholder: stored
      ? t("oauth.stored")
      : apple
        ? "-----BEGIN PRIVATE KEY-----"
        : undefined,
    value: stored ? "" : config.client_secret,
    onChange: (e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) =>
      update({ client_secret: e.target.value || (stored ? "__set__" : "") }),
  };
  return (
    <>
      {origin.trim() && (
        <div className="space-y-2">
          <p className="text-sm font-medium">{t("oauth.callback")}</p>
          <div className="flex min-w-0 items-center gap-2 rounded-md border bg-muted/40 pl-3 pr-1">
            <code className="min-w-0 flex-1 select-all break-all py-2 text-xs leading-5">
              {callback}
            </code>
            <CopyButton value={callback} label={t("oauth.copyCallback")} />
          </div>
        </div>
      )}
      <div className="grid min-w-0 gap-4 [@container(min-width:32rem)]:grid-cols-2">
        {id === "oidc" && (
          <>
            {field("name", t("oauth.name"), "OpenID Connect")}
            {field("issuer", "Issuer URL", "https://id.example.com")}
          </>
        )}
        <div className={apple ? "col-span-full" : ""}>
          {field(
            "client_id",
            apple ? "Services ID" : "Client ID",
            apple ? "com.example.web" : undefined,
          )}
        </div>
        {apple && (
          <>
            {field("team_id", "Team ID")}
            {field("key_id", "Key ID")}
          </>
        )}
        <div className={cn("min-w-0 space-y-2", apple && "col-span-full")}>
          <Label htmlFor={secret.id}>
            {apple ? t("oauth.appleKey") : "Client Secret"}
          </Label>
          {apple ? (
            <Textarea
              {...secret}
              rows={3}
              className="min-h-16 font-mono text-xs [-webkit-text-security:disc] placeholder:[-webkit-text-security:none]"
            />
          ) : (
            <Input {...secret} type="password" />
          )}
        </div>
      </div>
      {id === "linuxdo" && (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-sm font-medium">{t("oauth.trust")}</span>
          <SegmentedControl
            options={["0", "1", "2", "3", "4"] as const}
            label={(level) => "L" + level}
            value={String(config.min_trust_level)}
            ariaLabel={t("oauth.trust")}
            onChange={(level) => update({ min_trust_level: Number(level) })}
          />
        </div>
      )}
      <Label className="flex w-fit cursor-pointer items-center gap-2 leading-5">
        <Checkbox
          checked={config.signup}
          onCheckedChange={(signup) => update({ signup: signup === true })}
        />
        {t("oauth.allowSignup")}
      </Label>
    </>
  );
}

function ProviderSettings(
  props: ProviderProps & { open: boolean; toggle: () => void },
) {
  const { id, config, update, open, toggle } = props;
  const { t } = useTranslation();
  const panel = useId();
  const title = providerName(id, config.name);
  const status = config.enabled
    ? config.signup
      ? "oauth.signup"
      : "oauth.loginOnly"
    : config.client_id
      ? "oauth.off"
      : "oauth.unset";
  return (
    <div className="px-4 sm:px-6">
      <div className="flex items-center gap-4">
        <button
          type="button"
          aria-expanded={open}
          aria-controls={open ? panel : undefined}
          onClick={toggle}
          className="flex min-w-0 flex-1 items-center gap-3 rounded-md py-4 text-left text-sm focus-visible:ring-2 focus-visible:ring-ring"
        >
          <span className="flex size-6 shrink-0 items-center justify-center">
            <OAuthBrand id={id} />
          </span>
          <span className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1">
            <span className="truncate font-medium">{title}</span>
            <span className="flex shrink-0 items-center gap-1.5 text-xs text-muted-foreground">
              {config.enabled && (
                <span className="size-1.5 rounded-full bg-success" />
              )}
              {t(status)}
            </span>
          </span>
          <ChevronDown
            aria-hidden
            className={cn(
              "size-4 shrink-0 text-muted-foreground transition-transform",
              open && "rotate-180",
            )}
          />
        </button>
        <Switch
          aria-label={t("oauth.enable", { provider: title })}
          checked={config.enabled}
          onCheckedChange={(enabled) => {
            update({ enabled });
            if (enabled && !open && !config.client_id) toggle();
          }}
        />
      </div>
      {open && (
        <div
          id={panel}
          className="space-y-4 pb-5 [@container(min-width:32rem)]:pl-9"
        >
          <Credentials {...props} />
        </div>
      )}
    </div>
  );
}

/** Sign-up eligibility is independent of whether existing users can sign in. */
export function OAuthSettingsGroup({
  settings,
  onChange,
}: {
  settings: SystemSettings;
  onChange: (patch: Partial<SystemSettings>) => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState<ProviderId>();
  const { oauth, site_public_origin } = settings;
  return (
    <SettingsGroup id="access.oauth">
      <SettingBlock id="oauth">
        <div className="divide-y">
          <div className="flex items-center gap-3 px-4 py-4 sm:px-6">
            <span className="flex size-6 shrink-0 items-center justify-center">
              <LockKeyhole className="size-[18px]" aria-hidden />
            </span>
            <Label className="flex-1 leading-5" htmlFor="password-signup">
              {t("oauth.passwordSignup")}
            </Label>
            <Switch
              id="password-signup"
              checked={oauth.password_signup}
              onCheckedChange={(password_signup) =>
                onChange({ oauth: { ...oauth, password_signup } })
              }
            />
          </div>
          {providerIds.map((id) => {
            const config = oauth.providers[id] ?? emptyProvider;
            return (
              <ProviderSettings
                key={id}
                id={id}
                config={config}
                origin={site_public_origin}
                open={open === id}
                toggle={() => setOpen(open === id ? undefined : id)}
                update={(change) =>
                  onChange({
                    oauth: {
                      ...oauth,
                      providers: {
                        ...oauth.providers,
                        [id]: { ...config, ...change },
                      },
                    },
                  })
                }
              />
            );
          })}
          <SiteOriginLink origin={site_public_origin} />
        </div>
      </SettingBlock>
    </SettingsGroup>
  );
}
