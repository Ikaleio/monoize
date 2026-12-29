import { useId, useState } from "react";
import { Check, ChevronsUpDown, CornerDownLeft } from "lucide-react";
import { useTranslation } from "react-i18next";
import { ModelIcon } from "@/components/ModelIcon";
import { Button } from "@/components/ui/button";
import {
  Command,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import {
  Field,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { cn } from "@/lib/utils";
import { EditorDialog } from "@/components/service/editor-dialog";
import { shortPath, type Client } from "@/lib/service";
import { CLIENTS } from "./clients";

const MAX_OPTIONS = 100;

/** A model by name. A name that is not in the list is accepted too, since a Provider may match a pattern. */
function ModelSelect({
  id,
  value,
  models,
  placeholder,
  clearLabel,
  onChange,
}: {
  id: string;
  value: string;
  models: string[];
  placeholder: string;
  /** Offers an empty choice under this name. */
  clearLabel?: string;
  onChange: (value: string) => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const query = search.trim();
  const matches = models
    .filter((model) => model.toLowerCase().includes(query.toLowerCase()))
    .slice(0, MAX_OPTIONS);
  const pick = (model: string) => {
    onChange(model);
    setSearch("");
    setOpen(false);
  };
  return (
    <Popover modal open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          id={id}
          type="button"
          variant="outline"
          role="combobox"
          aria-expanded={open}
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
              {query && !models.includes(query) && (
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

const listedByClaude = (model: string) => /claude|anthropic/i.test(model);

/** Connects a client, or changes the models of a connected one. */
export function ConnectDialog({
  open,
  client,
  models,
  onConnect,
  onClose,
}: {
  open: boolean;
  client: Client;
  models: string[];
  onConnect: (model: string, smallModel: string | null) => Promise<void>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  const { name } = CLIENTS[client.client];
  const current =
    client.connection.status === "connected" ? client.connection : null;
  const [model, setModel] = useState(current?.model ?? "");
  const [small, setSmall] = useState(current?.small_model ?? "");
  const [checked, setChecked] = useState(false);
  const claude = client.client === "claude_code";

  return (
    <EditorDialog
      open={open}
      title={
        current
          ? `${name} · ${t("clients.changeModel")}`
          : t("clients.connectTitle", { name })
      }
      description={
        current
          ? undefined
          : t("clients.fileHint", { path: shortPath(client.config_path) })
      }
      submitLabel={current ? undefined : t("clients.connect")}
      dirty={false}
      onSubmit={() => {
        setChecked(true);
        return model ? onConnect(model, claude && small ? small : null) : false;
      }}
      onClose={onClose}
    >
      <FieldGroup className="gap-4">
        <Field className="gap-2">
          <FieldLabel htmlFor={`${id}-model`}>{t("clients.model")}</FieldLabel>
          <ModelSelect
            id={`${id}-model`}
            value={model}
            models={models}
            placeholder={t("clients.chooseModel")}
            onChange={setModel}
          />
          {claude && model && !listedByClaude(model) && (
            <FieldDescription>{t("clients.listHint")}</FieldDescription>
          )}
          {checked && !model && (
            <FieldError>{t("clients.chooseModel")}</FieldError>
          )}
        </Field>
        {claude && (
          <Field className="gap-2">
            <FieldLabel htmlFor={`${id}-small`}>
              {t("clients.backgroundModel")}
            </FieldLabel>
            <ModelSelect
              id={`${id}-small`}
              value={small}
              models={models}
              placeholder={t("clients.sameModel")}
              clearLabel={t("clients.sameModel")}
              onChange={setSmall}
            />
          </Field>
        )}
      </FieldGroup>
    </EditorDialog>
  );
}
