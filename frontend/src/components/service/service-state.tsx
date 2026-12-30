import type { ReactNode } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import type { To } from "react-router-dom";
import type { StatusVariant } from "@/components/ui/status";
import { toastApiError } from "@/lib/api-error";
import {
  isRestarting,
  restartService,
  useService,
  type Health,
  type Service,
} from "@/lib/service";
import { installService, openConfigFile, useShell } from "@/lib/shell";
import { useProviders } from "@/lib/swr";
import { shellErrorMessage, toastShellError } from "./shell-error";

export const PROVIDERS = "/dashboard/providers";

/** What solves a state: a page to go to, or something to do at once. */
export type ServiceAction = {
  kind: "install" | "add" | "show" | "open_file" | "address" | "restart";
  label: string;
  busy?: boolean;
} & ({ to: To; state?: object } | { run: () => void });

export type ServiceState = {
  /** `neutral` is no problem, but nothing to be glad about either. */
  variant: StatusVariant | "neutral";
  busy?: boolean;
  /** Names the state in a word or two. */
  label: string;
  reason: ReactNode;
  action?: ServiceAction;
};

export const openFileAction = (t: TFunction): ServiceAction => ({
  kind: "open_file",
  label: t("service.openFile"),
  run: () => void openConfigFile().catch((error) => toastShellError(error, t)),
});

export const restartAction = (t: TFunction, busy = false): ServiceAction => ({
  kind: "restart",
  label: busy ? t("service.restarting") : t("service.restart"),
  busy,
  run: () => void restartService().catch((error) => toastApiError(error, t)),
});

function offlineState(
  { service, installing, installError }: ReturnType<typeof useShell>,
  t: TFunction,
): ServiceState {
  const missing = service === "missing";
  return {
    variant: installError ? "destructive" : "warning",
    busy: installing || !missing,
    label: missing ? t("service.notRunning") : t("service.reconnecting"),
    reason: installError
      ? shellErrorMessage(installError, t)
      : t("service.offline"),
    action:
      missing || installing
        ? {
            kind: "install",
            label: installing ? t("service.installing") : t("service.install"),
            busy: installing,
            run: () => void installService(),
          }
        : undefined,
  };
}

function runningState(service: Service, t: TFunction): ServiceState {
  if (!service.restart_required)
    return {
      variant: "success",
      label: t("service.running"),
      reason: t("service.runningHint"),
    };
  const { serving, listen } = service;
  const moved = serving !== null && new URL(serving).host !== listen;
  return {
    variant: "warning",
    label: t("service.restartNeeded"),
    reason: moved
      ? t("service.needsRestart", { address: listen })
      : t("service.needsRestartPlain"),
    action: restartAction(t),
  };
}

function keyMissingState(
  health: Extract<Health, { status: "missing_variable" }>,
  provider: { id: string; name: string } | undefined,
  t: TFunction,
): ServiceState {
  return {
    variant: "destructive",
    label: t("service.keyMissing"),
    reason: t("service.missing", {
      provider: provider?.name ?? health.upstream,
      variable: health.variable,
    }),
    action: provider
      ? {
          kind: "show",
          label: t("service.showProvider"),
          to: `${PROVIDERS}?provider=${encodeURIComponent(provider.id)}`,
        }
      : openFileAction(t),
  };
}

/** The state of the service, why it is so, and what to do about it. Undefined until it is known. */
export function useServiceState(): ServiceState | undefined {
  const { t } = useTranslation();
  const shell = useShell();
  const { data: service } = useService();
  const { data: providers } = useProviders(
    undefined,
    service?.health.status === "missing_variable",
  );
  if (shell.service !== "online") return offlineState(shell, t);
  if (!service) return undefined;
  if (isRestarting(service))
    return {
      variant: "neutral",
      busy: true,
      label: t("service.restarting"),
      reason: t("service.restartingHint"),
      action: restartAction(t, true),
    };
  const { health, serving, listen } = service;
  switch (health.status) {
    case "running":
      return runningState(service, t);
    case "needs_upstream":
      return {
        variant: "neutral",
        label: t("service.noProvider"),
        reason: t("service.needsProvider"),
        action: {
          kind: "add",
          label: t("providers.addProvider"),
          to: PROVIDERS,
          state: { create: true },
        },
      };
    case "missing_variable":
      return keyMissingState(
        health,
        providers?.find(({ id }) => id === health.upstream),
        t,
      );
    case "invalid_config":
      return {
        variant: "destructive",
        label: t("service.configError"),
        reason: (
          <>
            {t("service.invalid")} {serving && t("service.stillServing")}{" "}
            <span className="font-mono">{health.message}</span>
          </>
        ),
        action: openFileAction(t),
      };
    case "listen_failed":
      return {
        variant: "destructive",
        label: t("service.addressFailed"),
        reason: [
          t("service.listen", { address: listen }),
          serving &&
            t("service.oldAddress", { address: new URL(serving).host }),
        ]
          .filter(Boolean)
          .join(" "),
        action: {
          kind: "address",
          label: t("service.changeAddress"),
          to: "/dashboard/admin-settings?setting=app_listen",
        },
      };
  }
}
