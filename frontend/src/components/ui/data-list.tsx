import * as React from "react";
import { Slot } from "@radix-ui/react-slot";
import { ChevronDown } from "lucide-react";
import { useMediaQuery } from "@/hooks/use-media-query";

import { cn } from "@/lib/utils";

/*
 * Responsive list (frontend-design-system.spec.md §6.1). Layout follows the
 * list's own width through container queries, so one markup serves the stacked
 * narrow layout and the aligned wide layout. Wide mode starts at 56rem. The
 * middle range is bounded on both sides so that it never depends on the order
 * Tailwind emits the two arbitrary container variants.
 */

type DataListAlign = "start" | "end";
const CompactList = React.createContext(false);

interface DataListProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Wide-mode `grid-template-columns` value shared by the header and every row. */
  columns: string;
  /** Wide-mode rows use `py-1.5`; only for lists whose wide-mode cells are one line each (DS22g). */
  dense?: boolean;
}

const DataList = React.forwardRef<HTMLDivElement, DataListProps>(
  ({ className, columns, dense = false, style, ...props }, ref) => {
    const compact = useMediaQuery("(max-width: 767px)");
    return (
      <CompactList.Provider value={compact}>
        <div
          ref={ref}
          className={cn("min-w-0 [container-type:inline-size]", className)}
          style={
            {
              ...style,
              "--data-list-columns": columns,
              ...(dense ? { "--data-list-row-py": "0.375rem" } : null),
            } as React.CSSProperties
          }
          {...props}
        />
      </CompactList.Provider>
    );
  },
);
DataList.displayName = "DataList";

interface DataListDetailsProps {
  title: React.ReactNode;
  subtitle?: React.ReactNode;
  value?: React.ReactNode;
  leading?: React.ReactNode;
  trailing?: React.ReactNode;
  children: React.ReactNode;
}

/** Show a phone-sized summary with optional independent controls; render the original grid on larger screens. */
function DataListDetails({ title, subtitle, value, leading, trailing, children }: DataListDetailsProps) {
  const compact = React.useContext(CompactList);
  const [open, setOpen] = React.useState(false);
  if (!compact) return children;
  return (
    <>
      <div data-list-summary="" className="col-span-full flex min-w-0 items-center gap-2">
        {leading}
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
          className="flex min-h-12 min-w-0 flex-1 items-center gap-2 rounded-sm text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
        >
          <span className="flex min-w-0 flex-1 flex-col gap-1">
            <span className={cn("font-medium", open ? "[overflow-wrap:anywhere]" : "truncate")}>{title}</span>
            {subtitle != null && (
              <span
                className={cn(
                  "text-xs tabular-nums text-muted-foreground",
                  open ? "[overflow-wrap:anywhere]" : "truncate",
                )}
              >
                {subtitle}
              </span>
            )}
          </span>
          {value != null && <span className="max-w-[45%] truncate text-right tabular-nums">{value}</span>}
          <ChevronDown
            aria-hidden
            className={cn("size-4 shrink-0 text-muted-foreground", open && "rotate-180")}
          />
        </button>
        {trailing}
      </div>
      {open && <div className="col-span-full grid min-w-0 gap-2 border-t pb-1 pt-2">{children}</div>}
    </>
  );
}

const DataListHeader = React.forwardRef<HTMLDivElement, React.HTMLAttributes<HTMLDivElement>>(
  ({ className, ...props }, ref) => (
    <div
      ref={ref}
      aria-hidden="true"
      className={cn(
        "sticky top-0 z-10 hidden h-9 items-center gap-x-4 border-b bg-card px-4 text-xs font-medium text-muted-foreground",
        "[@container(min-width:56rem)]:grid [@container(min-width:56rem)]:grid-cols-[var(--data-list-columns)]",
        className,
      )}
      {...props}
    />
  ),
);
DataListHeader.displayName = "DataListHeader";

interface DataListHeadProps extends React.HTMLAttributes<HTMLDivElement> {
  align?: DataListAlign;
}

const DataListHead = React.forwardRef<HTMLDivElement, DataListHeadProps>(
  ({ className, align = "start", ...props }, ref) => (
    <div
      ref={ref}
      className={cn("min-w-0 truncate", align === "end" ? "text-end" : "text-start", className)}
      {...props}
    />
  ),
);
DataListHead.displayName = "DataListHead";

const DataListBody = React.forwardRef<HTMLUListElement, React.HTMLAttributes<HTMLUListElement>>(
  ({ className, ...props }, ref) => <ul ref={ref} className={cn("divide-y", className)} {...props} />,
);
DataListBody.displayName = "DataListBody";

interface DataListRowProps extends React.LiHTMLAttributes<HTMLLIElement> {
  asChild?: boolean;
}

const DataListRow = React.forwardRef<HTMLLIElement, DataListRowProps>(
  ({ className, asChild = false, ...props }, ref) => {
    const Comp = asChild ? Slot : "li";
    return (
      <Comp
        ref={ref}
        className={cn(
          "grid items-center gap-x-6 gap-y-2 px-4 py-3 text-sm transition-colors hover:bg-muted/50",
          "has-[[data-list-summary]]:block has-[[data-list-summary]]:px-3 has-[[data-list-summary]]:py-1",
          "[@container(min-width:36rem)_and_(max-width:55.99rem)]:grid-cols-2",
          "[@container(min-width:56rem)]:grid-cols-[var(--data-list-columns)] [@container(min-width:56rem)]:gap-x-4 [@container(min-width:56rem)]:py-[var(--data-list-row-py,0.75rem)]",
          className,
        )}
        {...props}
      />
    );
  },
);
DataListRow.displayName = "DataListRow";

const PRIMARY_CELL =
  "order-first col-span-full [@container(min-width:56rem)]:order-none [@container(min-width:56rem)]:col-auto";

interface DataListCellProps extends React.HTMLAttributes<HTMLDivElement> {
  /** Visible before the value below wide mode; visually hidden in wide mode. */
  label?: React.ReactNode;
  align?: DataListAlign;
  /** Spans the full row and renders first below wide mode. Use for the identity cell. */
  primary?: boolean;
}

const DataListCell = React.forwardRef<HTMLDivElement, DataListCellProps>(
  ({ className, label, align = "start", primary = false, children, ...props }, ref) => {
    const wideAlign =
      align === "end" ? "[@container(min-width:56rem)]:text-end" : "[@container(min-width:56rem)]:text-start";
    if (label == null) {
      return (
        <div ref={ref} className={cn("min-w-0", primary && PRIMARY_CELL, wideAlign, className)} {...props}>
          {children}
        </div>
      );
    }
    return (
      <div
        ref={ref}
        className={cn(
          "flex min-w-0 items-center justify-between gap-3 [@container(min-width:56rem)]:block",
          primary && PRIMARY_CELL,
          className,
        )}
        {...props}
      >
        <span className="shrink-0 text-muted-foreground [@container(min-width:56rem)]:sr-only">{label}</span>
        <div className={cn("min-w-0 text-end", wideAlign)}>{children}</div>
      </div>
    );
  },
);
DataListCell.displayName = "DataListCell";

const DataListActions = React.forwardRef<HTMLDivElement, React.HTMLAttributes<HTMLDivElement>>(
  ({ className, ...props }, ref) => (
    <div
      ref={ref}
      className={cn(
        "order-last col-span-full flex min-w-0 items-center justify-end gap-1 [@container(min-width:56rem)]:order-none [@container(min-width:56rem)]:col-auto",
        className,
      )}
      {...props}
    />
  ),
);
DataListActions.displayName = "DataListActions";

export {
  DataList,
  DataListHeader,
  DataListHead,
  DataListBody,
  DataListRow,
  DataListCell,
  DataListDetails,
  DataListActions,
  type DataListAlign,
};
