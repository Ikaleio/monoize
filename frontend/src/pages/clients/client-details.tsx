import type { ReactNode } from "react";
import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { CopyButton } from "@/components/ui/copy-button";
import { SegmentedControl } from "@/components/ui/segmented-control";
import type {
  Client,
  ClientApp,
  ClientMode,
  ClientOption,
} from "@/lib/clients";
import { formatDateTime } from "@/lib/format-time";
import { shortPath } from "@/lib/service";
import { useApiKeys } from "@/lib/swr";
import {
  appName,
  CLIENTS,
  isCliOnly,
  isInstalled,
  isExport,
  launchableApps,
  mainApp,
  modeTexts,
  otherApps,
} from "./clients";
import { ClientOptionFields } from "./client-options";
import { FileChanges } from "./file-changes";
import { LaunchButton, type ClientWork } from "./launch-button";

const ORDER: ClientMode[] = ["launch", "beside", "default"];

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="space-y-2">
      <h3 className="text-sm font-medium">{title}</h3>
      {children}
    </section>
  );
}

/** When the client uses the gateway. Each choice includes the ones before it. */
function ModeChoice({
  client,
  onChoose,
}: {
  client: Client;
  onChoose: (mode: ClientMode) => void;
}) {
  const { t } = useTranslation();
  const { name, modes } = client;
  const { defaultKey } = CLIENTS[client.client];
  const mode = client.active ?? (modes.includes("launch") ? "launch" : null);
  const apps = mode === "default" && otherApps(client, t);
  let hintKey: string | null = "clients.entryFirst";
  if (mode === "launch" && !mainApp(client)) hintKey = "clients.cliMissing";
  else if (mode) hintKey = modeTexts(client, mode).hintKey ?? defaultKey;
  return (
    <Section title={t("clients.when", { name })}>
      {modes.length > 1 && (
        <SegmentedControl
          ariaLabel={t("clients.when", { name })}
          options={ORDER.filter((item) => modes.includes(item))}
          value={mode}
          onChange={(next) => next !== mode && onChoose(next)}
          label={(item) => t(modeTexts(client, item).labelKey)}
        />
      )}
      <div className="max-w-3xl space-y-1 text-sm text-muted-foreground">
        {hintKey && <p>{t(hintKey, { name })}</p>}
        {apps && <p>{t("clients.alsoIn", { apps })}</p>}
        {isCliOnly(client) && mainApp(client) && (
          <p>{t("clients.cliOnly", { name })}</p>
        )}
      </div>
    </Section>
  );
}

/** The apps beside the command line tool, each with its own start. */
function AppLaunches({
  client,
  busy,
  blocked,
  onLaunch,
}: {
  client: Client;
  busy: ClientWork | null;
  blocked: ReactNode;
  onLaunch: (app: ClientApp) => void;
}) {
  const { t } = useTranslation();
  const apps = launchableApps(client);
  if (apps.length === 0) return null;
  return (
    <Section title={t("clients.apps")}>
      <p className="max-w-3xl text-sm text-muted-foreground">
        {t("clients.appsHint")}
      </p>
      <ul className="max-w-md divide-y rounded-md border bg-card">
        {apps.map((app) => (
          <li key={app.name} className="flex items-center gap-3 px-3 py-2">
            <span className="min-w-0 flex-1 truncate text-sm">
              {appName(client, app, t)}{" "}
              <span className="text-xs text-muted-foreground">
                {app.version}
              </span>
            </span>
            <LaunchButton
              name={`${client.name}: ${appName(client, app, t)}`}
              pending={busy === app.kind}
              disabled={busy !== null}
              blocked={blocked}
              onClick={() => onLaunch(app)}
            />
          </li>
        ))}
      </ul>
    </Section>
  );
}

/** How the user takes the file into the client. The menu names are those of the client. */
function ImportSteps({ client, path }: { client: Client; path: string }) {
  const { t } = useTranslation();
  const { name } = client;
  return (
    <Section title={t("clients.importTitle", { name })}>
      <ol className="max-w-3xl list-decimal space-y-1.5 pl-5 text-sm marker:text-muted-foreground">
        <li>{t("clients.importDeveloper")}</li>
        <li>{t("clients.importOpen")}</li>
        <li>
          {t("clients.importChoose")}
          <span className="mt-1 flex items-center gap-1">
            <code className="min-w-0 rounded bg-muted px-1.5 py-0.5 font-mono text-xs [overflow-wrap:anywhere]">
              {shortPath(path)}
            </code>
            <CopyButton value={path} label={t("clients.copyPath")} />
          </span>
        </li>
        <li>{t("clients.importApply")}</li>
      </ol>
    </Section>
  );
}

/** The client's own key, by the name it has on the API Keys page, and whether it is being used. */
function ClientKey({ client }: { client: Client }) {
  const { t } = useTranslation();
  const { data: keys } = useApiKeys();
  const key = keys?.find(({ id }) => id === client.key_id);
  if (!key) return null;
  return (
    <p className="text-sm text-muted-foreground">
      {t("clients.key")}{" "}
      <Link
        to="/dashboard/tokens"
        state={{ search: key.name }}
        className="font-typed text-primary underline-offset-4 hover:underline"
      >
        {key.name || t("apiKeys.unnamed")}
      </Link>
      {" · "}
      {client.last_used_at
        ? t("clients.lastUsed", { time: formatDateTime(client.last_used_at) })
        : t("clients.unused")}
    </p>
  );
}

export function ClientDetails({
  client,
  busy,
  blocked,
  checked,
  onLaunch,
  onOption,
  onMode,
  onUndo,
}: {
  client: Client;
  busy: ClientWork | null;
  /** Why nothing can be launched now. */
  blocked: ReactNode;
  checked: boolean;
  onLaunch: (app: ClientApp) => void;
  onOption: (option: ClientOption, value: string | null) => void;
  onMode: (mode: ClientMode) => void;
  onUndo: () => void;
}) {
  const { t } = useTranslation();
  const { name, active, files, export_path } = client;
  const { undoNoteKey } = CLIENTS[client.client];
  return (
    <div className="space-y-5 border-t bg-muted/20 px-4 py-4 md:pl-[3.25rem]">
      {isExport(client) && !active && (
        <p className="max-w-3xl text-sm text-muted-foreground">
          {t("clients.exportHint", { name })}
        </p>
      )}
      {export_path && <ImportSteps client={client} path={export_path} />}
      {isInstalled(client) && !isExport(client) && (
        <>
          <ClientOptionFields
            client={client}
            busy={busy}
            checked={checked}
            onChange={onOption}
          />
          <ModeChoice client={client} onChoose={onMode} />
          <AppLaunches
            client={client}
            busy={busy}
            blocked={blocked}
            onLaunch={onLaunch}
          />
        </>
      )}
      {files.length > 0 && (
        <Section title={t("clients.files")}>
          <FileChanges files={files} client={client.client} />
        </Section>
      )}
      {active && (
        <div className="flex flex-wrap items-end justify-between gap-x-6 gap-y-3">
          <div className="min-w-0 flex-1 basis-80 space-y-1">
            <ClientKey client={client} />
            <p className="text-sm text-muted-foreground">
              {t("clients.undoHint", { name })}
            </p>
            {undoNoteKey && (
              <p className="text-sm text-muted-foreground">{t(undoNoteKey)}</p>
            )}
          </div>
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={busy !== null}
            aria-label={t("clients.undoItem", { name })}
            onClick={onUndo}
          >
            {busy === "undo" && (
              <Loader2 className="animate-spin" aria-hidden />
            )}
            {t("clients.undo")}
          </Button>
        </div>
      )}
    </div>
  );
}
