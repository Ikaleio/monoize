import { useLayoutEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import type { FileUIPart } from "ai";
import { ArrowUp, FileText, Paperclip, Square, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { pictureId } from "./message-operations";
import type { ComposerInputState } from "./use-composer-input";
import { TargetPicker, type TargetProps } from "./target-picker";
import { SettingsPopover } from "./settings-popover";

export interface ComposerProps extends TargetProps {
  input: ComposerInputState;
  pictures: FileUIPart[];
  removePicture: (id: string) => void;
  onSend: () => void;
  onStop: () => void;
  canDispatch: boolean;
  busy: boolean;
}

function Attachments({
  input,
  pictures,
  removePicture,
}: Pick<ComposerProps, "input" | "pictures" | "removePicture">) {
  const { t } = useTranslation();
  const files = [
    ...pictures.map((part) => ({
      id: pictureId(part),
      url: part.url,
      image: true,
      label: t("playground.baseImage"),
      remove: removePicture,
    })),
    ...input.attachments.map(({ id, url, file }) => ({
      id,
      url,
      image: file.type.startsWith("image/"),
      label: file.name,
      remove: input.onRemoveAttachment,
    })),
  ];
  return (
    <div className="flex max-h-[min(10rem,18dvh)] flex-wrap gap-2 overflow-y-auto px-3 pt-3 scrollbar-gutter-stable">
      {files.map(({ id, image, label, url, remove }) => (
        <div
          key={id}
          className={cn(
            "relative h-14 overflow-hidden rounded-lg border bg-muted/40",
            image ? "w-14" : "w-28",
          )}
          title={label}
        >
          {image ? (
            <img src={url} alt={label} className="size-full object-cover" />
          ) : (
            <div className="flex h-full min-w-0 items-center gap-2 px-2 pr-5">
              <FileText className="size-4 shrink-0 text-muted-foreground" />
              <span className="min-w-0 truncate text-xs">{label}</span>
            </div>
          )}
          <button
            type="button"
            onClick={() => remove(id)}
            aria-label={t("playground.removeAttachment")}
            className="absolute right-0.5 top-0.5 rounded-full bg-background/90 p-1 text-muted-foreground hover:text-foreground"
          >
            <X className="size-3" />
          </button>
        </div>
      ))}
    </div>
  );
}

function measure(field: HTMLTextAreaElement, attached: boolean) {
  // Collapsing the row, even for one layout, would move the scroll position of the messages.
  const row = field.parentElement;
  if (row) row.style.minHeight = `${row.offsetHeight}px`;
  field.dataset.expanded = String(attached);
  field.style.height = "0px";
  const style = getComputedStyle(field);
  const line = Math.ceil(
    parseFloat(style.lineHeight) +
      parseFloat(style.paddingTop) +
      parseFloat(style.paddingBottom),
  );
  if (field.scrollHeight > line + 1) field.dataset.expanded = "true";
  field.style.height = `${Math.max(field.scrollHeight, line)}px`;
  field.style.overflowY =
    field.scrollHeight > field.clientHeight ? "auto" : "hidden";
  if (row) row.style.minHeight = "";
}

// Measure the compact row first, then expand in place without moving the focused textarea.
function useTextarea({ messageField, input, pictures }: ComposerProps) {
  const attached = Boolean(input.attachments.length || pictures.length);
  const chip = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (messageField.current) measure(messageField.current, attached);
  }, [attached, input.text, messageField]);
  useLayoutEffect(() => {
    const field = messageField.current;
    const row = field?.parentElement;
    if (!field || !row) return;
    const resize = () => measure(field, attached);
    const observer = new ResizeObserver(resize);
    observer.observe(row);
    if (chip.current) observer.observe(chip.current);
    document.fonts.addEventListener("loadingdone", resize);
    return () => {
      observer.disconnect();
      document.fonts.removeEventListener("loadingdone", resize);
    };
  }, [attached, messageField]);
  return { attached, chip };
}

export function Composer(props: ComposerProps) {
  const {
    input,
    session,
    canDispatch,
    busy,
    messageField,
    onSend,
    onStop,
    panel,
    routing,
  } = props;
  const { t } = useTranslation();
  const { prefs } = session.snapshot();
  const fileInput = useRef<HTMLInputElement>(null);
  const { attached, chip } = useTextarea(props);
  const image = prefs.model.kind === "image";
  const hasInput = Boolean(
    input.text.trim() || (!image && input.attachments.length),
  );
  function submit() {
    if (!hasInput || busy) return;
    if (canDispatch) onSend();
    else panel.open();
  }
  return (
    <div
      className={cn(
        "rounded-2xl border bg-card shadow-sm transition-colors focus-within:border-ring/60",
        input.isDraggingFiles && "border-ring bg-accent/30 ring-2 ring-ring/20",
      )}
    >
      {attached && <Attachments {...props} />}
      <div className="flex flex-wrap items-center gap-1 p-2">
        <input
          ref={fileInput}
          type="file"
          accept={image ? "image/*" : undefined}
          multiple
          className="hidden"
          onChange={(event) => {
            if (event.target.files?.length)
              void input.onAddFiles(event.target.files);
            event.target.value = "";
          }}
        />
        <Button
          variant="ghost"
          size="icon"
          aria-label={t("playground.attach")}
          onClick={() => fileInput.current?.click()}
          className="size-10 shrink-0 touch-manipulation text-muted-foreground md:size-9"
        >
          <Paperclip />
        </Button>
        <textarea
          ref={messageField}
          value={input.text}
          rows={1}
          onChange={(event) => input.onTextChange(event.target.value)}
          onKeyDown={(event) => {
            if (
              event.key === "Enter" &&
              !event.shiftKey &&
              !event.nativeEvent.isComposing &&
              window.matchMedia("(pointer: fine)").matches
            ) {
              event.preventDefault();
              submit();
            }
          }}
          placeholder={t(
            image
              ? "playground.imagePlaceholder"
              : "playground.chatPlaceholder",
          )}
          aria-label={t("playground.composerLabel")}
          className="order-first max-h-[min(200px,calc(var(--playground-height,100dvh)*0.2))] min-w-0 basis-full resize-none overflow-y-hidden bg-transparent px-2 py-1.5 text-base leading-6 outline-none placeholder:text-muted-foreground md:order-none md:flex-1 md:text-sm md:leading-6 md:data-[expanded=true]:order-first md:data-[expanded=true]:flex-none md:data-[expanded=true]:basis-full"
        />
        <div
          ref={chip}
          className="mr-auto flex min-w-0 max-w-[calc(100%-9rem)] shrink md:ml-auto md:mr-0 md:max-w-[55%]"
        >
          <TargetPicker {...props} />
        </div>
        <SettingsPopover prefs={prefs} setPref={session.setPref} />
        <Button
          size="icon"
          aria-label={t(busy ? "playground.stop" : "playground.send")}
          title={!busy && !canDispatch ? routing.blocked : undefined}
          onClick={busy ? onStop : submit}
          disabled={!busy && !hasInput}
          className="size-10 shrink-0 touch-manipulation md:size-9"
        >
          {busy ? (
            <Square className="size-3.5 fill-current" />
          ) : (
            <ArrowUp className="size-4" />
          )}
        </Button>
      </div>
    </div>
  );
}
