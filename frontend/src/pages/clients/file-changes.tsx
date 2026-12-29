import { useTranslation } from "react-i18next";
import { toastShellError } from "@/components/service/shell-error";
import { Button } from "@/components/ui/button";
import { StatusBadge } from "@/components/ui/status";
import type { ClientFile, ClientKind } from "@/lib/clients";
import { shortPath } from "@/lib/service";
import { openConfigFile } from "@/lib/shell";
import { cn } from "@/lib/utils";

function FileStatus({ status }: { status: ClientFile["status"] }) {
  const { t } = useTranslation();
  if (status === "current") return null;
  return status === "changed" ? (
    <StatusBadge variant="warning">{t("clients.changed")}</StatusBadge>
  ) : (
    <StatusBadge variant="destructive">{t("clients.unreadable")}</StatusBadge>
  );
}

const lineColor = (line: string) =>
  cn(
    line.startsWith("+") && "text-success-foreground",
    line.startsWith("-") && "text-error-foreground",
  );

/** Files with what is written to each. With `client` they exist, and can be opened. */
export function FileChanges({
  files,
  client,
}: {
  files: ClientFile[];
  client?: ClientKind;
}) {
  const { t } = useTranslation();
  return (
    <ul className="space-y-2">
      {files.map(({ path, change, status, message }) => (
        <li key={path} className="overflow-hidden rounded-md border bg-card">
          <div className="flex min-h-9 items-center gap-2 px-3">
            <span
              title={path}
              className="min-w-0 flex-1 truncate font-mono text-xs"
            >
              {shortPath(path)}
            </span>
            <FileStatus status={status} />
            {client && (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="-mr-2 h-7 px-2"
                aria-label={t("clients.openItem", { path: shortPath(path) })}
                onClick={() =>
                  openConfigFile({ client, path }).catch((error) =>
                    toastShellError(error, t),
                  )
                }
              >
                {t("clients.openFile")}
              </Button>
            )}
          </div>
          {message ? (
            <p className="border-t px-3 py-2 font-mono text-xs text-error-foreground [overflow-wrap:anywhere]">
              {message}
            </p>
          ) : change ? (
            <pre
              tabIndex={0}
              className="max-h-48 overflow-auto border-t bg-muted/30 px-3 py-2 font-mono text-xs leading-5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
            >
              {change.split("\n").map((line, index) => (
                <div key={index} className={lineColor(line)}>
                  {line || " "}
                </div>
              ))}
            </pre>
          ) : (
            <p className="border-t px-3 py-2 text-xs text-muted-foreground">
              {t("clients.ownFile")}
            </p>
          )}
        </li>
      ))}
    </ul>
  );
}
