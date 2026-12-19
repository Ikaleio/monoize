import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ComponentProps,
  type PointerEvent,
  type ReactNode,
} from "react";
import { cn } from "@/lib/utils";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";

const CLOSE_DELAY_MS = 140;

export interface HoverPopoverProps {
  trigger: ReactNode;
  children: ReactNode;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  align?: ComponentProps<typeof PopoverContent>["align"];
  side?: ComponentProps<typeof PopoverContent>["side"];
  sideOffset?: ComponentProps<typeof PopoverContent>["sideOffset"];
  contentClassName?: string;
}

/**
 * Popover that opens on pointer hover (fine pointers) and pins open on click.
 * Moving the pointer into the popover content cancels the close timer so users
 * can scroll lists or click actions inside.
 */
export function HoverPopover({
  trigger,
  children,
  open: controlledOpen,
  onOpenChange,
  align = "start",
  side = "bottom",
  sideOffset = 4,
  contentClassName,
}: HoverPopoverProps) {
  const [uncontrolledOpen, setUncontrolledOpen] = useState(false);
  const open = controlledOpen ?? uncontrolledOpen;
  const pinnedRef = useRef(false);
  const hoveredRef = useRef(false);
  const closeTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const setOpen = useCallback(
    (next: boolean) => {
      if (controlledOpen === undefined) setUncontrolledOpen(next);
      onOpenChange?.(next);
    },
    [controlledOpen, onOpenChange],
  );

  const clearCloseTimer = useCallback(() => {
    if (closeTimerRef.current) {
      clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
  }, []);

  useEffect(() => clearCloseTimer, [clearCloseTimer]);

  const handlePointerEnter = useCallback(
    (event: PointerEvent) => {
      if (event.pointerType === "touch") return;
      hoveredRef.current = true;
      clearCloseTimer();
      setOpen(true);
    },
    [clearCloseTimer, setOpen],
  );

  const handlePointerLeave = useCallback(
    (event: PointerEvent) => {
      if (event.pointerType === "touch") return;
      hoveredRef.current = false;
      if (pinnedRef.current) return;
      clearCloseTimer();
      closeTimerRef.current = setTimeout(() => setOpen(false), CLOSE_DELAY_MS);
    },
    [clearCloseTimer, setOpen],
  );

  const handleOpenChange = useCallback(
    (next: boolean) => {
      clearCloseTimer();
      if (!next && hoveredRef.current && !pinnedRef.current) {
        // Clicking while hover-opened pins the popover open instead of closing it.
        pinnedRef.current = true;
        setOpen(true);
        return;
      }
      pinnedRef.current = next;
      setOpen(next);
    },
    [clearCloseTimer, setOpen],
  );

  return (
    <Popover open={open} onOpenChange={handleOpenChange}>
      <PopoverTrigger asChild>
        <span
          className="inline-flex max-w-full"
          onPointerEnter={handlePointerEnter}
          onPointerLeave={handlePointerLeave}
          onClick={(event) => event.stopPropagation()}
        >
          {trigger}
        </span>
      </PopoverTrigger>
      <PopoverContent
        align={align}
        side={side}
        sideOffset={sideOffset}
        collisionPadding={12}
        className={cn("max-w-[calc(100vw-1.5rem)]", contentClassName)}
        onOpenAutoFocus={(event) => {
          if (!pinnedRef.current) event.preventDefault();
        }}
        onPointerEnter={handlePointerEnter}
        onPointerLeave={handlePointerLeave}
      >
        {children}
      </PopoverContent>
    </Popover>
  );
}
