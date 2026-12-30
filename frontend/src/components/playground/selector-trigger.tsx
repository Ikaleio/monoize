import { forwardRef, type ComponentProps, type ReactNode } from "react";
import { ChevronDown } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

export const SelectorTrigger = forwardRef<
  HTMLButtonElement,
  ComponentProps<typeof Button> & { icon: ReactNode }
>(({ icon, children, className, ...props }, ref) => (
  <Button
    ref={ref}
    type="button"
    variant="ghost"
    size="sm"
    className={cn(
      "h-9 min-w-0 gap-1.5 px-2 text-sm text-muted-foreground hover:text-foreground",
      className,
    )}
    {...props}
  >
    {icon}
    {typeof children === "string" ? (
      <span className="min-w-0 truncate">{children}</span>
    ) : (
      children
    )}
    <ChevronDown className="opacity-60" aria-hidden="true" />
  </Button>
));
SelectorTrigger.displayName = "SelectorTrigger";
