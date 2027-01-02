import { TriangleAlert } from "lucide-react";
import { useTranslation } from "react-i18next";

import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import type { SystemSettings } from "@/lib/api";
import { DashboardPerformanceTargets } from "./dashboard-performance-targets";
import { useSettingsRowState } from "./settings-context";
import { SettingBlock, SettingRow, SettingsGroup } from "./settings-layout";
import { SwitchRow } from "./settings-rows";

interface SiteSectionProps {
  settings: SystemSettings;
  onChange: (updates: Partial<SystemSettings>) => void;
  availableModelIds: string[];
  modelsLoading: boolean;
  modelsError?: unknown;
  onRetryModels: () => void;
}

function isHttpsOrigin(value: string): boolean {
  const origin = value.trim();
  if (!/^https:\/\/[^/?#@\\\s]+$/.test(origin)) return false;
  try {
    return Boolean(new URL(origin).hostname);
  } catch {
    return false;
  }
}

function SiteAddress({
  settings,
  onChange,
}: Pick<SiteSectionProps, "settings" | "onChange">) {
  const { t } = useTranslation();
  const { fieldError } = useSettingsRowState();
  const recommendSecure =
    !settings.cookie_secure && isHttpsOrigin(settings.site_public_origin);

  return (
    <>
      <SettingRow id="site_public_origin">
        <Input
          id="site_public_origin"
          autoComplete="off"
          spellCheck={false}
          inputMode="url"
          aria-invalid={
            fieldError?.entryId === "site_public_origin" || undefined
          }
          value={settings.site_public_origin}
          placeholder={t("settings.sitePublicOriginPlaceholder")}
          onChange={(event) =>
            onChange({ site_public_origin: event.target.value })
          }
        />
      </SettingRow>
      <SettingRow
        id="cookie_secure"
        switchControl
        hint={
          recommendSecure && (
            <span
              id="cookie-secure-hint"
              role="status"
              className="mt-1.5 flex items-start gap-1.5 text-warning-foreground"
            >
              <TriangleAlert aria-hidden className="mt-0.5 size-4 shrink-0" />
              {t("settings.cookieSecureRecommendation")}
            </span>
          )
        }
      >
        <Switch
          id="cookie_secure"
          checked={settings.cookie_secure}
          aria-describedby={recommendSecure ? "cookie-secure-hint" : undefined}
          onCheckedChange={(cookie_secure) => onChange({ cookie_secure })}
        />
      </SettingRow>
    </>
  );
}

/** Site identity, public URLs, and the home dashboard performance targets. */
export function SiteSection({
  settings,
  onChange,
  availableModelIds,
  modelsLoading,
  modelsError,
  onRetryModels,
}: SiteSectionProps) {
  const { t } = useTranslation();

  return (
    <>
      <SettingsGroup id="site">
        <SettingRow id="site_name">
          <Input
            id="site_name"
            value={settings.site_name}
            onChange={(e) => onChange({ site_name: e.target.value })}
          />
        </SettingRow>
        <SettingRow id="site_description">
          <Input
            id="site_description"
            value={settings.site_description}
            onChange={(e) => onChange({ site_description: e.target.value })}
          />
        </SettingRow>
        <SiteAddress settings={settings} onChange={onChange} />
        <SettingRow id="api_base_url">
          <Input
            id="api_base_url"
            value={settings.api_base_url}
            onChange={(e) => onChange({ api_base_url: e.target.value })}
            placeholder={t("settings.apiBaseUrlPlaceholder")}
          />
        </SettingRow>
        <SwitchRow
          id="check_updates"
          checked={settings.check_updates}
          onCheckedChange={(check_updates) => onChange({ check_updates })}
        />
      </SettingsGroup>

      <SettingsGroup id="site.dashboard">
        <SettingBlock id="dashboard_performance_targets">
          <DashboardPerformanceTargets
            settings={settings}
            availableModelIds={availableModelIds}
            modelsLoading={modelsLoading}
            modelsError={modelsError}
            onRetryModels={onRetryModels}
            onChange={onChange}
          />
        </SettingBlock>
      </SettingsGroup>
    </>
  );
}
