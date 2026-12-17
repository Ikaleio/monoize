import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import { Check, Copy } from "lucide-react";
import { useAuth } from "@/hooks/use-auth";
import { useCopyToClipboard } from "@/hooks/use-copy-to-clipboard";
import { Button } from "@/components/ui/button";
import { QueryError, type QueryErrorProps } from "@/components/ui/query-error";
import { useTranslation } from "react-i18next";
import { Skeleton } from "@/components/ui/skeleton";
import type { PublicSystemSettings } from "@/lib/api";
import { resolveApiBase } from "./utils";

const ENDPOINTS = [
  {
    labelKey: "dashboard.api.chatCompletions",
    fallback: "Chat Completions",
    path: "/v1/chat/completions",
  },
  {
    labelKey: "dashboard.api.responses",
    fallback: "Responses",
    path: "/v1/responses",
  },
  {
    labelKey: "dashboard.api.messages",
    fallback: "Messages",
    path: "/v1/messages",
  },
  { labelKey: "dashboard.api.models", fallback: "Models", path: "/v1/models" },
  {
    labelKey: "dashboard.api.gemini",
    fallback: "Gemini",
    path: "/v1beta/models/{model}:generateContent",
  },
] as const;

/** DH-8c: one row-sized copy button with the shared copy feedback. */
function CopyRow({ value, children }: { value: string; children: ReactNode }) {
  const { t } = useTranslation();
  const { copied, copy } = useCopyToClipboard();
  return (
    <button
      type="button"
      aria-label={`${t("common.copy")}: ${value}`}
      className="flex w-full items-center gap-3 px-2 py-3 text-left transition-colors hover:bg-muted/50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
      onClick={() => void copy(value)}
    >
      <span className="min-w-0 flex-1">{children}</span>
      {copied ? (
        <Check className="size-4 shrink-0 text-success" aria-hidden="true" />
      ) : (
        <Copy className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
      )}
    </button>
  );
}

interface ApiInfoPanelProps extends QueryErrorProps {
  failed?: boolean;
  settings: PublicSystemSettings | undefined;
  loading?: boolean;
}

export function ApiInfoPanel({
  settings,
  loading,
  failed,
  onRetry,
  retrying,
}: ApiInfoPanelProps) {
  const { t } = useTranslation();
  const { user } = useAuth();
  const isAdmin = user?.role === "admin" || user?.role === "super_admin";
  const { url: baseUrl, isFallback } = resolveApiBase(settings);

  const error = failed && (
    <QueryError onRetry={onRetry} retrying={retrying} stale={settings !== undefined} />
  );
  if (settings === undefined && failed) return error;
  if (settings === undefined && loading) {
    return (
      <div className="flex flex-col gap-2">
        {Array.from({ length: ENDPOINTS.length + 1 }, (_, i) => (
          <Skeleton key={i} className="h-14 w-full" />
        ))}
      </div>
    );
  }

  const origin = baseUrl.replace(/\/+$/, "");
  return (
    <>
      {error}
      <div className="divide-y">
        <CopyRow value={baseUrl}>
          <span className="block text-sm text-muted-foreground">
            {t(isFallback ? "dashboard.apiBaseUrlFallback" : "dashboard.apiBaseUrl")}
          </span>
          <span className="mt-0.5 block break-all font-mono text-sm font-semibold">{baseUrl}</span>
        </CopyRow>
        {ENDPOINTS.map(({ labelKey, fallback, path }) => (
          <CopyRow key={path} value={`${origin}${path}`}>
            <span className="block text-sm text-muted-foreground">{t(labelKey, fallback)}</span>
            <span className="mt-0.5 block break-all font-mono text-sm">{path}</span>
          </CopyRow>
        ))}
      </div>
      {isFallback && isAdmin && settings !== undefined && (
        <Button asChild variant="outline" className="mt-2">
          <Link to="/dashboard/admin-settings?setting=api_base_url">{t("dashboard.configureApi")}</Link>
        </Button>
      )}
    </>
  );
}
