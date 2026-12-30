import { useEffect, useRef, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import {
  ArrowLeft,
  ChevronRight,
  ImageIcon,
  Pin,
  TriangleAlert,
} from "lucide-react";
import { ModelIcon } from "@/components/ModelIcon";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import {
  Sheet,
  SheetContent,
  SheetTitle,
  SheetTrigger,
} from "@/components/ui/sheet";
import { useMediaQuery } from "@/hooks/use-media-query";
import { cn } from "@/lib/utils";
import { ModelCombobox } from "./model-combobox";
import { SelectorTrigger } from "./selector-trigger";
import { SourceSelector } from "./source-selector";
import type { ModelTarget } from "./prefs";
import type { PlaygroundSession } from "./session";
import type { TargetPanel } from "./use-target-panel";
import type { PlaygroundRouting } from "./use-playground-routing";

export interface TargetProps {
  session: PlaygroundSession;
  routing: PlaygroundRouting;
  panel: TargetPanel;
  messageField: RefObject<HTMLTextAreaElement | null>;
}

function focusMessage(field: TargetProps["messageField"]) {
  if (window.matchMedia("(pointer: fine)").matches)
    field.current?.focus({ preventScroll: true });
}

function sourceDisplayName(
  routing: PlaygroundRouting,
  t: (key: string) => string,
) {
  return (
    routing.sources.selected?.label ??
    t(routing.sources.loading ? "common.loading" : "playground.unavailable")
  );
}

function useTargetChip({ session, routing }: TargetProps) {
  const { t } = useTranslation();
  const {
    prefs: { source, model },
  } = session.snapshot();
  const { selected } = routing.sources;
  const pinned = source.startsWith("channel:");
  const sourceName = sourceDisplayName(routing, t);
  const fullName = pinned
    ? [selected?.detail, sourceName].filter(Boolean).join(" / ")
    : sourceName;
  const info = pinned ? t("playground.pinned", { source: fullName }) : fullName;
  const name = model.id || t("playground.selectModel");
  const title = [
    name,
    info,
    selected?.disabledChannel ? t("common.disabled") : null,
    routing.error,
  ]
    .filter(Boolean)
    .join(" · ");
  const vendor = routing.records.find(
    (record) => record.id === model.id,
  )?.vendor;
  const icon = routing.error ? (
    <TriangleAlert className="text-warning-foreground" />
  ) : model.kind === "image" ? (
    <ImageIcon />
  ) : (
    <ModelIcon
      model={model.id || "model"}
      provider={vendor}
      className="size-4 shrink-0"
    />
  );
  return (
    <SelectorTrigger
      aria-label={title}
      title={title}
      icon={
        pinned ? (
          <>
            <Pin />
            {model.kind === "image" || routing.error ? icon : null}
          </>
        ) : (
          icon
        )
      }
      className={cn(
        "h-10 w-fit min-w-0 shrink text-foreground md:h-9",
        pinned &&
          "border border-primary/40 bg-primary/10 text-primary hover:bg-primary/15 hover:text-primary",
      )}
    >
      <span className="flex min-w-0 items-baseline gap-1.5 overflow-hidden">
        <span
          className={cn(
            "min-w-0 truncate",
            model.id ? "font-mono" : "text-muted-foreground",
          )}
        >
          {name}
        </span>
        {source !== "auto" && (
          <span className="min-w-0 max-w-[45%] shrink-0 truncate font-normal text-muted-foreground">
            {sourceName}
          </span>
        )}
      </span>
    </SelectorTrigger>
  );
}

function useMobileDepthFocus(mobile: boolean, depth: TargetPanel["depth"]) {
  const root = useRef<HTMLDivElement>(null);
  const prevDepth = useRef(depth);
  useEffect(() => {
    const previous = prevDepth.current;
    prevDepth.current = depth;
    if (!mobile || previous === 0 || depth === 0 || previous === depth) return;
    if (!window.matchMedia("(pointer: fine)").matches) return;
    const container = root.current;
    if (!container) return;
    const next =
      container.querySelector<HTMLElement>("input[role=combobox]") ??
      container.querySelector<HTMLElement>("button:not([disabled])");
    next?.focus({ preventScroll: true });
  }, [mobile, depth]);
  return root;
}

function TargetLists({
  session,
  routing,
  panel,
  mobile = false,
  onPick,
}: TargetProps & { mobile?: boolean; onPick: () => void }) {
  const { prefs } = session.snapshot();
  const { t } = useTranslation();
  const pending = useRef<string | null>(null);
  const mobileRoot = useMobileDepthFocus(mobile, panel.depth);
  const showSources = mobile && panel.depth === 2;
  const sourceName = sourceDisplayName(routing, t);

  function choose(model: ModelTarget) {
    session.chooseModel(model);
    onPick();
  }
  useEffect(() => {
    if (
      pending.current !== prefs.source ||
      showSources ||
      routing.loading ||
      routing.retrying
    )
      return;
    pending.current = null;
    if (!routing.error && routing.records.length === 1) {
      session.chooseModel(routing.records[0]);
      onPick();
    }
  }, [prefs.source, showSources, routing, session, onPick]);

  const sources = (
    <SourceSelector
      value={prefs.source}
      sources={routing.sources}
      onChange={(value) => {
        if (mobile) {
          pending.current = value;
          panel.back();
        }
        session.setPref("source", value);
      }}
    />
  );
  const models = (
    <ModelCombobox
      key={prefs.source}
      source={prefs.source}
      value={prefs.model.id}
      routing={routing}
      imagesFirst={panel.startAtImages}
      onChooseSource={mobile ? panel.sources : undefined}
      onChange={choose}
    />
  );
  if (!mobile)
    return (
      <div className="flex h-full min-h-0 divide-x">
        <div className="flex min-h-0 w-[46%] min-w-0 flex-col">{sources}</div>
        <div
          data-playground-models
          className="flex min-h-0 min-w-0 flex-1 flex-col"
        >
          {models}
        </div>
      </div>
    );
  return (
    <div ref={mobileRoot} className="flex h-full min-h-0 flex-col">
      <div className="flex h-14 shrink-0 items-center gap-2 border-b px-3 pr-14">
        {showSources && (
          <Button
            size="icon"
            variant="ghost"
            onClick={panel.back}
            aria-label={t("playground.back")}
          >
            <ArrowLeft />
          </Button>
        )}
        <SheetTitle className="shrink-0 text-base">
          {t(
            showSources ? "playground.chooseSource" : "playground.selectModel",
          )}
        </SheetTitle>
        {!showSources && (
          <Button
            size="sm"
            variant="ghost"
            onClick={panel.sources}
            className="ml-auto min-w-0 shrink px-1.5 font-normal text-muted-foreground"
          >
            <span className="truncate">
              {t("playground.source", { source: sourceName })}
            </span>
            <ChevronRight />
          </Button>
        )}
      </div>
      {showSources ? sources : models}
    </div>
  );
}

export function InlineTargets(props: TargetProps) {
  const desktop = useMediaQuery("(min-width: 768px)");
  if (!desktop) return null;
  return (
    <div className="min-h-0 flex-1 overflow-hidden rounded-xl border bg-card">
      <TargetLists {...props} onPick={() => focusMessage(props.messageField)} />
    </div>
  );
}

export function TargetPicker(props: TargetProps) {
  const { panel, messageField } = props;
  const mobile = useMediaQuery("(max-width: 767px)");
  const chip = useTargetChip(props);
  const picked = useRef(false);
  const open = panel.depth !== 0;
  const change = (next: boolean) => (next ? panel.open() : panel.close());
  function onPick() {
    picked.current = true;
    panel.close();
  }
  function afterClose(event: Event) {
    if (!picked.current) return;
    picked.current = false;
    if (window.matchMedia("(pointer: fine)").matches) {
      event.preventDefault();
      focusMessage(messageField);
    }
  }
  function openFocus(event: Event) {
    const target = event.target;
    if (!(target instanceof HTMLElement)) return;
    if (!window.matchMedia("(pointer: fine)").matches) {
      event.preventDefault();
      return;
    }
    const models = target.querySelector("[data-playground-models]") ?? target;
    const focusable =
      models.querySelector<HTMLElement>("input[role=combobox]") ??
      models.querySelector<HTMLElement>("button:not([disabled])") ??
      target.querySelector<HTMLElement>("input[role=combobox]");
    if (focusable) {
      event.preventDefault();
      focusable.focus();
    }
  }
  if (mobile)
    return (
      <Sheet open={open} onOpenChange={change}>
        <SheetTrigger asChild>{chip}</SheetTrigger>
        <SheetContent
          side="bottom"
          aria-describedby={undefined}
          className="h-[75dvh] rounded-t-2xl p-0 pb-[env(safe-area-inset-bottom)]"
          onOpenAutoFocus={openFocus}
          onCloseAutoFocus={afterClose}
          onEscapeKeyDown={(event) => {
            if (panel.depth === 2) {
              event.preventDefault();
              panel.back();
            }
          }}
        >
          <TargetLists {...props} mobile onPick={onPick} />
        </SheetContent>
      </Sheet>
    );
  return (
    <Popover open={open} onOpenChange={change}>
      <PopoverTrigger asChild>{chip}</PopoverTrigger>
      <PopoverContent
        side="top"
        align="center"
        collisionPadding={16}
        className="h-[min(25rem,var(--radix-popover-content-available-height))] w-[min(42.5rem,calc(100vw-2rem))] overflow-hidden p-0"
        onOpenAutoFocus={openFocus}
        onCloseAutoFocus={afterClose}
      >
        <TargetLists {...props} onPick={onPick} />
      </PopoverContent>
    </Popover>
  );
}
