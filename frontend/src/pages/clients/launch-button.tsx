import type { ReactNode } from "react";
import { Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import type { AppKind, OptionId } from "@/lib/clients";

/** What is on its way for a client: the start of an app, an undo, or the saving of an option. */
export type ClientWork = AppKind | "undo" | OptionId;

export function LaunchButton({
  name,
  pending,
  disabled,
  blocked,
  onClick,
}: {
  name: string;
  pending: boolean;
  disabled: boolean;
  /** Why it cannot be launched now. */
  blocked: ReactNode;
  onClick: () => void;
}) {
  const { t } = useTranslation();
  const button = (
    <Button
      type="button"
      variant="outline"
      size="sm"
      aria-label={t("clients.launchItem", { name })}
      disabled={disabled || Boolean(blocked)}
      onClick={onClick}
    >
      {pending && <Loader2 className="animate-spin" aria-hidden />}
      {t("clients.launch")}
    </Button>
  );
  if (!blocked) return button;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span tabIndex={0} className="inline-flex shrink-0 rounded-md">
          {button}
        </span>
      </TooltipTrigger>
      <TooltipContent className="max-w-xs">{blocked}</TooltipContent>
    </Tooltip>
  );
}
