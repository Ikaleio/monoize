import { useTranslation } from "react-i18next";
import { Badge } from "@/components/ui/badge";
import { StatusBadge } from "@/components/ui/status";
import type { CapabilityRuleOrigin, RuleMatcher } from "@/lib/api";
import { formatVersion } from "@/lib/capabilities";
import { cn } from "@/lib/utils";
import { PROVIDER_TYPE_CONFIG } from "@/pages/providers/shared";

export function OriginBadge({ origin }: { origin: CapabilityRuleOrigin }) {
  const { t } = useTranslation();
  if (origin === "builtin_override") {
    return <StatusBadge variant="info">{t("capabilities.origin.builtin_override")}</StatusBadge>;
  }
  return (
    <Badge variant={origin === "custom" ? "outline" : "secondary"}>
      {t(`capabilities.origin.${origin}`)}
    </Badge>
  );
}

/** Every set matcher condition, as one wrapping line of badges and mono text. */
export function MatcherSummary({ matcher, className }: { matcher: RuleMatcher; className?: string }) {
  const { t } = useTranslation();
  const minVersion = formatVersion(matcher.min_version);
  const maxVersion = formatVersion(matcher.max_version_exclusive);
  const conditions = [
    [matcher.family, minVersion && `≥${minVersion}`, maxVersion && `<${maxVersion}`]
      .filter(Boolean)
      .join(" "),
    matcher.exact_model && `= ${matcher.exact_model}`,
    matcher.glob_pattern && `~ ${matcher.glob_pattern}`,
    ...matcher.required_tags.map((tag) => `+${tag}`),
    ...matcher.excluded_tags.map((tag) => `−${tag}`),
  ].filter(Boolean);

  return (
    <span className={cn("inline-flex min-w-0 flex-wrap items-center gap-1.5", className)}>
      <Badge variant={matcher.protocol ? "outline" : "secondary"}>
        {matcher.protocol
          ? PROVIDER_TYPE_CONFIG[matcher.protocol].label
          : t("capabilities.rules.anyProtocol")}
      </Badge>
      {matcher.protocol === "chat_completion" && matcher.chat_dialect ? (
        <Badge variant="outline">{t(`providers.chatDialects.${matcher.chat_dialect}`)}</Badge>
      ) : null}
      {conditions.length > 0 ? (
        <span className="min-w-0 font-mono [overflow-wrap:anywhere]">{conditions.join(" · ")}</span>
      ) : (
        <span className="text-muted-foreground">{t("capabilities.rules.anyModel")}</span>
      )}
    </span>
  );
}
