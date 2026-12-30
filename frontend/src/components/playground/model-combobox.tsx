import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { CornerDownLeft } from "lucide-react";
import { ModelBadge } from "@/components/ModelBadge";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Skeleton } from "@/components/ui/skeleton";
import { ChoiceList } from "./choice-list";
import { classifyModels } from "./auth";
import type { ModelTarget } from "./prefs";
import type {
  PlaygroundModel,
  PlaygroundRouting,
} from "./use-playground-routing";

interface ModelOption {
  value: string;
  label: string;
  section?: string;
  record?: PlaygroundModel;
}

interface ModelComboboxProps {
  value: string;
  source: string;
  routing: PlaygroundRouting;
  imagesFirst: boolean;
  onChooseSource?: () => void;
  onChange: (model: ModelTarget) => void;
}

function ModelLabel({ option }: { option: ModelOption }) {
  const { t } = useTranslation();
  const model = option.record;
  if (!model)
    return (
      <span className="flex items-center gap-2">
        <CornerDownLeft className="size-4 shrink-0" />
        <span className="truncate">{option.label}</span>
      </span>
    );
  return (
    <div className="flex min-w-0 items-center gap-1">
      <ModelBadge
        model={model.id}
        provider={model.vendor}
        className="min-w-0 shrink px-0 text-sm hover:bg-transparent"
      />
      {model.kind === "mixed" && (
        <Badge
          variant="outline"
          className="ml-auto shrink-0 text-xs text-muted-foreground"
        >
          {t("playground.mixed")}
        </Badge>
      )}
    </div>
  );
}

function filterModelOptions(
  records: PlaygroundModel[],
  search: string,
  imagesFirst: boolean,
  t: (key: string, params?: Record<string, string>) => string,
): ModelOption[] {
  const name = search.trim();
  const query = name.toLowerCase();
  const images: ModelOption[] = [];
  const chat: ModelOption[] = [];
  let exact = false;
  for (const record of records) {
    const { id, kind } = record;
    if (query && !id.toLowerCase().includes(query)) continue;
    if (name === id) exact = true;
    const list = kind === "chat" ? chat : images;
    list.push({
      value: id,
      label: id,
      section: t(
        kind === "chat" ? "playground.chatModels" : "playground.imageModels",
      ),
      record,
    });
  }
  const list = imagesFirst ? images.concat(chat) : chat.concat(images);
  if (name && !exact)
    list.push({
      value: name,
      label: t("playground.useCustomModel", { id: name }),
    });
  return list;
}

export function ModelCombobox({
  value,
  source,
  routing,
  imagesFirst,
  onChooseSource,
  onChange,
}: ModelComboboxProps) {
  const { t } = useTranslation();
  const [search, setSearch] = useState("");
  const [customError, setCustomError] = useState("");
  const [pending, setPending] = useState(false);
  const classification = useRef<AbortController | null>(null);
  useEffect(() => () => classification.current?.abort(), []);
  const options = useMemo(
    () => filterModelOptions(routing.records, search, imagesFirst, t),
    [routing.records, search, imagesFirst, t],
  );

  async function select(id: string) {
    const known = routing.records.find((record) => record.id === id);
    if (known) return onChange(known);
    setPending(true);
    const controller = new AbortController();
    classification.current = controller;
    try {
      const [record] = await classifyModels([id], source, controller.signal);
      if (controller.signal.aborted) return;
      onChange(record ?? { id, kind: "chat", image_input: null });
    } catch (error) {
      if (controller.signal.aborted) return;
      setCustomError(
        error instanceof Error ? error.message : t("common.loadFailed"),
      );
    } finally {
      if (!controller.signal.aborted) setPending(false);
    }
  }

  if (routing.loading)
    return (
      <div className="space-y-3 p-4">
        <Skeleton className="h-8" />
        <Skeleton className="h-8 w-3/4" />
        <Skeleton className="h-8 w-4/5" />
      </div>
    );
  if (routing.error)
    return (
      <div
        role="alert"
        className="m-3 flex flex-wrap items-center gap-3 rounded-md border border-error-border bg-error-soft p-3 text-sm text-error-foreground"
      >
        <span className="min-w-0 flex-1 break-words">{routing.error}</span>
        {routing.sources.unavailable && onChooseSource && (
          <Button variant="outline" size="sm" onClick={onChooseSource}>
            {t("playground.chooseSource")}
          </Button>
        )}
        {routing.retry && (
          <Button
            variant="outline"
            size="sm"
            disabled={routing.retrying}
            onClick={() => void routing.retry?.().catch(() => {})}
          >
            {t("common.retry")}
          </Button>
        )}
      </div>
    );
  return (
    <>
      <ChoiceList
        options={options}
        value={value}
        onSelect={(id) => {
          if (!pending) void select(id);
        }}
        search={search}
        onSearch={(name) => {
          setSearch(name);
          setCustomError("");
        }}
        placeholder={t("playground.searchModels")}
        empty={t("playground.noModels")}
        emptyDescription={t("playground.noModelsCustomHint")}
        startIndex={imagesFirst ? 0 : undefined}
        render={(option) => <ModelLabel option={option} />}
      />
      {customError && (
        <p role="alert" className="px-3 py-2 text-sm text-error-foreground">
          {customError}
        </p>
      )}
      {pending && <Skeleton className="mx-3 mb-3 h-6" />}
    </>
  );
}
