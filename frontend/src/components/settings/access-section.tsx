import { TriangleAlert } from "lucide-react";
import { useTranslation } from "react-i18next";

import { SegmentedControl } from "@/components/ui/segmented-control";
import { StatusAlert } from "@/components/ui/status";
import type { SystemSettings } from "@/lib/api";
import { ServerGroup } from "./server-group";
import { SettingBlock, SettingsGroup } from "./settings-layout";
import { NumberRow, SwitchRow } from "./settings-rows";
import type { ServerDraft } from "./use-server-settings";

interface AccessSectionProps {
  settings: SystemSettings;
  onChange: (updates: Partial<SystemSettings>) => void;
  /** The node that serves the dashboard; it alone handles sign-in. */
  server: ServerDraft;
}

/** Registration policy, session and API-key limits, and an external Cap service. */
export function AccessSection({ settings, onChange, server }: AccessSectionProps) {
  const { t } = useTranslation();

  return (
    <>
      {settings.registration_mode === "open" && !settings.captcha_enabled ? (
        <StatusAlert
          variant="warning"
          icon={<TriangleAlert className="size-4" aria-hidden="true" />}
          title={t("settings.openRegistrationWarningTitle")}
          description={t("settings.openRegistrationWarningDescription")}
        />
      ) : null}

      <SettingsGroup id="access.registration">
        <SettingBlock id="registration_mode" inRowGroup>
          <SegmentedControl
            ariaLabel={t("settings.registrationMode")}
            options={["open", "invite", "closed"] as const}
            label={(mode) => t(`settings.registrationModes.${mode}`)}
            value={settings.registration_mode}
            onChange={(registration_mode) => onChange({ registration_mode })}
            className="max-sm:w-full max-sm:[&>button]:flex-1 max-sm:[&>button]:px-2"
          />
        </SettingBlock>
        <SwitchRow
          id="oauth_only_registration"
          checked={settings.oauth_only_registration}
          onCheckedChange={(oauth_only_registration) =>
            onChange({ oauth_only_registration })
          }
        />
      </SettingsGroup>

      <SettingsGroup id="access.session">
        <SwitchRow
          id="captcha_enabled"
          checked={settings.captcha_enabled}
          onCheckedChange={(captcha_enabled) => onChange({ captcha_enabled })}
        />
        <NumberRow
          id="session_ttl_days"
          value={settings.session_ttl_days}
          onValueChange={(session_ttl_days) => onChange({ session_ttl_days })}
        />
        <NumberRow
          id="api_key_max_per_user"
          value={settings.api_key_max_per_user}
          onValueChange={(api_key_max_per_user) => onChange({ api_key_max_per_user })}
        />
      </SettingsGroup>

      <ServerGroup id="access.cap" server={server} />
    </>
  );
}
