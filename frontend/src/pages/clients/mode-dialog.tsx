import { useTranslation } from "react-i18next";
import { EditorDialog } from "@/components/service/editor-dialog";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Skeleton } from "@/components/ui/skeleton";
import {
  setClientMode,
  useClientPreview,
  type Client,
  type ClientMode,
  type ClientOptions,
} from "@/lib/clients";
import { clientErrorMessage, CLIENTS, modeTexts, otherApps } from "./clients";
import { FileChanges } from "./file-changes";

export type ModeRequest = {
  client: Client;
  mode: ClientMode;
  options: ClientOptions;
  /** Starts the client once its settings allow it. */
  thenLaunch?: boolean;
};

/** What the choice means from now on, what to do first, and what else to know. */
function Consequence({ client, mode, thenLaunch }: ModeRequest) {
  const { t } = useTranslation();
  const { name } = client;
  const texts = CLIENTS[client.client];
  const toDefault = mode === "default";
  const apps = otherApps(client, t);
  const noteKeys = toDefault
    ? [
        texts.defaultNoteKey,
        texts.keepsSessions
          ? "clients.sessionsKeepModel"
          : "clients.olderSessions",
      ]
    : [
        mode === "beside" ? texts.besideNoteKey : undefined,
        mode === "export" ? "clients.exportNote" : undefined,
      ];
  const meaningKey = toDefault
    ? texts.defaultKey
    : mode === "launch"
      ? "clients.restoreHint"
      : modeTexts(client, mode).hintKey;
  // What a session has read stays with it after the change is taken out.
  const sessionsKey = toDefault ? texts.sessionsKey : "clients.sessionsStay";
  return (
    <div className="space-y-1.5">
      {thenLaunch && <p>{t("clients.entryFirst", { name })}</p>}
      {meaningKey && <p>{t(meaningKey, { name })}</p>}
      {toDefault && apps && <p>{t("clients.alsoIn", { apps })}</p>}
      {(toDefault || client.active === "default") && (
        <p>{t(sessionsKey, { name })}</p>
      )}
      {noteKeys.map(
        (key) =>
          key && (
            <p key={key} className="text-muted-foreground">
              {t(key)}
            </p>
          ),
      )}
    </div>
  );
}

/** Shows what a choice changes on this computer before anything is written. */
export function ModeDialog({
  open,
  opening,
  request,
  onDone,
  onClose,
}: {
  open: boolean;
  opening: number;
  request: ModeRequest;
  onDone: (request: ModeRequest) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const { client, mode, options, thenLaunch } = request;
  const { name } = client;
  // Going back to launching only takes changes out, so there is nothing new to show.
  const shows = mode !== "launch";
  const preview = useClientPreview(
    open && shows ? { client: client.client, mode, options } : null,
    opening,
  );
  const same = client.active === mode;
  const apply = async () => {
    try {
      await setClientMode(client.client, mode, options, preview.data?.revision);
    } catch (error) {
      // The refusal may come from a file that changed meanwhile.
      if (shows) void preview.mutate();
      throw error;
    }
    onDone(request);
  };

  return (
    <EditorDialog
      open={open}
      className="sm:max-w-2xl"
      title={
        same
          ? t("clients.updateTitle", { name })
          : t(modeTexts(client, mode).titleKey, { name })
      }
      submitLabel={
        thenLaunch
          ? t("clients.entrySubmit")
          : same
            ? undefined
            : t(modeTexts(client, mode).submitKey)
      }
      describeError={(error) => clientErrorMessage(error, client, options, t)}
      ready={!shows || preview.data !== undefined}
      dirty={false}
      onSubmit={apply}
      onClose={onClose}
    >
      <div className="space-y-4 text-sm">
        <Consequence {...request} />
        {shows && (
          <section className="space-y-2">
            <h3 className="font-medium">{t("clients.changes")}</h3>
            {preview.data ? (
              <FileChanges files={preview.data.files} />
            ) : preview.error ? (
              <Alert variant="destructive" className="py-3">
                <AlertDescription>
                  {clientErrorMessage(preview.error, client, options, t)}
                </AlertDescription>
              </Alert>
            ) : (
              <Skeleton className="h-32 w-full" />
            )}
          </section>
        )}
      </div>
    </EditorDialog>
  );
}
