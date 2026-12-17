import { useTranslation } from "react-i18next";
import { useMemo, useRef, useState } from "react";
import { Check, KeyRound, Layers3, X } from "lucide-react";
import { SelectorTrigger } from "@/components/playground/selector-trigger";
import { ModelIcon } from "@/components/ModelIcon";
import { Button } from "@/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";

const batchSize = 100;

interface SearchPickerProps {
  name: string;
  kind: "model" | "key";
  value: string | undefined;
  labels?: Map<string, string>;
  options: string[];
  set: (value: string | undefined) => void;
  allowAll?: boolean;
}

export function SearchPicker({ name, kind, value, options, set, labels, allowAll = false }: SearchPickerProps) {
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const [limit, setLimit] = useState(batchSize);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const { t } = useTranslation("translation", { keyPrefix: "usageHome" });
  const all = t(kind === "model" ? "allModels" : "allKeys");
  const model = kind === "model";
  const Icon = model ? Layers3 : KeyRound;
  const placeholder = t(model ? "searchModel" : "searchKey");
  const query = search.trim().toLowerCase();
  const matches = useMemo(() => {
    if (!query) return options;
    const terms = query.split(/\s+/);
    return options.filter((option) => {
      const text = (labels?.get(option) ?? option).toLowerCase();
      return terms.every((term) => text.includes(term));
    });
  }, [options, query, labels]);

  function updateSearch(text: string) {
    setSearch(text);
    setLimit(batchSize);
    if (list.current) list.current.scrollTop = 0;
  }

  function changeOpen(next: boolean) {
    setOpen(next);
    if (!next) updateSearch("");
  }

  function select(option: string) {
    set(option);
    changeOpen(false);
  }

  return (
    <Popover open={open} onOpenChange={changeOpen}>
      <PopoverTrigger asChild>
        <SelectorTrigger
          variant="outline"
          role="combobox"
          aria-label={name}
          title={value == null ? all : (labels?.get(value) ?? value)}
          className={`gap-2 px-3 text-foreground ${allowAll ? "justify-start" : "font-mono"}`}
          icon={
            model && value != null ? (
              <ModelIcon model={value} className="size-4 shrink-0" />
            ) : (
              <Icon aria-hidden="true" />
            )
          }
        >
          {value == null ? all : (labels?.get(value) ?? value)}
        </SelectorTrigger>
      </PopoverTrigger>
      <PopoverContent align="start" collisionPadding={12} className="w-[min(20rem,calc(100vw-1.5rem))] p-0">
        <Command label={name} shouldFilter={false}>
          <div className="relative">
            <CommandInput
              ref={input}
              value={search}
              onValueChange={updateSearch}
              placeholder={placeholder}
              className="pr-8"
            />
            {search && (
              <Button
                type="button"
                variant="ghost"
                size="icon"
                aria-label={t("clear")}
                className="absolute right-1 top-1/2 size-8 -translate-y-1/2"
                onClick={() => {
                  updateSearch("");
                  input.current?.focus();
                }}
              >
                <X />
              </Button>
            )}
          </div>
          <CommandList
            ref={list}
            className="max-h-[min(19rem,calc(var(--radix-popover-content-available-height)-3rem))] overscroll-contain"
            onScroll={(event) => {
              const el = event.currentTarget;
              if (limit < matches.length && el.scrollHeight - el.scrollTop - el.clientHeight < 80)
                setLimit(limit + batchSize);
            }}
          >
            <CommandEmpty>{t(model ? "noModel" : "noKey")}</CommandEmpty>
            {allowAll && !query && (
              <CommandGroup className="border-b">
                <CommandItem
                  value="all"
                  onSelect={() => {
                    set(undefined);
                    changeOpen(false);
                  }}
                  className="min-h-10 sm:min-h-9"
                >
                  <span className="flex-1 font-medium">{all}</span>
                  <span className="text-xs tabular-nums text-muted-foreground">{options.length}</span>
                  <Check className={value === undefined ? "text-primary" : "invisible"} />
                </CommandItem>
              </CommandGroup>
            )}
            {matches.length > 0 && (
              <CommandGroup>
                {matches.slice(0, limit).map((option) => (
                  <CommandItem
                    key={option}
                    value={`id:${option}`}
                    onSelect={() => select(option)}
                    className="min-h-10 sm:min-h-9"
                  >
                    {model && <ModelIcon model={option} className="size-4 shrink-0" />}
                    <span className={`min-w-0 flex-1 break-all ${model ? "font-mono" : ""}`}>
                      {labels?.get(option) ?? option}
                    </span>
                    <Check className={value === option ? "text-primary" : "invisible"} />
                  </CommandItem>
                ))}
              </CommandGroup>
            )}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
