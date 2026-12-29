import { ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

import { Card } from "@/components/ui/card";
import type { SettingsLink } from "./settings-search";

/** Settings that live on another page. */
export function SettingsLinks({ links }: { links: readonly SettingsLink[] }) {
  const { t } = useTranslation();
  return (
    <Card className="divide-y overflow-clip">
      {links.map((link) => (
        <Link
          key={link.to}
          to={link.to}
          className="flex items-center justify-between gap-4 px-4 py-4 transition-colors hover:bg-muted/50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring sm:px-6"
        >
          <span className="flex min-w-0 flex-col gap-1.5">
            <span className="text-sm font-medium leading-5">
              {t(link.labelKey)}
            </span>
            <span className="text-pretty text-sm text-muted-foreground">
              {t(link.descriptionKey)}
            </span>
          </span>
          <ChevronRight
            aria-hidden="true"
            className="size-4 shrink-0 text-muted-foreground"
          />
        </Link>
      ))}
    </Card>
  );
}
