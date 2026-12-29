import { useTranslation } from "react-i18next";
import { StatusDot, type StatusVariant } from "@/components/ui/status";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { useService, type Service } from "@/lib/service";
import { useShell } from "@/lib/shell";
import { cn } from "@/lib/utils";

const withoutScheme = (url: string) => url.replace(/^https?:\/\//, "");

function statusOf(online: boolean, service: Service): [StatusVariant, string] {
  if (!online) return ["warning", "service.reconnecting"];
  if (service.health.status === "running" && !service.restart_required)
    return ["success", "service.running"];
  // Only a failed address is an outage. A service without providers runs and waits for one.
  return service.health.status === "listen_failed" && !service.serving
    ? ["destructive", "service.notRunning"]
    : ["warning", "service.attention"];
}

/** The state, address and active profile of the service, in the place of the user menu. */
export function ServiceStatus({ collapsed }: { collapsed: boolean }) {
  const { t } = useTranslation();
  const online = useShell().service === "online";
  const { data: service } = useService();
  if (!service) return null;
  const [variant, key] = statusOf(online, service);
  const label = t(key);
  // A problem needs the room, and the profile does not explain it.
  const profile = variant === "success" ? service.active_profile : null;
  const address =
    online && service.serving ? withoutScheme(service.serving) : null;
  const dot = (
    // The dark destructive color is made for button fills and is too dim for a dot.
    <StatusDot
      variant={variant}
      className={cn(
        "shrink-0",
        variant === "destructive" && "dark:bg-error-foreground",
      )}
    />
  );
  if (collapsed) {
    const summary = [label, profile, address].filter(Boolean).join(" · ");
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <div
            role="status"
            aria-label={summary}
            className="flex h-10 items-center justify-center"
          >
            {dot}
          </div>
        </TooltipTrigger>
        <TooltipContent side="right" sideOffset={8}>
          {summary}
        </TooltipContent>
      </Tooltip>
    );
  }
  return (
    <div role="status" className="flex min-h-10 items-center gap-3 px-2.5">
      <div className="flex min-w-0 flex-1 flex-col leading-tight">
        <span className="flex min-w-0 items-center gap-2 text-sm">
          {dot}
          <span className="shrink-0 font-medium">{label}</span>
          {profile && (
            <span
              title={profile}
              className="min-w-0 truncate font-typed text-muted-foreground"
            >
              {profile}
            </span>
          )}
        </span>
        {address && (
          <span
            title={address}
            className="mt-0.5 truncate pl-4 font-mono text-xs text-muted-foreground"
          >
            {address}
          </span>
        )}
      </div>
    </div>
  );
}
