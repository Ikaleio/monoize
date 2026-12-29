import { useTranslation } from "react-i18next";
import { SwitchField } from "@/components/ui/form-cards";
import { toastApiError } from "@/lib/api-error";
import { saveKeyAccess, useKeyAccess } from "@/lib/service";

/** Whether a request must carry a key. Without any key there is nothing to require yet. */
export function KeyAccess({ hasKeys }: { hasKeys: boolean }) {
  const { t } = useTranslation();
  const { data } = useKeyAccess();
  if (!data || !(hasKeys || data.require_key)) return null;
  return (
    <SwitchField
      id="require-key"
      label={t("apiKeys.requireKey")}
      description={t("apiKeys.requireKeyHelp")}
      checked={data.require_key}
      onCheckedChange={(require_key) =>
        void saveKeyAccess(require_key, data.revision).catch((error) =>
          toastApiError(error, t, t("apiKeys.failedUpdate")),
        )
      }
    />
  );
}
