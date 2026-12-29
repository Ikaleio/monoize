import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";

/** The address a request came from, blurred until the reader asks for the addresses. */
export function RequestIpCell({
  ip,
  compact,
  shown,
}: {
  ip: string | undefined;
  compact: boolean;
  shown: boolean;
}) {
  const { t } = useTranslation();
  return (
    <td className="whitespace-nowrap font-mono text-muted-foreground text-[11px] align-middle max-md:flex max-md:gap-2 md:px-2 md:py-1">
      {compact && (
        <span className="block font-sans text-xs text-muted-foreground">
          {t("requestLogs.requestIp")}
        </span>
      )}
      <span
        className={cn(
          "inline-block align-bottom transition-[filter] duration-150",
          !shown && "blur-[3px]",
        )}
        title={shown ? ip || "-" : undefined}
      >
        {ip || "-"}
      </span>
    </td>
  );
}
