import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";

import { ServerSettingRow } from "@/components/settings/server-setting-row";
import { SiteOriginLink } from "@/components/settings/site-origin-link";
import { SettingsSaveBar } from "@/components/settings/settings-save-bar";
import { useServerDraft } from "@/components/settings/use-server-settings";
import { Card } from "@/components/ui/card";
import { QueryError } from "@/components/ui/query-error";
import { Skeleton } from "@/components/ui/skeleton";
import { useUnsavedChangesGuard } from "@/hooks/use-unsaved-changes-guard";
import { useSettings } from "@/lib/swr";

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
  // Byte units and raw text live in the rows; a new key drops them on discard.
  const [generation, setGeneration] = useState(0);

  const guard = useUnsavedChangesGuard(orders.dirty);

  if (!settings || !orders.data) {
    return error || orders.failed ? (
      <QueryError
        onRetry={() => Promise.all([mutate(), orders.retry()])}
        retrying={isValidating || orders.retrying}
      />
    ) : (
      <Card className="divide-y" aria-busy="true">
        {["site_public_origin", ...ORDER_SETTINGS].map((id) => (
          <div key={id} className="px-4 py-4 sm:px-6">
            <Skeleton className="h-9 w-full" />
          </div>
        ))}
      </Card>
    );
  }

  const save = async () => {
    if (await orders.save()) toast.success(t("settings.saved"));
  };

  const discard = () => {
    orders.discard();
    setGeneration((value) => value + 1);
  };

  return (
    <div className="flex min-w-0 flex-col gap-6">
      <Card className="overflow-clip [container-type:inline-size]">
        <fieldset
          key={generation}
          disabled={orders.saving}
          className="min-w-0 divide-y"
        >
          <SiteOriginLink origin={settings.site_public_origin} />
          {ORDER_SETTINGS.map((id) => (
            <ServerSettingRow key={id} id={id} server={orders} />
          ))}
        </fieldset>
      </Card>
      <SettingsSaveBar
        open={orders.dirty || orders.saving}
        saving={orders.saving}
        blockedReason={orders.blockedReason}
        error={orders.error}
        onDiscard={discard}
        onSave={() => void save()}
      />
      {guard}
    </div>
  );
}
