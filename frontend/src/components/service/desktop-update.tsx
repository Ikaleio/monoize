import { Download, ExternalLink, Loader2, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { requestDesktopUpdate, useShell } from "@/lib/shell";

/** The window owns the download even if the menu or page closes. */
export function DesktopUpdate({ settings = false }: { settings?: boolean }) {
  const { t } = useTranslation();
  const { desktopUpdate: state } = useShell();
  const busy = ["checking", "downloading", "installing", "restarting"].includes(
    state.status,
  );
  const offer = state.status === "available" ? state : null;
  const url = offer?.download;
  const Icon = busy
    ? Loader2
    : url
      ? ExternalLink
      : offer
        ? Download
        : RefreshCw;
  if (
    !settings &&
    (state.status === "idle" ||
      state.status === "current" ||
      (state.status === "checking" && state.automatic))
  )
    return null;

  const label = () => {
    switch (state.status) {
      case "available":
        return t(url ? "update.download" : "update.installVersion", {
          version: state.version,
        });
      case "downloading":
        return t("update.downloading", { percent: state.percent });
      case "checking":
      case "installing":
      case "restarting":
        return t(`update.${state.status}`);
      case "failed":
        return t("update.retry");
      default:
        return t("update.check");
    }
  };
  const content = (
    <>
      <Icon className={busy ? "animate-spin" : undefined} aria-hidden="true" />
      <span role="status">{label()}</span>
    </>
  );
  const error =
    state.status === "failed" ? t(`update.errors.${state.reason}`) : null;
  const run = () => requestDesktopUpdate(offer?.version);
  if (settings) {
    return (
      <div className="space-y-2">
        {url ? (
          <Button id="app_update" variant="outline" asChild>
            <a href={url} target="_blank" rel="noreferrer">
              {content}
            </a>
          </Button>
        ) : (
          <Button
            id="app_update"
            type="button"
            variant="outline"
            onClick={run}
            disabled={busy}
          >
            {content}
          </Button>
        )}
        {state.status === "current" && (
          <p role="status" className="text-sm text-muted-foreground">
            {t("update.current")}
          </p>
        )}
        {error && (
          <p role="alert" className="text-sm text-destructive">
            {error}
          </p>
        )}
      </div>
    );
  }
  if (url) {
    return (
      <DropdownMenuItem asChild>
        <a href={url} target="_blank" rel="noreferrer">
          {content}
        </a>
      </DropdownMenuItem>
    );
  }
  return (
    <>
      {error && (
        <p role="alert" className="px-2 py-1 text-xs text-destructive">
          {error}
        </p>
      )}
      <DropdownMenuItem
        disabled={busy}
        onSelect={(event) => {
          event.preventDefault();
          run();
        }}
      >
        {content}
      </DropdownMenuItem>
    </>
  );
}
