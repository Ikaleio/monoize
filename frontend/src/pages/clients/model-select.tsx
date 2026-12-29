import { useState } from "react";
import { Check, ChevronsUpDown, CornerDownLeft } from "lucide-react";
import { useTranslation } from "react-i18next";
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
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { cn } from "@/lib/utils";

const MAX_OPTIONS = 100;

/** A model by name. A name that is not in the list is accepted too, since a Provider may match a pattern, unless `offeredOnly` is set. */
export function ModelSelect({
  id,
  value,
  models,
  placeholder,
  clearLabel,
  offeredOnly,
  disabled,
  invalid,
  onChange,
}: {
  id: string;
  value: string;
  models: string[];
  placeholder: string;
  /** Offers an empty choice under this name. */
  clearLabel?: string;
  offeredOnly?: boolean;
  disabled?: boolean;
  invalid?: boolean;
  onChange: (value: string) => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const query = search.trim();
  const matches = models
    .filter((model) => model.toLowerCase().includes(query.toLowerCase()))
    .slice(0, MAX_OPTIONS);
  const changeOpen = (next: boolean) => {
    setSearch("");
    setOpen(next);
  };
  const pick = (model: string) => {
    onChange(model);
    changeOpen(false);
  };
  return (
    <Popover modal open={open} onOpenChange={changeOpen}>
      <PopoverTrigger asChild>
        <Button
          id={id}
          type="button"
          variant="outline"
          role="combobox"
          aria-expanded={open}
          aria-invalid={invalid || undefined}
          disabled={disabled}
          className="h-9 w-full justify-between gap-2 px-3 font-normal"
        >
          {value ? (
            <span className="flex min-w-0 items-center gap-2 font-mono">
              <ModelIcon model={value} className="size-4 shrink-0" />
              <span className="truncate">{value}</span>
            </span>
          ) : (
            <span className="truncate text-muted-foreground">
              {placeholder}
            </span>
          )}
          <ChevronsUpDown
            className="size-4 shrink-0 text-muted-foreground"
            aria-hidden="true"
          />
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        className="w-[var(--radix-popover-trigger-width)] p-0"
      >
        <Command shouldFilter={false}>
          <CommandInput
            placeholder={t("clients.search")}
            value={search}
            onValueChange={setSearch}
          />
          <CommandList>
            <CommandEmpty>{t("modelSelect.noMatch")}</CommandEmpty>
            <CommandGroup>
              {clearLabel && !query && (
                <CommandItem value=" " onSelect={() => pick("")}>
                  <span className="flex-1 truncate">{clearLabel}</span>
                  <Check className={cn(value && "opacity-0")} />
                </CommandItem>
              )}
              {matches.map((model) => (
                <CommandItem
                  key={model}
                  value={model}
                  onSelect={() => pick(model)}
                >
                  <ModelIcon model={model} />
                  <span className="min-w-0 flex-1 truncate font-mono">
                    {model}
                  </span>
                  <Check className={cn(model !== value && "opacity-0")} />
                </CommandItem>
              ))}
              {query && !offeredOnly && !models.includes(query) && (
                <CommandItem
                  value={`custom:${query}`}
                  onSelect={() => pick(query)}
                >
                  <CornerDownLeft />
                  <span className="min-w-0 flex-1 truncate font-mono">
                    {query}
                  </span>
                </CommandItem>
              )}
            </CommandGroup>
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}
