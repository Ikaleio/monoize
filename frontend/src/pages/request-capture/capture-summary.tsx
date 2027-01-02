import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, Download, Pin, PinOff } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { CopyButton } from "@/components/ui/copy-button";
import {
  StatusAlert,
  StatusBadge,
  type StatusVariant,
} from "@/components/ui/status";
import { toastApiError } from "@/lib/api-error";
import { formatBytes } from "@/lib/format-bytes";
import { formatDateTime } from "@/lib/format-time";
import type { CaptureDetail, Json } from "@/lib/request-capture-types";
import { captureDownloadUrl, pinRequestCapture } from "@/lib/request-captures";
import { cn } from "@/lib/utils";
import { formatDuration } from "../request-logs/utils";
import { useCaptureTarget } from "./use-capture-view";

type Outcome = "interrupted" | "error" | "client_left" | "success";

const OUTCOME_VARIANT: Record<Outcome, StatusVariant> = {
  interrupted: "warning",
  error: "destructive",
  client_left: "warning",
  success: "success",
};

function outcomeOf(detail: CaptureDetail): Outcome {
  if (!detail.is_complete) return "interrupted";
  if (detail.reasons.includes("error")) return "error";
  if (detail.reasons.includes("client_left")) return "client_left";
  return "success";
}

const PROTOCOL_NAMES: Record<string, string> = {
  chat_completions: "Chat Completions",
  responses: "Responses",
  anthropic_messages: "Anthropic Messages",
  gemini: "Gemini",
  image_generations: "Image Generations",
  image_edits: "Image Edits",
  embeddings: "Embeddings",
  rerank: "Rerank",
  system_one: "System One",
  openai_decisions: "OpenAI Decisions",
  openrouter_decisions: "OpenRouter Decisions",
  gemini_decisions: "Gemini Decisions",
  urp: "URP",
};

function bodyModel(body: Json | undefined): string | null {
  if (body === null || typeof body !== "object" || Array.isArray(body))
    return null;
  const model = (body as { [key: string]: Json }).model;
  return typeof model === "string" ? model : null;
}

/** `userId` is the one in the URL, which names the cached recording. */
export function CaptureActions({
  detail,
  userId,
}: {
  detail: CaptureDetail;
  userId: string | null;
}) {
  const { t } = useTranslation();
  const target = useCaptureTarget();
  const PinIcon = detail.pinned ? PinOff : Pin;
  const togglePin = async () => {
    try {
      await pinRequestCapture(target, userId, !detail.pinned);
    } catch (error) {
      toastApiError(error, t);
    }
  };
  return (
    <>
      {detail.can_pin ? (
        <Button
          type="button"
          variant="outline"
          onClick={() => void togglePin()}
        >
          <PinIcon aria-hidden="true" />
          <span className="max-md:sr-only">
            {t(detail.pinned ? "capture.unpin" : "capture.pin")}
          </span>
        </Button>
      ) : null}
      <Button asChild variant="outline">
        <a href={captureDownloadUrl(target)} download>
          <Download aria-hidden="true" />
          <span className="max-md:sr-only">{t("capture.download")}</span>
        </a>
      </Button>
    </>
  );
}

function Fact({
  label,
  className,
  children,
}: {
  label: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <div className={cn("min-w-0", className)}>
      <dt className="text-xs text-muted-foreground">{label}</dt>
      <dd className="text-sm tabular-nums [overflow-wrap:anywhere]">
        {children}
      </dd>
    </div>
  );
}

/** What happened to the request, at a glance. */
export function CaptureSummary({
  detail,
  logModel,
}: {
  detail: CaptureDetail;
  logModel?: string;
}) {
  const { t } = useTranslation();
  const [showsAll, setShowsAll] = useState(false);
  /** On a phone these would push the recording itself off the screen. */
  const minor = showsAll ? undefined : "max-sm:hidden";
  const outcome = outcomeOf(detail);
  const clientModel = logModel ?? bodyModel(detail.client_request?.body);
  const upstreamModel = detail.attempts.at(-1)?.upstream_model;
  const models = [...new Set([clientModel, upstreamModel].filter(Boolean))];
  const kept = detail.pinned
    ? t("capture.pinned")
    : detail.expires_at
      ? formatDateTime(detail.expires_at)
      : "—";
  return (
    <>
      {detail.is_complete ? null : (
        <StatusAlert
          variant="warning"
          title={t("capture.incomplete.title")}
          description={t("capture.incomplete.description")}
        />
      )}
      <Card className="space-y-3 p-3 sm:space-y-4 sm:p-4">
        <div className="space-y-1">
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
            {models.length > 0 ? (
              <h2 className="font-mono text-base font-medium [overflow-wrap:anywhere]">
                {models.join(" → ")}
              </h2>
            ) : null}
            <StatusBadge variant={OUTCOME_VARIANT[outcome]}>
              {t(`capture.outcome.${outcome}`)}
            </StatusBadge>
          </div>
          <div className="flex items-center gap-1 text-xs text-muted-foreground">
            <span className="min-w-0 font-mono [overflow-wrap:anywhere]">
              {detail.request_id}
            </span>
            <CopyButton value={detail.request_id} label={t("capture.copyId")} />
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="-mr-2 ml-auto h-9 px-2 text-muted-foreground sm:hidden"
              aria-expanded={showsAll}
              onClick={() => setShowsAll(!showsAll)}
            >
              {t("capture.fact.more")}
              <ChevronDown
                aria-hidden="true"
                className={cn("transition-transform", showsAll && "rotate-180")}
              />
            </Button>
          </div>
        </div>
        <dl className="grid grid-cols-2 gap-x-6 gap-y-3 sm:grid-cols-4">
          <Fact label={t("capture.fact.duration")}>
            {formatDuration(detail.duration_ms)}
          </Fact>
          {detail.has_upstream ? (
            <Fact label={t("capture.fact.retries")}>
              {Math.max(0, detail.attempts.length - 1)}
            </Fact>
          ) : null}
          <Fact label={t("capture.fact.mode")}>
            {t(detail.stream ? "capture.stream" : "capture.nonStream")}
          </Fact>
          <Fact label={t("capture.fact.protocol")}>
            {PROTOCOL_NAMES[detail.protocol] ?? detail.protocol}
          </Fact>
          <Fact label={t("capture.fact.time")} className={minor}>
            {formatDateTime(detail.created_at)}
          </Fact>
          <Fact label={t("capture.fact.owner")} className={minor}>
            {detail.owner.username ?? "—"}
          </Fact>
          <Fact label={t("capture.fact.size")} className={minor}>
            {formatBytes(detail.size_bytes)}
          </Fact>
          <Fact label={t("capture.fact.expires")} className={minor}>
            {kept}
          </Fact>
        </dl>
        {detail.abnormal && detail.reasons.length > 0 ? (
          <div className="border-t pt-3 text-sm max-sm:flex max-sm:flex-wrap max-sm:gap-x-2">
            <p className="font-medium">{t("capture.abnormal")}</p>
            <ul className="text-muted-foreground max-sm:contents sm:mt-1 sm:list-disc sm:space-y-0.5 sm:pl-5">
              {detail.reasons.map((reason) => (
                <li key={reason}>{t(`capture.reason.${reason}`)}</li>
              ))}
            </ul>
          </div>
        ) : null}
      </Card>
    </>
  );
}
