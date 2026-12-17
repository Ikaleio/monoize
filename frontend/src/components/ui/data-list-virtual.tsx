/* eslint-disable react-refresh/only-export-components */
import type { ReactNode, Ref } from "react";
import { Virtuoso, type ContextProp, type ItemProps, type ListProps } from "react-virtuoso";

import { DataList, DataListBody, DataListHeader, DataListRow } from "@/components/ui/data-list";

export interface VirtualDataListContext {
  /** Accessible name of the virtualized list. */
  label: string;
}

// Virtuoso types its list ref as a div; it only reads HTMLElement geometry through it.
function VirtualDataListBody({ ref, context, ...props }: ListProps & ContextProp<VirtualDataListContext>) {
  return <DataListBody {...props} ref={ref as Ref<HTMLUListElement>} aria-label={context.label} />;
}

// Forward only DOM-safe props so Virtuoso's `item` never reaches the <li>.
function VirtualDataListRow(props: ItemProps<unknown>) {
  return (
    <DataListRow
      style={props.style}
      data-index={props["data-index"]}
      data-item-index={props["data-item-index"]}
      data-known-size={props["data-known-size"]}
    >
      {props.children}
    </DataListRow>
  );
}

/** `Virtuoso` components that render a virtualized list through the DataList primitives (DS22k). */
export const virtualDataListComponents = { List: VirtualDataListBody, Item: VirtualDataListRow };

interface VirtualDataListProps<T> {
  columns: string;
  label: string;
  header: ReactNode;
  data: readonly T[];
  itemKey: (item: T) => string;
  children: (item: T) => ReactNode;
}

/** Keep the header and toolbar outside the viewport that recycles variable-height rows. */
export function VirtualDataList<T>({ columns, label, header, data, itemKey, children }: VirtualDataListProps<T>) {
  return (
    <DataList columns={columns} className="flex min-h-0 flex-1 flex-col">
      <DataListHeader className="shrink-0">{header}</DataListHeader>
      <Virtuoso
        className="min-h-0 flex-1"
        data={data}
        context={{ label }}
        components={virtualDataListComponents}
        computeItemKey={(_, item) => itemKey(item)}
        itemContent={(_, item) => children(item)}
        overscan={128}
      />
    </DataList>
  );
}
