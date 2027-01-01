import { useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { Check, CodeXml, Copy, Settings } from "lucide-react";
import { useTranslation } from "react-i18next";
import * as features from "@/features";
import { useAuth } from "@/hooks/use-auth";
import { useCopyToClipboard } from "@/hooks/use-copy-to-clipboard";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { QueryError, type QueryErrorProps } from "@/components/ui/query-error";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import type { PublicSystemSettings } from "@/lib/api";
import { useService } from "@/lib/service";
import { usePublicSettings } from "@/lib/swr";
import { resolveApiBase } from "./utils";

type ProtocolId = "openai" | "anthropic" | "gemini";

interface EndpointSpec {
  method: "POST" | "GET" | "WS";
  labelKey: string;
  fallback: string;
  path: string;
}

interface ProtocolInfo {
  id: ProtocolId;
  label: string;
  sdkBasePath: string;
  authHeader: string;
  authAltKey?: string;
  endpoints: readonly EndpointSpec[];
  curl: (origin: string) => string;
}

const PROTOCOLS: readonly ProtocolInfo[] = [
  {
    id: "openai",
    label: "OpenAI",
    sdkBasePath: "/v1",
    authHeader: "Authorization: Bearer $MONOIZE_API_KEY",
    endpoints: [
      {
        method: "POST",
        labelKey: "dashboard.api.chatCompletions",
        fallback: "Chat Completions",
        path: "/v1/chat/completions",
      },
      {
        method: "POST",
        labelKey: "dashboard.api.responses",
        fallback: "Responses",
        path: "/v1/responses",
      },
      {
        method: "WS",
        labelKey: "dashboard.api.responsesWs",
        fallback: "Responses WebSocket",
        path: "/v1/responses",
      },
      {
        method: "POST",
        labelKey: "dashboard.api.embeddings",
        fallback: "Embeddings",
        path: "/v1/embeddings",
      },
      {
        method: "POST",
        labelKey: "dashboard.api.rerank",
        fallback: "Rerank",
        path: "/v1/rerank",
      },
      {
        method: "POST",
        labelKey: "dashboard.api.imagesGenerations",
        fallback: "Image Generations",
        path: "/v1/images/generations",
      },
      {
        method: "POST",
        labelKey: "dashboard.api.imagesEdits",
        fallback: "Image Edits",
        path: "/v1/images/edits",
      },
      {
        method: "GET",
        labelKey: "dashboard.api.models",
        fallback: "Models",
        path: "/v1/models",
      },
    ],
    curl: (origin) =>
      `curl ${origin}/v1/chat/completions \\\n  -H "Authorization: Bearer $MONOIZE_API_KEY" \\\n  -H "Content-Type: application/json" \\\n  -d '{"model":"gpt-6.3-astra","messages":[{"role":"user","content":"Hello"}]}'`,
  },
  {
    id: "anthropic",
    label: "Anthropic",
    sdkBasePath: "",
    authHeader: "x-api-key: $MONOIZE_API_KEY",
    authAltKey: "dashboard.api.anthropicAuthAlt",
    endpoints: [
      {
        method: "POST",
        labelKey: "dashboard.api.messages",
        fallback: "Messages",
        path: "/v1/messages",
      },
      {
        method: "POST",
        labelKey: "dashboard.api.countTokens",
        fallback: "Count Tokens",
        path: "/v1/messages/count_tokens",
      },
    ],
    curl: (origin) =>
      `curl ${origin}/v1/messages \\\n  -H "x-api-key: $MONOIZE_API_KEY" \\\n  -H "anthropic-version: 2023-06-01" \\\n  -H "Content-Type: application/json" \\\n  -d '{"model":"claude-opus-5-6","max_tokens":1024,"messages":[{"role":"user","content":"Hello"}]}'`,
  },
  {
    id: "gemini",
    label: "Gemini",
    sdkBasePath: "/v1beta",
    authHeader: "x-goog-api-key: $MONOIZE_API_KEY",
    authAltKey: "dashboard.api.geminiAuthAlt",
    endpoints: [
      {
        method: "POST",
        labelKey: "dashboard.api.gemini",
        fallback: "Generate Content",
        path: "/v1beta/models/{model}:generateContent",
      },
      {
        method: "POST",
        labelKey: "dashboard.api.geminiStream",
        fallback: "Stream Generate Content",
        path: "/v1beta/models/{model}:streamGenerateContent",
      },
      {
        method: "GET",
        labelKey: "dashboard.api.models",
        fallback: "Models",
        path: "/v1beta/models",
      },
    ],
    curl: (origin) =>
      `curl "${origin}/v1beta/models/gemini-4-neon:generateContent" \\\n  -H "x-goog-api-key: $MONOIZE_API_KEY" \\\n  -H "Content-Type: application/json" \\\n  -d '{"contents":[{"parts":[{"text":"Hello"}]}]}'`,
  },
];

function wsOrigin(httpOrigin: string): string {
  if (httpOrigin.startsWith("https://")) return `wss://${httpOrigin.slice(8)}`;
  if (httpOrigin.startsWith("http://")) return `ws://${httpOrigin.slice(7)}`;
  return httpOrigin;
}

function CopyAction({ value, label, children }: { value: string; label: string; children?: ReactNode }) {
  const { copied, copy } = useCopyToClipboard();
  return (
    <Button
      type="button"
      variant="outline"
      size="sm"
      aria-label={`${label}: ${value}`}
      onClick={() => void copy(value)}
      className="h-7 gap-1.5 px-2.5 text-xs"
    >
      {copied ? (
        <Check className="size-3.5 text-success" aria-hidden="true" />
      ) : (
        <Copy className="size-3.5 text-muted-foreground" aria-hidden="true" />
      )}
      {children}
    </Button>
  );
}

function EndpointRow({ origin, spec }: { origin: string; spec: EndpointSpec }) {
  const { t } = useTranslation();
  const { copied, copy } = useCopyToClipboard();
  const fullUrl = `${spec.method === "WS" ? wsOrigin(origin) : origin}${spec.path}`;

  return (
    <button
      type="button"
      aria-label={`${t("common.copy")}: ${fullUrl}`}
      onClick={() => void copy(fullUrl)}
      className="flex w-full items-center gap-3 px-3 py-2 text-left transition-colors hover:bg-muted/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
    >
      <Badge
        variant="secondary"
        className="w-12 shrink-0 justify-center px-1.5 py-0 font-mono text-[11px] font-medium text-muted-foreground"
      >
        {spec.method}
      </Badge>
      <div className="min-w-0 flex-1">
        <div className="text-sm font-medium text-foreground">
          {t(spec.labelKey, spec.fallback)}
        </div>
        <div className="truncate font-mono text-xs text-muted-foreground" title={fullUrl}>
          {spec.path}
        </div>
      </div>
      {copied ? (
        <Check className="size-4 shrink-0 text-success" aria-hidden="true" />
      ) : (
        <Copy className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
      )}
    </button>
  );
}

function ProtocolTabBody({
  protocol,
  origin,
  baseUrl,
  isFallback,
  isAdmin,
  hasSettings,
}: {
  protocol: ProtocolInfo;
  origin: string;
  baseUrl: string;
  isFallback: boolean;
  isAdmin: boolean;
  hasSettings: boolean;
}) {
  const { t } = useTranslation();
  const sdkUrl = protocol.sdkBasePath ? `${origin}${protocol.sdkBasePath}` : baseUrl;
  const snippet = protocol.curl(origin);

  return (
    <div className="space-y-4">
      <div className="space-y-2.5 rounded-lg border bg-muted/40 p-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-xs font-medium text-muted-foreground">
            {t("dashboard.api.sdkBaseUrl", { protocol: protocol.label })}
            {isFallback ? ` · ${t("dashboard.apiBaseUrlFallback")}` : ""}
          </span>
          {isFallback && isAdmin && hasSettings ? (
            <Button asChild variant="ghost" size="sm" className="h-6 gap-1 px-2 text-xs">
              <Link to="/dashboard/admin-settings?setting=api_base_url">
                <Settings className="size-3" aria-hidden="true" />
                {t("dashboard.configureApi")}
              </Link>
            </Button>
          ) : null}
        </div>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <code className="min-w-0 break-all font-mono text-sm font-semibold text-foreground">
            {sdkUrl}
          </code>
          <div className="flex shrink-0 items-center gap-1.5">
            <CopyAction value={sdkUrl} label={t("common.copy")}>
              {t("common.copy")}
            </CopyAction>
            {sdkUrl !== origin ? (
              <CopyAction value={origin} label={t("dashboard.apiBaseUrl")}>
                {t("dashboard.api.rootUrl")}
              </CopyAction>
            ) : null}
          </div>
        </div>
        <div className="flex flex-wrap items-center justify-between gap-2 border-t pt-2.5">
          <div className="min-w-0 flex-1">
            <div className="text-xs text-muted-foreground">{t("dashboard.api.authHeader")}</div>
            <code className="mt-0.5 block break-all font-mono text-xs text-foreground">
              {protocol.authHeader}
            </code>
            {protocol.authAltKey ? (
              <p className="mt-0.5 text-xs text-muted-foreground">{t(protocol.authAltKey)}</p>
            ) : null}
          </div>
          <CopyAction value={protocol.authHeader} label={t("dashboard.api.authHeader")}>
            {t("common.copy")}
          </CopyAction>
        </div>
      </div>

      <div className="space-y-1.5">
        <div className="px-0.5 text-xs font-semibold uppercase tracking-wide text-muted-foreground">
          {t("dashboard.api.endpoints")}
        </div>
        <div className="divide-y overflow-hidden rounded-lg border bg-card">
          {protocol.endpoints.map((spec) => (
            <EndpointRow key={`${spec.method}-${spec.path}`} origin={origin} spec={spec} />
          ))}
        </div>
      </div>

      <div className="space-y-1.5">
        <div className="flex items-center justify-between px-0.5">
          <span className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
            {t("dashboard.api.quickStart")}
          </span>
          <CopyAction value={snippet} label={t("dashboard.api.quickStart")}>
            {t("common.copy")}
          </CopyAction>
        </div>
        <pre className="overflow-x-auto rounded-lg border bg-muted/40 p-3 font-mono text-xs leading-relaxed text-foreground">
          <code>{snippet}</code>
        </pre>
      </div>

      {features.prices && (
      <div className="rounded-lg border bg-card px-3 py-2.5 text-xs text-muted-foreground">
        <span className="font-medium text-foreground">{t("dashboard.api.optionalHeaders")}:</span>{" "}
        <code className="rounded bg-muted px-1 py-0.5 font-mono text-foreground">
          x-max-multiplier
        </code>{" "}
        — {t("dashboard.api.maxMultiplierHeaderHelp")}
      </div>
      )}
    </div>
  );
}

type ApiBase = Pick<PublicSystemSettings, "api_base_url">;

function useServiceBase() {
  const { data, error, isLoading, isValidating, mutate } = useService();
  const settings: ApiBase | undefined = data && {
    api_base_url: data.serving ?? `http://${data.listen}`,
  };
  return { data: settings, error, isLoading, isValidating, mutate };
}

/** Where clients reach this gateway: what the site says, or else the address of the service. */
const useApiBase = features.accounts ? () => usePublicSettings() : useServiceBase;

interface ApiInfoPanelProps extends QueryErrorProps {
  failed?: boolean;
  settings: ApiBase | undefined;
  loading?: boolean;
}

export function ApiInfoPanel({
  settings,
  loading,
  failed,
  onRetry,
  retrying,
}: ApiInfoPanelProps) {
  const { user } = useAuth();
  const isAdmin = user?.role === "admin" || user?.role === "super_admin";
  const { url: baseUrl, isFallback } = resolveApiBase(settings);

  const error = failed ? (
    <QueryError onRetry={onRetry} retrying={retrying} stale={settings !== undefined} />
  ) : null;
  if (settings === undefined && failed) return error;
  if (settings === undefined && loading) {
    return (
      <div className="space-y-3">
        <Skeleton className="h-9 w-64 rounded-md" />
        <Skeleton className="h-24 w-full rounded-lg" />
        <Skeleton className="h-44 w-full rounded-lg" />
      </div>
    );
  }

  const origin = baseUrl.replace(/\/+$/, "");

  return (
    <div className="space-y-4">
      {error}
      <Tabs defaultValue="openai">
        <TabsList>
          {PROTOCOLS.map((protocol) => (
            <TabsTrigger key={protocol.id} value={protocol.id}>
              {protocol.label}
            </TabsTrigger>
          ))}
        </TabsList>
        {PROTOCOLS.map((protocol) => (
          <TabsContent key={protocol.id} value={protocol.id} className="mt-3">
            <ProtocolTabBody
              protocol={protocol}
              origin={origin}
              baseUrl={baseUrl}
              isFallback={isFallback}
              isAdmin={isAdmin}
              hasSettings={settings !== undefined}
            />
          </TabsContent>
        ))}
      </Tabs>
    </div>
  );
}

/** Header button + dialog for API base URL, auth headers, endpoints, and snippets. */
export function ApiInfoDialogButton() {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const settings = useApiBase();

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button variant="outline" className="max-md:size-11">
          <CodeXml data-icon="inline-start" aria-hidden="true" />
          <span className="max-md:sr-only">{t("dashboard.apiInformation")}</span>
        </Button>
      </DialogTrigger>
      <DialogContent
        aria-describedby={undefined}
        className="max-h-[calc(100dvh-2rem)] overflow-hidden p-0 sm:max-h-[calc(100dvh-3rem)] sm:max-w-2xl"
      >
        <div className="flex min-h-0 flex-col">
          <DialogHeader className="shrink-0 border-b px-6 py-4 text-left">
            <DialogTitle>{t("dashboard.apiInformation")}</DialogTitle>
          </DialogHeader>
          <div className="min-h-0 flex-1 overflow-y-auto scrollbar-gutter-stable px-6 py-4">
            <ApiInfoPanel
              settings={settings.data}
              loading={settings.isLoading}
              failed={!!settings.error}
              onRetry={settings.mutate}
              retrying={settings.isValidating}
            />
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
