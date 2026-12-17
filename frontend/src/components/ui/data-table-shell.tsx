import * as React from "react";
import { useTranslation } from "react-i18next";
import { Search, X } from "lucide-react";

import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";

export interface DataTableShellProps extends React.HTMLAttributes<HTMLDivElement> {
  toolbar?: React.ReactNode;
  emptyState?: React.ReactNode;
  isEmpty?: boolean;
  fillHeight?: boolean;
}

const DataTableShell = React.forwardRef<HTMLDivElement, DataTableShellProps>(
  ({ className, toolbar, emptyState, isEmpty = false, fillHeight, children, ...props }, ref) => (
    <div
      ref={ref}
      className={cn("space-y-2 md:space-y-3", fillHeight && "flex min-h-0 flex-1 flex-col", className)}
      {...props}
    >
      {toolbar ? (
        <div className="flex flex-wrap items-center justify-between gap-2 md:gap-3">{toolbar}</div>
      ) : null}
      {isEmpty && emptyState ? (
        emptyState
      ) : (
        <Card className={cn("overflow-clip", fillHeight && "flex min-h-64 flex-1 flex-col")}>{children}</Card>
      )}
    </div>
  ),
);
DataTableShell.displayName = "DataTableShell";

export interface TableToolbarSearchProps extends React.ComponentProps<typeof Input> {
  containerClassName?: string;
  icon?: React.ReactNode;
  onClear?: () => void;
}

const TableToolbarSearch = React.forwardRef<HTMLInputElement, TableToolbarSearchProps>(
  ({ className, containerClassName, icon, onClear, ...props }, ref) => {
    const { t } = useTranslation();
    return (
      <div className={cn("relative w-full sm:w-64", containerClassName)}>
        {icon !== null && (
          <span className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground">
            {icon ?? <Search className="size-4" />}
          </span>
        )}
        <Input
          ref={ref}
          className={cn("w-full", icon !== null && "pl-9", onClear && "pr-9", className)}
          {...props}
        />
        {onClear && Boolean(props.value) && (
          <button
            type="button"
            className="absolute inset-y-0 right-0 grid w-9 place-items-center rounded-md text-muted-foreground hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
            onClick={(event) => {
              onClear();
              event.currentTarget.parentElement?.querySelector("input")?.focus();
            }}
            aria-label={t("modelMarketplace.clearSearch")}
          >
            <X className="size-4" />
          </button>
        )}
      </div>
    );
  },
);
TableToolbarSearch.displayName = "TableToolbarSearch";

const VirtualTableHeaderCell = React.forwardRef<
  HTMLTableCellElement,
  React.ThHTMLAttributes<HTMLTableCellElement>
>(({ className, ...props }, ref) => (
  <th
    ref={ref}
    className={cn("h-9 px-3 text-left align-middle text-xs font-medium text-muted-foreground", className)}
    {...props}
  />
));
VirtualTableHeaderCell.displayName = "VirtualTableHeaderCell";

const VirtualTableCell = React.forwardRef<HTMLTableCellElement, React.TdHTMLAttributes<HTMLTableCellElement>>(
  ({ className, ...props }, ref) => (
    <td ref={ref} className={cn("px-3 py-2 align-middle", className)} {...props} />
  ),
);
VirtualTableCell.displayName = "VirtualTableCell";

export { DataTableShell, TableToolbarSearch, VirtualTableHeaderCell, VirtualTableCell };
