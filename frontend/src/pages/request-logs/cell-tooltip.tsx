import { createContext, useContext, useState, type ReactNode } from "react";
import {
  Root as Tooltip,
  Trigger as TooltipTrigger,
} from "@radix-ui/react-tooltip";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { TooltipContent, TooltipProvider } from "@/components/ui/tooltip";
import { useMediaQuery } from "@/hooks/use-media-query";
import { cn } from "@/lib/utils";

const PressToOpen = createContext(false);

// Subscribe once for the table. Touch cells use a popover, so desktop cells
// can use the Radix trigger without another pointer query per tooltip.
export function LogTooltipProvider({ children }: { children: ReactNode }) {
  const pressToOpen = useMediaQuery("(max-width: 767px), (pointer: coarse)");
  return (
    <PressToOpen value={pressToOpen}>
      <TooltipProvider delayDuration={200} skipDelayDuration={0}>
        {children}
      </TooltipProvider>
    </PressToOpen>
  );
}

/**
 * Request-log detail tooltip with a focusable button trigger (keyboard and
 * touch activation) and a viewport-bounded portal body.
 */
export function CellTooltip({
  onOpenChange,
  trigger,
  triggerClassName,
  contentClassName,
  children,
}: {
  onOpenChange: (open: boolean) => void;
  trigger: ReactNode;
  triggerClassName?: string;
  contentClassName?: string;
  children: ReactNode;
}) {
  const pressToOpen = useContext(PressToOpen);
  const [open, setOpen] = useState(false);
  const handleOpenChange = (next: boolean) => {
    setOpen(next);
    onOpenChange(next);
  };
  if (pressToOpen) {
    return (
      <Popover open={open} onOpenChange={handleOpenChange}>
        <PopoverTrigger asChild>
          <button
            type="button"
            className={cn(
              "inline-flex items-center rounded-sm decoration-dotted underline-offset-4 focus-visible:ring-2 focus-visible:ring-ring",
              triggerClassName,
              // Above the button that covers the whole header of a compact row.
              "underline max-md:relative max-md:z-10 max-md:min-h-7",
            )}
          >
            {trigger}
          </button>
        </PopoverTrigger>
        <PopoverContent
          className={cn(
            "max-h-[70dvh] w-fit max-w-[calc(100vw-1.5rem)] overflow-auto p-3 text-sm [overflow-wrap:anywhere]",
            contentClassName,
          )}
        >
          {children}
        </PopoverContent>
      </Popover>
    );
  }
  return (
    <Tooltip open={open} onOpenChange={handleOpenChange}>
      <TooltipTrigger
        type="button"
        aria-expanded={open}
        onClick={() => handleOpenChange(true)}
        className={cn(
          "inline-flex cursor-default items-center whitespace-nowrap border-0 bg-transparent p-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          triggerClassName,
        )}
      >
        {trigger}
      </TooltipTrigger>
      {open && (
        <TooltipContent className={contentClassName}>{children}</TooltipContent>
      )}
    </Tooltip>
  );
}
