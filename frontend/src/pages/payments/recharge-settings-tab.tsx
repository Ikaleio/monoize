import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { ServerSettingRow } from "@/components/settings/server-setting-row";
import { SettingRowFrame } from "@/components/settings/settings-layout";
import { SettingsSaveBar } from "@/components/settings/settings-save-bar";
import { useServerDraft } from "@/components/settings/use-server-settings";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { QueryError } from "@/components/ui/query-error";
import { Skeleton } from "@/components/ui/skeleton";
import { useUnsavedChangesGuard } from "@/hooks/use-unsaved-changes-guard";
import { apiErrorParam, toastApiError } from "@/lib/api-error";
import { patchSettingsOptimistic, useSettings } from "@/lib/swr";

const ORIGIN = "recharge_public_origin";
const ORDER_SETTINGS = [
  "recharge_order_ttl_secs",
  "recharge_max_pending_orders",
  "recharge_tick_interval_secs",
];

/**
 * Settings that apply to every payment channel. The origin belongs to the site; the
 * order limits belong to the node that serves the dashboard, the only one that takes
 * recharge orders.
 */
export function RechargeSettingsTab() {
  const { t } = useTranslation();
  const { data: settings, error, isValidating, mutate } = useSettings();
  const orders = useServerDraft("");
  const [origin, setOrigin] = useState<string | null>(null);
  const [originError, setOriginError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  // Byte units and raw text live in the rows; a new key drops them on discard.
  const [generation, setGeneration] = useState(0);

  const originDirty =
    settings !== undefined &&
    origin !== null &&
    origin.trim() !== settings[ORIGIN];
  const dirty = originDirty || orders.dirty;
  const guard = useUnsavedChangesGuard(dirty);

  if (!settings || !orders.data) {
    return error || orders.failed ? (
      <QueryError
        onRetry={() => Promise.all([mutate(), orders.retry()])}
        retrying={isValidating || orders.retrying}
      />
    ) : (
      <Card className="divide-y" aria-busy="true">
        {[ORIGIN, ...ORDER_SETTINGS].map((id) => (
          <div key={id} className="px-4 py-4 sm:px-6">
            <Skeleton className="h-9 w-full" />
          </div>
        ))}
      </Card>
    );
  }

  const saveOrigin = async () => {
    if (!originDirty) return true;
    try {
      await patchSettingsOptimistic({ [ORIGIN]: origin.trim() });
      setOrigin(null);
      return true;
    } catch (reason) {
      if (apiErrorParam(reason) === ORIGIN) {
        const label = t("settings.rechargePublicOrigin");
        setOriginError(t("settings.invalidSettingValue", { label }));
        document.getElementById(ORIGIN)?.focus();
      } else {
        toastApiError(reason, t, t("settings.failedSave"));
      }
      return false;
    }
  };

  const save = async () => {
    setSaving(true);
    try {
      if ((await saveOrigin()) && (await orders.save()))
        toast.success(t("settings.saved"));
    } finally {
      setSaving(false);
    }
  };

  const discard = () => {
    setOrigin(null);
    setOriginError(null);
    orders.discard();
    setGeneration((value) => value + 1);
  };

  return (
    <div className="flex min-w-0 flex-col gap-6">
      <Card className="overflow-clip [container-type:inline-size]">
        <fieldset
          key={generation}
          disabled={saving}
          className="min-w-0 divide-y"
        >
          <SettingRowFrame
            id={ORIGIN}
            label={t("settings.rechargePublicOrigin")}
            description={t("settings.rechargePublicOriginDescription")}
            error={originError}
          >
            <Input
              id={ORIGIN}
              autoComplete="off"
              spellCheck={false}
              aria-invalid={originError !== null || undefined}
              value={origin ?? settings[ORIGIN]}
              placeholder={t("settings.rechargePublicOriginPlaceholder")}
              onChange={(event) => {
                setOrigin(event.target.value);
                setOriginError(null);
              }}
            />
          </SettingRowFrame>
          {ORDER_SETTINGS.map((id) => (
            <ServerSettingRow key={id} id={id} server={orders} />
          ))}
        </fieldset>
      </Card>
      <SettingsSaveBar
        open={dirty || saving}
        saving={saving}
        blockedReason={orders.blockedReason}
        error={orders.error}
        onDiscard={discard}
        onSave={() => void save()}
      />
      {guard}
    </div>
  );
}
