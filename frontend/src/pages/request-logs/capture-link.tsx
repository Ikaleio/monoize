import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { ScanSearch } from "lucide-react";
import type { RequestLog } from "@/lib/request-log-types";
import { preloadRoute } from "@/lib/route-loaders";
import { FROM_LOG_LIST } from "../request-capture/use-capture-view";

/** Leads to the recording of a request, if there is one. */
export function CaptureLink({ log }: { log: RequestLog }) {
  const { t } = useTranslation();
  if (!log.has_capture || !log.request_id) return null;
  const owner = new URLSearchParams({ user_id: log.user.id });
  const path = `/dashboard/logs/${encodeURIComponent(log.request_id)}/capture?${owner}`;
  return (
    <Link
      to={path}
      state={FROM_LOG_LIST}
      aria-label={t("capture.open")}
      title={t("capture.open")}
      onPointerEnter={() => preloadRoute(path)}
      className="ml-auto inline-flex size-6 shrink-0 max-md:size-9 items-center justify-center rounded-md border border-border/60 text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      <ScanSearch className="h-3.5 w-3.5" />
    </Link>
  );
}
