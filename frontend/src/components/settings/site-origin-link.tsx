import { ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";

export const SITE_ORIGIN_LINK =
  "/dashboard/admin-settings?setting=site_public_origin";

/** Show the shared address where it is used, with one place to edit it. */
export function SiteOriginLink({ origin }: { origin: string }) {
  const { t } = useTranslation();
  return (
    <Link
      to={SITE_ORIGIN_LINK}
      className="flex items-center justify-between gap-4 px-4 py-4 text-sm hover:bg-muted/50 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring sm:px-6"
    >
      <span className="flex min-w-0 flex-col gap-1.5">
        <span className="font-medium">{t("settings.sitePublicOrigin")}</span>
        <span className="break-all text-muted-foreground">
          {origin || t("runtime.unset")}
        </span>
      </span>
      <ChevronRight
        aria-hidden
        className="size-4 shrink-0 text-muted-foreground"
      />
    </Link>
  );
}
