import type { ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";

interface RowActionProps {
  label: string;
  onClick: () => void;
  children: ReactNode;
  destructive?: boolean;
  disabled?: boolean;
  disabledReason?: string;
}

/** A row action with the same target name for keyboard, pointer and screen reader users. */
export function RowAction({ label, onClick, children, disabled, disabledReason, destructive }: RowActionProps) {
  const button = (
    <Button
      type="button"
      variant="ghost"
      size="icon"
      aria-label={label}
      className={
        destructive ? "text-error-foreground hover:text-error-foreground hover:bg-error-soft" : undefined
      }
      disabled={disabled}
      aria-description={disabled ? disabledReason : undefined}
      onClick={onClick}
    >
      {children}
    </Button>
  );
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        {disabled ? (
          <span className="inline-flex shrink-0">
            {button}
          </span>
        ) : (
          button
        )}
      </TooltipTrigger>
      <TooltipContent>{disabled && disabledReason ? disabledReason : label}</TooltipContent>
    </Tooltip>
  );
}
