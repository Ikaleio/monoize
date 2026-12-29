import type { HTMLAttributes, ReactNode } from "react";
import { cn } from "@/lib/utils";

/** A table laid out as a grid, in the look of the Providers table. `columns` is a grid template. */
export function TableHeader({
  columns,
  children,
}: {
  columns: string;
  children: ReactNode;
}) {
  return (
    <div
      role="row"
      style={{ gridTemplateColumns: columns }}
      className="grid items-center gap-x-4 border-b bg-muted/40 px-4 py-2 text-xs font-medium text-muted-foreground"
    >
      {children}
    </div>
  );
}

export function HeaderCell({
  align,
  children,
}: {
  align?: "end";
  children: ReactNode;
}) {
  return (
    <span
      role="columnheader"
      className={align === "end" ? "text-right" : undefined}
    >
      {children}
    </span>
  );
}

export function TableRow({
  columns,
  detail,
  className,
  children,
  ...props
}: HTMLAttributes<HTMLDivElement> & {
  columns: string;
  /** A second line under the whole row, for a problem that needs a sentence. */
  detail?: ReactNode;
}) {
  return (
    <div
      className={cn(
        "border-b bg-card transition-colors last:border-b-0",
        className,
      )}
      {...props}
    >
      <div className="transition-colors hover:bg-muted/30">
        <div
          role="row"
          style={{ gridTemplateColumns: columns }}
          className="grid min-h-16 items-center gap-x-4 px-4 py-2.5"
        >
          {children}
        </div>
        {detail && <div className="-mt-1.5 px-4 pb-3 text-xs">{detail}</div>}
      </div>
    </div>
  );
}

/** The identity of a row: its name, and one quiet fact below. */
export function NameCell({
  name,
  detail,
  typed = false,
}: {
  name: string;
  detail?: string;
  /** The user wrote these names, so they can hold any character. */
  typed?: boolean;
}) {
  return (
    <div role="cell" className={cn("min-w-0", typed && "font-typed")}>
      <p
        title={name}
        className="truncate text-sm font-semibold leading-6 tracking-tight"
      >
        {name}
      </p>
      {detail && (
        <p
          title={detail}
          className="mt-0.5 truncate text-xs text-muted-foreground"
        >
          {detail}
        </p>
      )}
    </div>
  );
}

/** Holds the place of an action a row does not have, so that the others stay in their columns. */
export const NoAction = () => (
  <span className="size-9 shrink-0" aria-hidden="true" />
);
