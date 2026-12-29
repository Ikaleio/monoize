import { useState } from "react";
import type { TFunction } from "i18next";
import { useTranslation } from "react-i18next";
import { ModelBadge } from "@/components/ModelBadge";
import { ModelIcon } from "@/components/ModelIcon";
import { toastShellError } from "@/components/service/shell-error";
import { Button } from "@/components/ui/button";
import { DataTableShell } from "@/components/ui/data-table-shell";
import { HeaderCell, TableHeader, TableRow } from "@/components/ui/grid-table";
import { PageWrapper } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import { StatusBadge } from "@/components/ui/status";
import { useKeptDialog } from "@/hooks/use-kept-dialog";
import { toastApiError } from "@/lib/api-error";
import {
  connectClient,
  disconnectClient,
  shortPath,
  useClients,
  useService,
  type Client,
} from "@/lib/service";
import { openConfigFile } from "@/lib/shell";
import { CLIENTS } from "./clients/clients";
import { ConnectDialog } from "./clients/connect-dialog";

const COLUMNS = "minmax(7.25rem,0.7fr) minmax(0,1fr) 6.75rem 13.5rem";

function ClientStatus({ client }: { client: Client }) {
  const { t } = useTranslation();
  switch (client.connection.status) {
    case "connected":
      return (
        <StatusBadge variant="success">{t("clients.connected")}</StatusBadge>
      );
    case "changed":
      return (
        <StatusBadge variant="warning">{t("clients.changed")}</StatusBadge>
      );
    case "unreadable":
      return (
        <StatusBadge variant="destructive">
          {t("clients.unreadable")}
        </StatusBadge>
      );
    case "disconnected":
      return (
        <span className="text-xs text-muted-foreground">
          {t(client.installed ? "clients.disconnected" : "clients.notFound")}
        </span>
      );
  }
}

function ClientModels({ client: { connection } }: { client: Client }) {
  const { t } = useTranslation();
  if (connection.status !== "connected") return null;
  return (
    <>
      <ModelBadge
        model={connection.model}
        className="h-6 border-0 px-0 hover:bg-transparent"
      />
      {connection.small_model && (
        <p
          title={connection.small_model}
          className="truncate text-xs text-muted-foreground"
        >
          {t("clients.background")}{" "}
          <span className="font-mono">{connection.small_model}</span>
        </p>
      )}
    </>
  );
}

/** The sentence under a client whose file needs the user's attention. */
function clientProblem({ connection, config_path }: Client, t: TFunction) {
  if (connection.status === "changed") {
    return <p className="text-muted-foreground">{t("clients.changedHint")}</p>;
  }
  if (connection.status === "unreadable") {
    return (
      <p className="text-error-foreground [overflow-wrap:anywhere]">
        {t("clients.unreadableHint", { path: shortPath(config_path) })}{" "}
        <span className="font-mono">{connection.message}</span>
      </p>
    );
  }
}

function ClientRow({
  client,
  busy,
  canConnect,
  onConnect,
  onDisconnect,
}: {
  client: Client;
  busy: boolean;
  /** False until the models to choose from are known. */
  canConnect: boolean;
  onConnect: () => void;
  onDisconnect: () => void;
}) {
  const { t } = useTranslation();
  const { name, model } = CLIENTS[client.client];
  const { status } = client.connection;
  return (
    <TableRow columns={COLUMNS} detail={clientProblem(client, t)}>
      <div role="cell" className="flex min-w-0 items-center gap-2.5">
        <ModelIcon model={model} className="size-5 shrink-0" />
        <span className="truncate text-sm font-semibold tracking-tight">
          {name}
        </span>
      </div>
      <div role="cell" className="min-w-0">
        <ClientModels client={client} />
      </div>
      <div role="cell" className="flex">
        <ClientStatus client={client} />
      </div>
      <div role="cell" className="flex items-center justify-end gap-2">
        {(status === "connected" || status === "changed") && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            disabled={busy}
            onClick={onDisconnect}
          >
            {t("clients.disconnect")}
          </Button>
        )}
        {(status === "connected" || status === "disconnected") && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={busy || !canConnect}
            onClick={onConnect}
          >
            {t(
              status === "connected"
                ? "clients.changeModel"
                : "clients.connect",
            )}
          </Button>
        )}
        {status === "unreadable" && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            onClick={() =>
              openConfigFile(client.client).catch((reason) =>
                toastShellError(reason, t),
              )
            }
          >
            {t("clients.openFile")}
          </Button>
        )}
      </div>
    </TableRow>
  );
}

export function ClientsPage() {
  const { t } = useTranslation();
  const { data: clients, error, mutate } = useClients();
  const { data: service } = useService();
  const [busy, setBusy] = useState(false);
  const dialog = useKeptDialog<Client | null>(null);
  const chosen = dialog.item;

  if (!clients) {
    return error ? (
      <PageWrapper className="space-y-6">
        <PageHeader title={t("nav.clients")} />
        <QueryError onRetry={mutate} />
      </PageWrapper>
    ) : (
      <TablePageSkeleton rows={2} columns={4} showToolbar={false} />
    );
  }

  const disconnect = async (client: Client) => {
    setBusy(true);
    try {
      await disconnectClient(client.client);
    } catch (reason) {
      toastApiError(reason, t);
    } finally {
      setBusy(false);
    }
  };

  return (
    <PageWrapper className="flex min-w-0 flex-col gap-4 md:gap-6">
      <PageHeader title={t("nav.clients")} />
      {error && <QueryError stale onRetry={mutate} />}
      <DataTableShell role="table" aria-label={t("nav.clients")}>
        <TableHeader columns={COLUMNS}>
          <HeaderCell>{t("clients.name")}</HeaderCell>
          <HeaderCell>{t("clients.model")}</HeaderCell>
          <HeaderCell>{t("common.status")}</HeaderCell>
          <HeaderCell align="end">{t("common.actions")}</HeaderCell>
        </TableHeader>
        {clients.map((client) => (
          <ClientRow
            key={client.client}
            client={client}
            busy={busy}
            canConnect={service !== undefined}
            onConnect={() => dialog.show(client)}
            onDisconnect={() => void disconnect(client)}
          />
        ))}
      </DataTableShell>
      {chosen && service && (
        <ConnectDialog
          key={dialog.key}
          open={dialog.open}
          client={chosen}
          models={service.models}
          onConnect={(model, small) =>
            connectClient(chosen.client, model, small)
          }
          onClose={dialog.close}
        />
      )}
    </PageWrapper>
  );
}
