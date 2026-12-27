import { useTranslation } from "react-i18next";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { StatusBadge } from "@/components/ui/status";
import type { CaptureAttempt, CaptureCall } from "@/lib/request-capture-types";

interface AttemptPickerProps {
  attempts: CaptureAttempt[];
  attempt: CaptureAttempt;
  call: CaptureCall | null;
  routeName: (attempt: CaptureAttempt) => string;
  onAttempt: (number: string) => void;
  onCall: (number: string) => void;
}

function AttemptLine({
  attempt,
  route,
}: {
  attempt: CaptureAttempt;
  route: string;
}) {
  const { t } = useTranslation();
  const status = attempt.error?.status;
  return (
    <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 text-left">
      <span className="shrink-0 font-medium">
        {t("capture.attempt.number", { number: attempt.number })}
      </span>
      <span className="[overflow-wrap:anywhere]">{route}</span>
      <span className="font-mono text-xs text-muted-foreground [overflow-wrap:anywhere]">
        {attempt.upstream_model}
      </span>
      {attempt.error ? (
        <StatusBadge variant="destructive" className="px-1.5 py-0">
          {t("capture.attempt.failed")}
          {status ? ` ${status}` : ""}
        </StatusBadge>
      ) : null}
    </span>
  );
}

function CallLine({ call, position }: { call: CaptureCall; position: number }) {
  const { t } = useTranslation();
  const { status } = call.response;
  return (
    <span className="flex min-w-0 flex-wrap items-center gap-x-2 text-left text-xs">
      <span className="shrink-0 font-medium">
        {t("capture.attempt.call", { number: position })}
      </span>
      <span className="text-muted-foreground">
        {call.via === "websocket" ? "WebSocket" : "HTTP"}
      </span>
      {call.path ? (
        <span className="font-mono text-muted-foreground [overflow-wrap:anywhere]">
          {call.path}
        </span>
      ) : null}
      {status === null ? null : <span className="tabular-nums">{status}</span>}
    </span>
  );
}

const TRIGGER =
  "h-auto min-h-9 gap-2 py-1.5 [&>span]:line-clamp-none [&>svg]:shrink-0";

/** Chooses the attempt, and the call when an attempt sent more than one. */
export function AttemptPicker({
  attempts,
  attempt,
  call,
  routeName,
  onAttempt,
  onCall,
}: AttemptPickerProps) {
  const { t } = useTranslation();
  const { error, calls } = attempt;
  return (
    <div className="space-y-2">
      {attempts.length > 1 ? (
        <Select value={String(attempt.number)} onValueChange={onAttempt}>
          <SelectTrigger
            className={TRIGGER}
            aria-label={t("capture.attempt.label")}
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {attempts.map((item) => (
              <SelectItem key={item.number} value={String(item.number)}>
                <AttemptLine attempt={item} route={routeName(item)} />
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      ) : (
        <p className="flex flex-wrap items-center gap-x-2 text-sm">
          <span>{routeName(attempt)}</span>
          <span className="font-mono text-xs text-muted-foreground [overflow-wrap:anywhere]">
            {attempt.upstream_model}
          </span>
        </p>
      )}
      {calls.length > 1 && call ? (
        <Select value={String(call.number)} onValueChange={onCall}>
          <SelectTrigger
            className={`${TRIGGER} min-h-8 py-1 sm:w-auto sm:max-w-full`}
            aria-label={t("capture.attempt.callLabel")}
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {calls.map((item, index) => (
              <SelectItem key={item.number} value={String(item.number)}>
                <CallLine call={item} position={index + 1} />
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      ) : null}
      {error ? (
        <p className="rounded-md border border-error-border bg-error-soft px-3 py-2 text-sm text-error-foreground [overflow-wrap:anywhere]">
          <span className="font-medium">
            {[t("capture.attempt.failed"), error.status, error.code]
              .filter(Boolean)
              .join(" · ")}
          </span>
          <span className="block font-mono text-xs">{error.message}</span>
        </p>
      ) : null}
    </div>
  );
}
