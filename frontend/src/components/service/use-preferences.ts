import { useTranslation } from "react-i18next";
import { useTheme } from "@/hooks/use-theme";
import { setLanguage } from "@/i18n";
import {
  preferredLanguage,
  savePreferences,
  useShell,
  type Preferences,
} from "@/lib/shell";
import { toastShellError } from "./shell-error";

/** The preferences of the window. A change is stored first and then shown. */
export function usePreferences() {
  const { t } = useTranslation();
  const { preferences } = useShell();
  const { setTheme } = useTheme();
  const save = async (patch: Partial<Preferences>) => {
    const next = { ...preferences, ...patch };
    try {
      await savePreferences(next);
      if (patch.theme) setTheme(patch.theme);
      if (patch.language) setLanguage(preferredLanguage(next));
    } catch (error) {
      toastShellError(error, t);
    }
  };
  return { preferences, save };
}
