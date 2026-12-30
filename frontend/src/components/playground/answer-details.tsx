import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { useAuth } from "@/hooks/use-auth";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { formatNanoUsd } from "@/lib/exact-decimal";
import { useRequestLogs } from "@/lib/swr";
import { formatDuration } from "@/pages/request-logs/utils";

const POLL_DELAYS = [250, 600, 1200, 2000];

/** Give the Channel all available space before showing its Provider. */
function ChannelLabel({
  channel,
  provider,
}: {
  channel: string;
  provider?: string;
}) {
  return (
    <span className="flex min-w-0 items-baseline">
      <span className="min-w-0 truncate">{channel}</span>
      {provider && (
        <span className="hidden min-w-0 shrink-[1000] truncate text-muted-foreground sm:block">
          {"\u00a0 / "}
          {provider}
        </span>
      )}
    </span>
  );
}

function useAnswerLog(requestId?: string) {
  const { data, mutate, error } = useRequestLogs(
    1,
    { scope: "self", request_id: requestId },
    {
      dedupingInterval: 0,
      shouldRetryOnError: false,
      revalidateOnFocus: false,
      revalidateOnReconnect: false,
      revalidateIfStale: false,
    },
    requestId ? undefined : null,
  );
  const log = data?.data[0];
  const waiting = Boolean(data && !error && (!log || log.status === "pending"));
  useEffect(() => {
    if (!waiting) return;
    let attempt = 0;
    let stopped = false;
    let timer: number;
    const schedule = () => {
      if (stopped || attempt === POLL_DELAYS.length) return;
      timer = window.setTimeout(() => {
        void mutate().then(schedule, () => {});
      }, POLL_DELAYS[attempt++]);
    };
    schedule();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [waiting, requestId, mutate]);
  return log?.status === "success" ? log : null;
}

export function AnswerDetails({
  metadata,
  image = false,
}: {
  metadata: unknown;
  image?: boolean;
}) {
  const { t } = useTranslation();
  const { user } = useAuth();
  const isAdmin = user?.role === "admin" || user?.role === "super_admin";
  const requestId =
    metadata &&
    typeof metadata === "object" &&
    "requestId" in metadata &&
    typeof metadata.requestId === "string"
      ? metadata.requestId
      : undefined;
  const log = useAnswerLog(requestId);
  const route =
    log && isAdmin
      ? [log.channel.name, log.provider.name].filter(Boolean).join(" / ")
      : "";
  const elapsed = image ? log?.timing.duration_ms : log?.timing.ttft_ms;
  const unpriced = log?.billing?.breakdown?.free_reason === "unpriced";
  const charge = log?.billing?.charge_nano_usd;
  return (
    <div className="flex h-5 min-w-0 items-center gap-2 whitespace-nowrap text-xs tabular-nums text-muted-foreground">
      {log && (
        <>
          {route && (
            <Popover>
              <PopoverTrigger
                className="flex min-w-0 gap-1 text-left hover:text-foreground"
                title={route}
              >
                <ChannelLabel
                  channel={log.channel.name || route}
                  provider={log.channel.name ? log.provider.name : undefined}
                />
              </PopoverTrigger>
              <PopoverContent
                align="start"
                className="w-fit max-w-[min(25rem,90vw)] break-words p-3 text-sm"
              >
                {route}
              </PopoverContent>
            </Popover>
          )}
          <span className="shrink-0">
            {t(image ? "playground.elapsed" : "playground.ttft")}{" "}
            {elapsed == null
              ? "—"
              : image && Number(elapsed) >= 1000
                ? `${(Number(elapsed) / 1000).toFixed(1)}s`
                : formatDuration(Number(elapsed))}
            {" · "}
            {unpriced && (!charge || charge === "0")
              ? t("playground.noPrice")
              : formatNanoUsd(charge)}
          </span>
        </>
      )}
    </div>
  );
}
