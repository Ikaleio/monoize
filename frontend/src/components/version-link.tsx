import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { useSidebar } from "@/components/ui/sidebar";
import { useAuth } from "@/hooks/use-auth";
import { formatDateTime } from "@/lib/format-time";
import { useShell } from "@/lib/shell";
import { cn } from "@/lib/utils";
import { build } from "@/lib/version";

/** The version of this build, and a newer one with the place that installs or explains it. */
function VersionLink({ update, to }: { update?: string; to: string }) {
  const { t } = useTranslation();
  const { setOpenMobile } = useSidebar();
  const href = update ? to : "https://github.com/Ikaleio/monoize";
  const props = {
    className: cn(
      "mt-0.5 self-start text-xs tabular-nums underline-offset-2 hover:underline",
      update ? "text-primary" : "text-muted-foreground",
    ),
    children: update ? `${build.version} → ${update}` : build.version,
  };
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        {href.startsWith("/") ? (
          <Link to={href} onClick={() => setOpenMobile(false)} {...props} />
        ) : (
          <a href={href} target="_blank" rel="noreferrer" {...props} />
        )}
      </TooltipTrigger>
      <TooltipContent side="bottom" align="start">
        {update && <p>{t("runtime.newVersion", { version: update })}</p>}
        {build.commit && <p className="font-mono">{build.commit}</p>}
        <p>{t("runtime.builtAt", { time: formatDateTime(build.time) })}</p>
      </TooltipContent>
    </Tooltip>
  );
}

export function ServerVersion() {
  const { i18n } = useTranslation();
  const { user } = useAuth();
  // The server names a newer version only to administrators.
  return (
    <VersionLink
      update={user?.available_update}
      to={`https://monoize.dev/${i18n.resolvedLanguage ?? "en"}/docs/upgrade`}
    />
  );
}

export function DesktopVersion() {
  const { desktopUpdate } = useShell();
  return (
    <VersionLink
      update={
        desktopUpdate.status === "available" ? desktopUpdate.version : undefined
      }
      to="/dashboard/admin-settings?setting=app_update"
    />
  );
}
