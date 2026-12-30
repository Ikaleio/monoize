import { useState } from "react";
import type { TFunction } from "i18next";
import { Loader2, SquareTerminal } from "lucide-react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { useServiceState } from "@/components/service/service-state";
import { toastShellError } from "@/components/service/shell-error";
import { Button } from "@/components/ui/button";
import { ConfirmDeleteDialog } from "@/components/ui/confirm-delete-dialog";
import { DataTableShell } from "@/components/ui/data-table-shell";
import { EmptyState } from "@/components/ui/empty-state";
import { HeaderCell, TableHeader } from "@/components/ui/grid-table";
import { PageWrapper } from "@/components/ui/motion";
import { PageHeader } from "@/components/ui/page-header";
import { TablePageSkeleton } from "@/components/ui/page-skeleton";
import { QueryError } from "@/components/ui/query-error";
import { TooltipProvider } from "@/components/ui/tooltip";
import { useKeptDialog } from "@/hooks/use-kept-dialog";
import { toastApiError } from "@/lib/api-error";
import {
  setClientMode,
  undoClients,
  useClients,
  type Client,
  type ClientApp,
  type ClientKind,
  type ClientMode,
  type ClientOption,
  type ClientOptions,
} from "@/lib/clients";
import { useService } from "@/lib/service";
import { launchApp, launchClient } from "@/lib/shell";
import { ClientIcon, ClientRow, COLUMNS } from "./clients/client-row";
import type { ClientWork } from "./clients/launch-button";
import {
  canStart,
  choiceOf,
  CLIENTS,
  clientErrorMessage,
  isBesideOnly,
  isIncomplete,
  isInstalled,
  optionFieldId,
  optionsOf,
  withDraft,
} from "./clients/clients";
import { ModeDialog, type ModeRequest } from "./clients/mode-dialog";

async function undo(t: TFunction, client?: ClientKind) {
  try {
    const { errors, kept_keys } = await undoClients(client);
    if (errors.length) {
      // The files that need a hand are named here and nowhere else.
      toast.error(t("clients.undoFailed"), {
        description: errors.join("\n"),
        descriptionClassName: "whitespace-pre-line [overflow-wrap:anywhere]",
        duration: Infinity,
      });
    } else {
      toast.success(t("clients.undone"), {
        description: kept_keys.length
          ? t("clients.keptKey", { count: kept_keys.length })
          : undefined,
      });
    }
  } catch (error) {
    toastApiError(error, t, t("clients.undoFailed"));
  }
}

/** What the rows show besides the stored state. */
function useRowState() {
  /** Choices that are not written yet. */
  const [drafts, setDrafts] = useState<
    Partial<Record<ClientKind, ClientOptions>>
  >({});
  const [busy, setBusy] = useState<{
    client: ClientKind;
    work: ClientWork;
  } | null>(null);
  const [checked, setChecked] = useState<ClientKind | null>(null);
  const [expanded, setExpanded] = useState<ReadonlySet<ClientKind>>(new Set());
  return {
    drafts,
    busy,
    checked,
    expanded,
    setDraft: (client: ClientKind, draft?: ClientOptions) =>
      setDrafts((current) => ({ ...current, [client]: draft })),
    check: setChecked,
    expand: (client: ClientKind) =>
      setExpanded((current) => new Set(current).add(client)),
    toggle: (client: ClientKind) =>
      setExpanded((current) => {
        const next = new Set(current);
        if (!next.delete(client)) next.add(client);
        return next;
      }),
    during: async (
      client: ClientKind,
      work: ClientWork,
      run: () => Promise<unknown>,
    ) => {
      setBusy({ client, work });
      try {
        await run();
      } finally {
        setBusy(null);
      }
    },
  };
}

function useClientActions() {
  const { t } = useTranslation();
  const dialog = useKeptDialog<ModeRequest | null>(null);
  const rows = useRowState();
  const { setDraft, during } = rows;

  /** Leads to the choice that is still missing. False when there is none. */
  const askForMissing = (client: Client) => {
    if (!isIncomplete(client)) return false;
    rows.check(client.client);
    rows.expand(client.client);
    const option = client.options.find((item) => item.required && !item.value)!;
    requestAnimationFrame(() =>
      document.getElementById(optionFieldId(client, option))?.focus(),
    );
    return true;
  };

  const choose = (client: Client, mode: ClientMode, thenLaunch = false) => {
    if (askForMissing(client)) return;
    dialog.show({
      client,
      mode,
      options: optionsOf(
        // Only what can be started is left when nothing is added to the client any more.
        mode === "launch"
          ? client.options.filter((option) => !choiceOf(option)?.besideOnly)
          : client.options,
      ),
      thenLaunch,
    });
  };

  const launch = (client: Client, { kind }: Pick<ClientApp, "kind">) => {
    if (askForMissing(client)) return;
    if (!canStart(client)) return choose(client, "beside", true);
    void during(client.client, kind, () =>
      (kind === "cli"
        ? launchClient(client.client)
        : launchApp(client.client, kind)
      ).catch((error) => toastShellError(error, t)),
    );
  };

  const change = (
    client: Client,
    option: ClientOption,
    value: string | null,
  ) => {
    const next = client.options.map((item) =>
      item.id === option.id
        ? {
            ...item,
            value,
            // A new choice takes the role back from the API Keys page.
            changed_by_user: item.changed_by_user && value === null,
          }
        : item,
    );
    const options = optionsOf(next);
    setDraft(client.client, options);
    const mode =
      client.active ?? (client.modes.includes("launch") ? "launch" : null);
    // Without an entry there is no place to keep a choice, so it waits for the entry.
    if (!mode || isIncomplete({ ...client, options: next })) return;
    if (mode === "launch" && isBesideOnly({ ...client, options: next }))
      return dialog.show({ client, mode: "beside", options });
    // The plain command would change with it, and so would running sessions of some clients.
    if (mode === "default") return dialog.show({ client, mode, options });
    void during(client.client, option.id, async () => {
      try {
        await setClientMode(client.client, mode, options);
      } catch (error) {
        toast.error(clientErrorMessage(error, client, options, t));
      } finally {
        setDraft(client.client);
      }
    });
  };

  const finish = ({ client, mode, thenLaunch }: ModeRequest) => {
    setDraft(client.client);
    if (thenLaunch) launch({ ...client, active: "beside" }, { kind: "cli" });
    // The steps that follow are in the details.
    if (mode === "export") rows.expand(client.client);
  };
  const close = () => {
    // A choice that is written only with a confirmation is dropped without one.
    const client = dialog.item?.client;
    if (
      client?.active === "default" ||
      (client && rows.drafts[client.client]?.profile)
    )
      setDraft(client.client);
    dialog.close();
  };

  return {
    ...rows,
    dialog: { ...dialog, close },
    choose,
    launch,
    change,
    finish,
    undo: (client: ClientKind) =>
      during(client, "undo", async () => {
        await undo(t, client);
        setDraft(client);
      }),
  };
}

function UndoAll({ clients }: { clients: Client[] }) {
  const { t } = useTranslation();
  const noteKeys = clients.flatMap(
    ({ client }) => CLIENTS[client].undoNoteKey ?? [],
  );
  const [open, setOpen] = useState(false);
  const [undoing, setUndoing] = useState(false);
  return (
    <>
      <Button type="button" variant="outline" onClick={() => setOpen(true)}>
        {t("clients.undoAll")}
      </Button>
      <ConfirmDeleteDialog
        open={open}
        onOpenChange={setOpen}
        title={t("clients.undoAllTitle")}
        description={[
          t("clients.undoAllHint", {
            names: clients.map(({ name }) => name).join(t("clients.separator")),
          }),
          ...noteKeys.map((key) => t(key)),
        ].join(" ")}
        confirmLabel={
          <>
            {undoing && <Loader2 className="animate-spin" aria-hidden />}
            {t("clients.undoAll")}
          </>
        }
        onConfirm={async () => {
          setUndoing(true);
          await undo(t);
          setUndoing(false);
        }}
      />
    </>
  );
}

/** What else this page is for, without asking for attention. */
function OtherClients({ clients }: { clients: Client[] }) {
  const { t } = useTranslation();
  return (
    <section className="flex flex-wrap items-center gap-x-5 gap-y-2 px-4 text-sm text-muted-foreground">
      <h2>{t("clients.notInstalled")}</h2>
      <ul className="flex flex-wrap items-center gap-x-5 gap-y-2">
        {clients.map(({ client, name }) => (
          <li key={client} className="flex items-center gap-1.5">
            <ClientIcon client={client} className="size-4" />
            {name}
          </li>
        ))}
      </ul>
    </section>
  );
}

export function ClientsPage() {
  const { t } = useTranslation();
  const { data: clients, error, mutate } = useClients();
  const { data: service } = useService();
  const state = useServiceState();
  const actions = useClientActions();
  const { dialog } = actions;

  if (!clients) {
    return error ? (
      <PageWrapper className="space-y-6">
        <PageHeader title={t("nav.clients")} />
        <QueryError onRetry={mutate} />
      </PageWrapper>
    ) : (
      <TablePageSkeleton rows={4} columns={4} showToolbar={false} />
    );
  }

  const inUse = clients.filter(({ active }) => active !== null);
  // One that is gone still has something to undo.
  const isListed = (client: Client) =>
    isInstalled(client) || client.active !== null;
  const listed = clients.filter(isListed);
  const others = clients.filter((client) => !isListed(client));
  const canLaunch = Boolean(service?.serving && service.models.length);
  const blocked = canLaunch
    ? null
    : state?.variant === "success"
      ? t("clients.noModels")
      : (state?.reason ?? t("service.connecting"));

  return (
    <TooltipProvider delayDuration={300}>
      <PageWrapper className="flex min-w-0 flex-col gap-4 md:gap-6">
        <PageHeader
          title={t("nav.clients")}
          description={t("clients.description")}
          actions={inUse.length > 0 && <UndoAll clients={inUse} />}
        />
        {error && <QueryError stale onRetry={mutate} />}
        {listed.length > 0 ? (
          <DataTableShell role="table" aria-label={t("nav.clients")}>
            <TableHeader columns={COLUMNS}>
              <HeaderCell>{t("clients.name")}</HeaderCell>
              <HeaderCell>{t("clients.model")}</HeaderCell>
              <HeaderCell>{t("common.status")}</HeaderCell>
              <HeaderCell align="end">{t("common.actions")}</HeaderCell>
            </TableHeader>
            {listed.map((stored) => {
              const client = withDraft(stored, actions.drafts[stored.client]);
              return (
                <ClientRow
                  key={client.client}
                  client={client}
                  expanded={actions.expanded.has(client.client)}
                  busy={
                    actions.busy?.client === client.client
                      ? actions.busy.work
                      : null
                  }
                  blocked={blocked}
                  checked={actions.checked === client.client}
                  onToggle={() => actions.toggle(client.client)}
                  onLaunch={(app) => actions.launch(client, app)}
                  onOption={(option, value) =>
                    actions.change(client, option, value)
                  }
                  onMode={(mode) => actions.choose(client, mode)}
                  onUndo={() => void actions.undo(client.client)}
                />
              );
            })}
          </DataTableShell>
        ) : (
          <EmptyState
            icon={<SquareTerminal className="size-7" aria-hidden="true" />}
            title={t("clients.none")}
          />
        )}
        {others.length > 0 && <OtherClients clients={others} />}
        {dialog.item && (
          <ModeDialog
            key={dialog.key}
            open={dialog.open}
            opening={dialog.key}
            request={dialog.item}
            onDone={actions.finish}
            onClose={dialog.close}
          />
        )}
      </PageWrapper>
    </TooltipProvider>
  );
}
