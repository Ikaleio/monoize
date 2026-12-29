import { useContext } from "react";
import { useTranslation } from "react-i18next";

import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { DisconnectMode, SystemSettings } from "@/lib/api";
import { SettingRow, SettingsGroup } from "./settings-layout";
import { SettingsLinks } from "./settings-links";
import { SwitchRow } from "./settings-rows";
import { PAYMENT_LINKS, SettingsSearchContext } from "./settings-search";

interface BillingSectionProps {
  settings: SystemSettings;
  onChange: (updates: Partial<SystemSettings>) => void;
}

/** Settlement policy for clients that leave early, and for missing usage or prices. */
export function BillingSection({ settings, onChange }: BillingSectionProps) {
  const { t } = useTranslation();
  const searching = useContext(SettingsSearchContext) !== null;

  return (
    <>
      <SettingsGroup id="billing">
        <SettingRow id="monoize_disconnect_mode">
          <Select
            value={settings.monoize_disconnect_mode}
            onValueChange={(monoize_disconnect_mode: DisconnectMode) =>
              onChange({ monoize_disconnect_mode })
            }
          >
            <SelectTrigger id="monoize_disconnect_mode">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectGroup>
                <SelectItem value="exact">{t("settings.disconnectExact")}</SelectItem>
                <SelectItem value="balanced">{t("settings.disconnectBalanced")}</SelectItem>
                <SelectItem value="immediate">{t("settings.disconnectImmediate")}</SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
        </SettingRow>
        <SwitchRow
          id="allow_free_when_unpriced"
          checked={settings.allow_free_when_unpriced}
          onCheckedChange={(allow_free_when_unpriced) => onChange({ allow_free_when_unpriced })}
        />
        <SwitchRow
          id="allow_free_when_missing_usage"
          checked={settings.allow_free_when_missing_usage}
          onCheckedChange={(allow_free_when_missing_usage) =>
            onChange({ allow_free_when_missing_usage })
          }
        />
      </SettingsGroup>
      {/* Search results list these links by themselves. */}
      {searching ? null : <SettingsLinks links={PAYMENT_LINKS} />}
    </>
  );
}
