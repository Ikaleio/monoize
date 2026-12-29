import type { TFunction } from "i18next";
import { toast } from "sonner";
import { apiErrorMessage } from "@/lib/api-error";
import { ShellError } from "@/lib/shell";

/** What to tell the user about a failed action of the window. */
export function shellErrorMessage(error: unknown, t: TFunction): string {
  if (!(error instanceof ShellError)) return apiErrorMessage(error, t);
  switch (error.code) {
    case "missing_command":
      // The message of this code is the path where the engine should be.
      return t("service.missingCommand", { path: error.message });
    case "app_running":
      // The message of this code is the name of the app.
      return t("clients.quitFirst", { name: error.message });
    case "offline":
      return t("service.offline");
    case "other":
      // The window has no code for this, so its own words are all there is to help.
      return `${t("service.failed")} ${error.message}`;
  }
}

export const toastShellError = (error: unknown, t: TFunction) =>
  toast.error(shellErrorMessage(error, t));
