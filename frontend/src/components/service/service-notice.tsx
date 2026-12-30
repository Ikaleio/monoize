import { Loader2 } from "lucide-react";
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation } from "react-router-dom";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { StatusAlert } from "@/components/ui/status";
import { toastApiError } from "@/lib/api-error";
import {
  restartService,
  useService,
  type Health,
  type Service,
} from "@/lib/service";
import { openConfigFile, useShell } from "@/lib/shell";
import { useProviders } from "@/lib/swr";
import { toastShellError } from "./shell-error";
import { useInstall } from "./use-install";

const PROVIDERS = "/dashboard/providers";

/** One problem and the one thing to do about it, in the form of `QueryError`. */
function Notice({
  variant,
  action,
  children,
}: {
  variant: "warning" | "destructive";
  action?: ReactNode;
  children: ReactNode;
}) {
  const body = (
    <AlertDescription className="flex flex-wrap items-center justify-between gap-3">
      <span className="min-w-0 flex-1 basis-40 [overflow-wrap:anywhere]">
        {children}
      </span>
      {action}
    </AlertDescription>
  );
  return (
    // The page below keeps room for its scrollbar, and the edges have to line up.
    <div className="mb-4 shrink-0 overflow-hidden px-3 scrollbar-gutter-stable md:px-6 lg:px-8">
      <div className="mx-auto w-full max-w-6xl">
        {variant === "destructive" ? (
          <Alert variant="destructive" className="py-3">
            {body}
          </Alert>
        ) : (
          <StatusAlert variant="warning" className="py-3">
            {body}
          </StatusAlert>
        )}
      </div>
    </div>
  );
}

function NoticeButton(props: {
  disabled?: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      className="text-foreground"
      {...props}
    />
  );
}

function NoticeLink({ to, children }: { to: string; children: ReactNode }) {
  return (
    <Button asChild variant="outline" size="sm" className="text-foreground">
      <Link to={to}>{children}</Link>
    </Button>
  );
}

function OpenFileButton() {
  const { t } = useTranslation();
  return (
    <NoticeButton
      onClick={() =>
        openConfigFile().catch((error) => toastShellError(error, t))
      }
    >
      {t("service.openFile")}
    </NoticeButton>
  );
}

function Unreachable({ missing }: { missing: boolean }) {
  const { t } = useTranslation();
  const { installing, error, install } = useInstall();
  return (
    <Notice
      variant={error ? "destructive" : "warning"}
      action={
        missing && (
          <NoticeButton disabled={installing} onClick={() => void install()}>
            {installing && <Loader2 className="animate-spin" aria-hidden />}
            {t(installing ? "service.installing" : "service.install")}
          </NoticeButton>
        )
      }
    >
      {error ?? t("service.offline")}
    </Notice>
  );
}

function RestartNeeded({ service }: { service: Service }) {
  const { t } = useTranslation();
  const [restarting, setRestarting] = useState(false);
  const restart = async () => {
    setRestarting(true);
    try {
      await restartService();
    } catch (error) {
      toastApiError(error, t);
    } finally {
      setRestarting(false);
    }
  };
  const moved =
    service.serving !== null &&
    new URL(service.serving).host !== service.listen;
  return (
    <Notice
      variant="warning"
      action={
        <NoticeButton disabled={restarting} onClick={() => void restart()}>
          {t("service.restart")}
        </NoticeButton>
      }
    >
      {moved
        ? t("service.needsRestart", { address: service.listen })
        : t("service.needsRestartPlain")}
    </Notice>
  );
}

function MissingVariable({
  health,
}: {
  health: Extract<Health, { status: "missing_variable" }>;
}) {
  const { t } = useTranslation();
  const { data: providers } = useProviders();
  const provider = providers?.find((item) => item.id === health.upstream);
  return (
    <Notice
      variant="destructive"
      action={
        provider ? (
          <NoticeLink
            to={`${PROVIDERS}?provider=${encodeURIComponent(provider.id)}`}
          >
            {t("service.showProvider")}
          </NoticeLink>
        ) : (
          <OpenFileButton />
        )
      }
    >
      {t("service.missing", {
        provider: provider?.name ?? health.upstream,
        variable: health.variable,
      })}
    </Notice>
  );
}

/** What is wrong with the service, above every page until it is fixed. */
export function ServiceNotice() {
  const { t } = useTranslation();
  const { pathname } = useLocation();
  const { service: status } = useShell();
  const { data: service } = useService();
  if (status !== "online")
    return <Unreachable missing={status === "missing"} />;
  if (!service) return null;
  const { health, serving } = service;
  switch (health.status) {
    case "running":
      return service.restart_required && <RestartNeeded service={service} />;
    case "needs_upstream":
      // The Providers page says this itself, with the button to add one.
      return (
        pathname !== PROVIDERS && (
          <Notice
            variant="warning"
            action={
              <NoticeLink to={PROVIDERS}>
                {t("providers.addProvider")}
              </NoticeLink>
            }
          >
            {t("service.needsProvider")}
          </Notice>
        )
      );
    case "missing_variable":
      return <MissingVariable health={health} />;
    case "invalid_config":
      return (
        <Notice variant="destructive" action={<OpenFileButton />}>
          <span className="font-medium">{t("service.invalid")}</span>{" "}
          <span className="font-mono text-[13px]">{health.message}</span>{" "}
          {serving && t("service.stillServing")}
        </Notice>
      );
    case "listen_failed":
      return (
        <Notice
          variant="destructive"
          action={
            <NoticeLink to="/dashboard/admin-settings?setting=app_listen">
              {t("service.changeAddress")}
            </NoticeLink>
          }
        >
          {t("service.listen", { address: service.listen })}
          {serving &&
            ` ${t("service.oldAddress", { address: new URL(serving).host })}`}
        </Notice>
      );
  }
}
