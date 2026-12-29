import { useState } from "react";
import { useTranslation } from "react-i18next";
import { installService } from "@/lib/shell";
import { shellErrorMessage } from "./shell-error";

/** Installs and starts the service, and keeps what went wrong. */
export function useInstall() {
  const { t } = useTranslation();
  const [installing, setInstalling] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const install = async () => {
    setInstalling(true);
    setError(null);
    try {
      await installService();
    } catch (reason) {
      setError(shellErrorMessage(reason, t));
    } finally {
      setInstalling(false);
    }
  };
  return { installing, error, install };
}
