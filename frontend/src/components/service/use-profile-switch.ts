import { useState } from "react";
import { useTranslation } from "react-i18next";
import { toastApiError } from "@/lib/api-error";
import { activateProfile } from "@/lib/service";

/** Switches the profile. `switching` is the one on its way, where null stands for all providers. */
export function useProfileSwitch() {
  const { t } = useTranslation();
  const [switching, setSwitching] = useState<string | null>();
  const switchTo = async (name: string | null) => {
    setSwitching(name);
    try {
      await activateProfile(name);
    } catch (error) {
      toastApiError(error, t);
    } finally {
      setSwitching(undefined);
    }
  };
  return { switching, switchTo };
}
