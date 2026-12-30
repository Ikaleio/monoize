import { useId, type ReactNode } from "react";
import { AnimatePresence } from "framer-motion";
import { Check, ChevronRight, Copy } from "lucide-react";
import { useTranslation } from "react-i18next";
import { ModelBadge } from "@/components/ModelBadge";
import { ModelIcon } from "@/components/ModelIcon";
import { Button } from "@/components/ui/button";
import { TableRow } from "@/components/ui/grid-table";
import { motion } from "@/components/ui/motion";
import { RowAction } from "@/components/ui/row-action";
import { StatusBadge } from "@/components/ui/status";
import { useCopyToClipboard } from "@/hooks/use-copy-to-clipboard";
import {
  useClientCommand,
  type Client,
  type ClientApp,
  type ClientKind,
  type ClientMode,
  type ClientOption,
} from "@/lib/clients";
import { shortPath } from "@/lib/service";
import { cn } from "@/lib/utils";
import { ClientDetails } from "./client-details";
import {
  appName,
  canStart,
  CLIENTS,
  isIncomplete,
  isExport,
  isInstalled,
  lacksKey,
  mainApp,
  needsTask,
} from "./clients";

import { LaunchButton, type ClientWork } from "./launch-button";

export const COLUMNS =
  "minmax(10rem,1.4fr) minmax(0,1fr) minmax(7.5rem,0.6fr) 9.5rem";

export function ClientIcon({
  client,
  className,
}: {
  client: ClientKind;
  className?: string;
}) {
  const { icon } = CLIENTS[client];
  const classes = cn("size-5 shrink-0", className);
  return typeof icon === "string" ? (
    <ModelIcon model={icon} className={classes} />
  ) : (
    <svg
      viewBox={icon.viewBox}
      fill="currentColor"
      fillRule="evenodd"
      className={classes}
      aria-hidden="true"
    >
      <path d={icon.path} />
    </svg>
  );
}

/** Only what deserves a look: a problem first, then that the plain command goes through here. */
function ClientStatusCell({ client }: { client: Client }) {
  const { t } = useTranslation();
  if (client.status === "unreadable") {
    return (
      <StatusBadge variant="destructive">{t("clients.unreadable")}</StatusBadge>
    );
  }
  if (lacksKey(client)) {
    return (
      <StatusBadge variant="warning">{t("clients.keyMissing")}</StatusBadge>
    );
  }
  if (client.status === "changed") {
    return <StatusBadge variant="warning">{t("clients.changed")}</StatusBadge>;
  }
  if (client.active === "default") {
    return <StatusBadge variant="info">{t("clients.isDefault")}</StatusBadge>;
  }
  const quietKey =
    client.active === "beside"
      ? (CLIENTS[client.client].beside?.statusKey ?? "clients.isListed")
      : client.active === "export" && "clients.isExported";
  return quietKey ? (
    <span className="text-xs text-muted-foreground">{t(quietKey)}</span>
  ) : null;
}

function ClientProblem({
  client,
  onRenewKey,
}: {
  client: Client;
  onRenewKey: () => void;
}) {
  const { t } = useTranslation();
  const { name } = client;
  if (client.status === "unreadable") {
    const file = client.files.find(({ status }) => status === "unreadable");
    return (
      <p className="text-error-foreground [overflow-wrap:anywhere]">
        {t("clients.unreadableHint", { path: file && shortPath(file.path) })}
      </p>
    );
  }
  if (lacksKey(client)) {
    return (
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <p>{t("clients.keyMissingHint", { name })}</p>
        <Button type="button" variant="outline" size="sm" onClick={onRenewKey}>
          {t("clients.renewKey")}
        </Button>
      </div>
    );
  }
  return client.status === "changed" ? (
    <p className="text-muted-foreground">{t("clients.changedHint")}</p>
  ) : null;
}

function CopyCommand({ client }: { client: Client }) {
  const { t } = useTranslation();
  const { data: command } = useClientCommand(client.client);
  const { copied, copy } = useCopyToClipboard();
  let reason: string | undefined;
  if (isIncomplete(client)) reason = t("clients.modelFirst");
  else if (!canStart(client))
    reason = t("clients.entryFirst", { name: client.name });
  return (
    <RowAction
      label={t("clients.copyCommand", { name: client.name })}
      disabled={command === undefined || reason !== undefined}
      disabledReason={reason}
      onClick={() => command !== undefined && void copy(command)}
    >
      {copied ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
    </RowAction>
  );
}

function ClientName({
  client,
  expanded,
  panelId,
  onToggle,
}: {
  client: Client;
  expanded: boolean;
  panelId: string;
  onToggle: () => void;
}) {
  const { t } = useTranslation();
  // A lone command line tool is what one expects, so its version says enough.
  const apps = client.apps
    .filter(({ installed }) => installed)
    .map((app) => {
      if (app.kind === "cli") return app.version ?? t("clients.appCli");
      // An app that is the whole client is named above already.
      return client.apps.length === 1 ? app.version : appName(client, app, t);
    })
    .filter(Boolean)
    .join(" · ");
  return (
    <div role="cell" className="flex min-w-0 items-center gap-2.5">
      {/* The button covers the row, so that a click anywhere but on an action opens it. */}
      <button
        type="button"
        aria-label={client.name}
        aria-expanded={expanded}
        aria-controls={expanded ? panelId : undefined}
        onClick={onToggle}
        className="shrink-0 text-muted-foreground after:absolute after:inset-0 hover:text-foreground focus-visible:outline-none focus-visible:after:ring-2 focus-visible:after:ring-inset focus-visible:after:ring-ring"
      >
        <motion.span
          animate={{ rotate: expanded ? 90 : 0 }}
          transition={{ duration: 0.15 }}
          className="block"
        >
          <ChevronRight className="size-4" aria-hidden="true" />
        </motion.span>
      </button>
      <ClientIcon client={client.client} />
      <div className="min-w-0">
        <p className="truncate text-sm font-semibold tracking-tight">
          {client.name}
        </p>
        <p title={apps} className="truncate text-xs text-muted-foreground">
          {isInstalled(client) ? apps : t("clients.notInstalled")}
        </p>
      </div>
    </div>
  );
}

export type ClientRowProps = {
  client: Client;
  expanded: boolean;
  /** A write is on its way, or the folder chooser of this client is open. */
  busy: ClientWork | null;
  /** Why nothing can be launched, while the gateway has no address or no model to offer. */
  blocked: ReactNode;
  checked: boolean;
  onToggle: () => void;
  onLaunch: (app: ClientApp) => void;
  onOption: (option: ClientOption, value: string | null) => void;
  onMode: (mode: ClientMode) => void;
  onUndo: () => void;
};

export function ClientRow(props: ClientRowProps) {
  const { client, expanded, busy } = props;
  const { t } = useTranslation();
  const panelId = useId();
  const model = client.options.find(({ id }) => id === "model");
  const app = mainApp(client);
  const broken = client.status !== "current" || lacksKey(client);
  return (
    <div className="border-b last:border-b-0">
      <TableRow
        columns={COLUMNS}
        className="relative cursor-pointer border-b-0"
        detail={
          broken && (
            <div className="relative w-fit md:pl-9">
              <ClientProblem
                client={client}
                onRenewKey={() => client.active && props.onMode(client.active)}
              />
            </div>
          )
        }
      >
        <ClientName
          client={client}
          expanded={expanded}
          panelId={panelId}
          onToggle={props.onToggle}
        />
        <div role="cell" className="min-w-0">
          {model?.value ? (
            <ModelBadge
              model={model.value}
              className="h-6 border-0 px-0 hover:bg-transparent"
            />
          ) : (
            <span className="text-xs text-muted-foreground">
              {model?.required
                ? t("clients.noModel")
                : t("clients.ownChoice", { name: client.name })}
            </span>
          )}
        </div>
        <div role="cell" className="flex">
          <ClientStatusCell client={client} />
        </div>
        <div
          role="cell"
          className="relative flex items-center justify-end gap-1 justify-self-end"
        >
          {app?.kind === "cli" && <CopyCommand client={client} />}
          {app && !needsTask(client) && (
            <LaunchButton
              name={client.name}
              pending={busy === app.kind}
              disabled={busy !== null}
              blocked={props.blocked}
              onClick={() => props.onLaunch(app)}
            />
          )}
          {isExport(client) && isInstalled(client) && !client.active && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              aria-label={t("clients.exportTitle", { name: client.name })}
              disabled={busy !== null || Boolean(props.blocked)}
              onClick={() => props.onMode("export")}
            >
              {t("clients.setUp")}
            </Button>
          )}
        </div>
      </TableRow>
      <AnimatePresence initial={false}>
        {expanded && (
          <motion.div
            id={panelId}
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: "auto", opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={{ duration: 0.18, ease: "easeInOut" }}
            style={{ overflow: "hidden" }}
          >
            <ClientDetails
              client={client}
              busy={busy}
              blocked={props.blocked}
              checked={props.checked}
              onLaunch={props.onLaunch}
              onOption={props.onOption}
              onMode={props.onMode}
              onUndo={props.onUndo}
            />
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
