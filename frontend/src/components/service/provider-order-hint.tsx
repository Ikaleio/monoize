import { useTranslation } from "react-i18next";
import { useService } from "@/lib/service";

/** Whose order counts: that of the Providers list, or that of the active profile. */
export function ProviderOrderHint() {
  const { t } = useTranslation();
  const name = useService().data?.active_profile;
  return name
    ? t("profiles.activeOrder", { name })
    : t("providers.description");
}
