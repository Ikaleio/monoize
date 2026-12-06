import { useTranslation } from "react-i18next";
import { TriangleAlert } from "lucide-react";
import { StatusBadge } from "@/components/ui/status";
import { cn } from "@/lib/utils";

/**
 * Warns when `*` lets a billing-sensitive field through an extra-field list. The last
 * entry that matches a field decides it, so a later `!field` or `!*` clears the warning.
 */
export function ExtraFieldsBillingRisk({
  entries,
  sensitiveFields,
  className,
}: {
  entries: string[];
  sensitiveFields: string[];
  className?: string;
}) {
  const { t } = useTranslation();
  const exposed = sensitiveFields.filter((field) => {
    for (let index = entries.length - 1; index >= 0; index -= 1) {
      const entry = entries[index];
      if (entry === "*") return true;
      if (entry === "!*" || entry === field || entry === `!${field}`) return false;
    }
    return false;
  });
  if (exposed.length === 0) return null;

  return (
    <div className={cn("flex flex-wrap items-center gap-2", className)}>
      <StatusBadge variant="warning" className="gap-1">
        <TriangleAlert className="size-3.5 shrink-0" aria-hidden="true" />
        {t("settings.extraFieldsBillingRisk")}
      </StatusBadge>
      <span className="text-sm text-muted-foreground">
        {t("settings.extraFieldsBillingRiskHint", { fields: exposed.join(", ") })}
      </span>
    </div>
  );
}
