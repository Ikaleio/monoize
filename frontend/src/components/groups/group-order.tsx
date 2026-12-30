import type { Group } from "@/lib/api";

/** Groups as numbered chips, in the order in which routing tries them. */
export function GroupOrder({
  groups,
  limit = Infinity,
}: {
  groups: Group[];
  limit?: number;
}) {
  return (
    <div className="flex flex-wrap items-center gap-1.5 rounded-lg border bg-muted/30 p-2">
      {groups.slice(0, limit).map((group, idx) => (
        <span
          key={group.id}
          className="inline-flex h-6 max-w-full items-center gap-1.5 rounded-md border bg-card px-2 text-xs leading-none"
        >
          <span className="text-box-trim shrink-0 font-mono text-[11px] tabular-nums text-muted-foreground">
            {idx + 1}
          </span>
          <span
            className="text-box-trim max-w-[9rem] truncate py-1 font-medium"
            title={group.name}
          >
            {group.name}
          </span>
          <span className="text-box-trim shrink-0 font-mono text-[11px] tabular-nums text-muted-foreground">
            {group.billing_ratio}×
          </span>
        </span>
      ))}
      {groups.length > limit ? (
        <span className="inline-flex h-6 items-center rounded-md border bg-card px-2 font-mono text-[11px] leading-none tabular-nums text-muted-foreground">
          <span className="text-box-trim">+{groups.length - limit}</span>
        </span>
      ) : null}
    </div>
  );
}
