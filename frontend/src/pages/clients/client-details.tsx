import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { SegmentedControl } from "@/components/ui/segmented-control";
import type { Client, ClientMode, ClientOption } from "@/lib/clients";
import { formatDateTime } from "@/lib/format-time";
import { useApiKeys } from "@/lib/swr";
import {
  alsoKey,
  CLIENTS,
  isCliOnly,
  isInstalled,
  isLaunchable,
  modeTexts,
} from "./clients";
import { ClientOptionFields } from "./client-options";
import { FileChanges } from "./file-changes";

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
  const also = mode === "default" ? alsoKey(client) : null;
  let hintKey: string | null = "clients.entryFirst";
  if (mode === "launch" && !isLaunchable(client))
    hintKey = "clients.cliMissing";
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
        {also && <p>{t(also.textKey, { name })}</p>}
        {isCliOnly(client) && isLaunchable(client) && (
          <p>{t("clients.cliOnly", { name })}</p>
        )}
      </div>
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
  checked,
  onOption,
  onMode,
  onUndo,
}: {
  client: Client;
  busy: boolean;
  checked: boolean;
  onOption: (option: ClientOption, value: string | null) => void;
  onMode: (mode: ClientMode) => void;
  onUndo: () => void;
}) {
  const { t } = useTranslation();
  const { name, active, files } = client;
  const { undoNoteKey } = CLIENTS[client.client];
  return (
    <div className="space-y-5 border-t bg-muted/20 px-4 py-4 md:pl-[3.25rem]">
      {isInstalled(client) && (
        <>
          <ClientOptionFields
            client={client}
            disabled={busy}
            checked={checked}
            onChange={onOption}
          />
          <ModeChoice client={client} onChoose={onMode} />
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
            disabled={busy}
            aria-label={t("clients.undoItem", { name })}
            onClick={onUndo}
          >
            {t("clients.undo")}
          </Button>
        </div>
      )}
    </div>
  );
}
