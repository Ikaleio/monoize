import {
  useId,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { Virtuoso, type VirtuosoHandle } from "react-virtuoso";
import { Check, Search } from "lucide-react";
import { EmptyState } from "@/components/ui/empty-state";
import { Input } from "@/components/ui/input";
import { cn } from "@/lib/utils";

interface Choice {
  value: string;
  section?: string;
  label: string;
}

interface ChoiceListProps<T> {
  options: T[];
  value: string;
  onSelect: (value: string) => void;
  search: string;
  onSearch: (query: string) => void;
  placeholder: string;
  empty: string;
  emptyDescription?: string;
  tabs?: ReactNode;
  listKey?: string;
  startIndex?: number;
  render: (option: T) => ReactNode;
}

function ChoiceRow({
  option,
  id,
  selected,
  active,
  onSelect,
  children,
}: {
  option: Choice;
  id: string;
  selected: boolean;
  active: boolean;
  onSelect: (value: string) => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      role="option"
      tabIndex={-1}
      id={id}
      aria-selected={selected}
      title={option.label}
      onClick={() => onSelect(option.value)}
      className={cn(
        "flex min-h-10 w-full items-center gap-2 rounded-md border border-transparent px-2.5 py-1.5 text-left text-sm hover:bg-muted",
        active && "bg-muted",
        selected && "border-primary bg-primary/5",
      )}
    >
      <div className="min-w-0 flex-1">{children}</div>
      {selected && (
        <Check className="size-4 shrink-0 text-primary" aria-hidden />
      )}
    </button>
  );
}

/** Keep focus on the search box so a virtualized option can scroll out of view. */
export function ChoiceList<T extends Choice>({
  options,
  value,
  onSelect,
  search,
  onSearch,
  placeholder,
  empty,
  emptyDescription,
  tabs,
  listKey,
  startIndex,
  render,
}: ChoiceListProps<T>) {
  const listId = useId();
  const list = useRef<VirtuosoHandle>(null);
  const selectedIndex = Math.max(
    0,
    options.findIndex((option) => option.value === value),
  );
  const [cursorState, setCursorState] = useState<{
    key: string | undefined;
    index: number;
  }>(() => ({ key: listKey, index: selectedIndex }));
  const cursor =
    cursorState.key === listKey ? cursorState.index : selectedIndex;
  const active = Math.min(cursor, options.length - 1);
  const [searching, setSearching] = useState(false);

  function handleKey(event: KeyboardEvent<HTMLInputElement>) {
    if (!options.length || event.nativeEvent.isComposing) return;
    if (event.key === "Enter") {
      event.preventDefault();
      onSelect(options[active].value);
      return;
    }
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    const delta = event.key === "ArrowUp" ? -1 : 1;
    const index = (active + delta + options.length) % options.length;
    setCursorState({ key: listKey, index });
    list.current?.scrollIntoView({ index });
  }

  return (
    <>
      <div className="flex items-center gap-2 border-b px-3 py-2">
        <Search className="size-4 shrink-0 text-muted-foreground" aria-hidden />
        <Input
          role="combobox"
          aria-expanded
          aria-controls={listId}
          aria-activedescendant={
            searching && active >= 0 ? `${listId}-${active}` : undefined
          }
          aria-label={placeholder}
          placeholder={placeholder}
          autoComplete="off"
          className="h-8 border-0 bg-transparent p-0 text-base shadow-none focus-visible:ring-0 md:text-sm"
          value={search}
          onKeyDown={handleKey}
          onFocus={() => setSearching(true)}
          onBlur={() => setSearching(false)}
          onChange={(event) => {
            onSearch(event.target.value);
            setCursorState({ key: listKey, index: 0 });
            list.current?.scrollTo({ top: 0 });
          }}
        />
      </div>
      {tabs}
      <div
        id={listId}
        role="listbox"
        aria-label={placeholder}
        className="min-h-0 flex-1 p-1.5"
      >
        {options.length === 0 ? (
          <EmptyState
            variant="inline"
            title={empty}
            description={emptyDescription}
            className="py-4"
          />
        ) : (
          <Virtuoso
            key={listKey}
            ref={list}
            data={options}
            className="overscroll-contain scrollbar-gutter-stable"
            initialTopMostItemIndex={startIndex ?? active}
            computeItemKey={(_, option) => option.value}
            itemContent={(index, option) => (
              <div className="pb-1">
                {!tabs &&
                  option.section &&
                  option.section !== options[index - 1]?.section && (
                    <p className="px-2 py-1.5 text-xs font-medium text-muted-foreground">
                      {option.section}
                    </p>
                  )}
                <ChoiceRow
                  option={option}
                  id={`${listId}-${index}`}
                  selected={option.value === value}
                  active={searching && index === active}
                  onSelect={onSelect}
                >
                  {render(option)}
                </ChoiceRow>
              </div>
            )}
          />
        )}
      </div>
    </>
  );
}
