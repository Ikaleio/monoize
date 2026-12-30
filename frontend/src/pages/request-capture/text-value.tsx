import { useContext, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useInView } from "framer-motion";
import { RichText } from "@/components/rich-text";
import { looksLikeMarkdown } from "@/components/rich-text/markdown";
import { Skeleton } from "@/components/ui/skeleton";
import { formatBytes } from "@/lib/format-bytes";
import { clipOf, type Clip, type ClipInfo } from "@/lib/request-capture-types";
import { cn } from "@/lib/utils";
import { MarkdownContext } from "./markdown-context";
import { SearchContext } from "./search-context";
import { useClipText } from "./use-clip-text";

const PREVIEW_CHARS = 400;
/** What people come to read shows at once, unless it would bury everything after it. */
const WHOLE_CHARS = 20_000;
/** Browsers stall on a single text node of many megabytes, so a long text appears in steps. */
const STEP_CHARS = 100_000;
/** The start of a base64 text says nothing beyond its type. */
const MEDIA_HEAD_CHARS = 48;
/** Larger images wait for a click, to spare mobile connections. */
const AUTO_IMAGE_CHARS = 20_000_000;

const count = new Intl.NumberFormat("en-US");

/** Marks what the search looks for. */
export function Marked({ text }: { text: string }) {
  const query = useContext(SearchContext);
  if (!query) return text;
  const parts = text.split(
    new RegExp(`(${query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")})`, "gi"),
  );
  return parts.map((part, index) =>
    index % 2 === 1 ? (
      <mark key={index} className="rounded-sm bg-warning/40 text-foreground">
        {part}
      </mark>
    ) : (
      part
    ),
  );
}

/** An unfinished string at the end counts too, because previews are cut off. */
const JSON_TOKEN =
  /("(?:[^"\\]|\\.)*(?:"|\\?$))(\s*:)?|\b(?:true|false|null)\b|-?\b\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/gs;

function tokenClass(token: string, isName: boolean) {
  if (isName) return "text-info";
  if (token.startsWith('"')) return "text-success";
  if (token === "null") return "italic text-muted-foreground";
  if (token === "true" || token === "false") return "text-error-foreground";
  return "text-warning";
}

/** Colors JSON without parsing it, so that every character stays as it was. */
export function JsonText({ text }: { text: string }) {
  return useMemo(() => {
    const parts: ReactNode[] = [];
    let end = 0;
    for (const match of text.matchAll(JSON_TOKEN)) {
      const token = match[1] ?? match[0];
      parts.push(
        text.slice(end, match.index),
        <span
          key={match.index}
          className={tokenClass(token, match[2] !== undefined)}
        >
          {token}
        </span>,
      );
      end = match.index + token.length;
    }
    parts.push(text.slice(end));
    return parts;
  }, [text]);
}

export function InlineAction({
  onClick,
  disabled,
  expanded,
  children,
}: {
  onClick: () => void;
  disabled?: boolean;
  expanded?: boolean;
  children: string;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      aria-expanded={expanded}
      className="mx-1 inline rounded-sm px-1 py-0.5 font-sans text-xs text-info underline underline-offset-2 hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring disabled:opacity-60"
    >
      {children}
    </button>
  );
}

interface TextProps {
  /** Shown in quotation marks, as a JSON string. */
  quoted?: boolean;
  /** Line breaks and the like stay escaped, as they were on the wire. */
  escaped?: boolean;
  /** Colored as JSON. */
  json?: boolean;
  /** Shown in full without a click, as soon as it is near the screen. */
  whole?: boolean;
  /** Shown as Markdown when it looks like it. */
  rendered?: boolean;
  /** Offers to switch `rendered`. */
  onRender?: (rendered: boolean) => void;
}

const escapeText = (text: string) => JSON.stringify(text).slice(1, -1);

function textClass(quoted?: boolean) {
  return cn(
    "whitespace-pre-wrap [overflow-wrap:anywhere]",
    quoted && "text-success",
  );
}

function RenderAction({
  rendered,
  onRender,
}: Pick<TextProps, "rendered"> & { onRender: (rendered: boolean) => void }) {
  const { t } = useTranslation();
  return (
    <InlineAction onClick={() => onRender(!rendered)}>
      {t(rendered ? "capture.text.original" : "capture.text.render")}
    </InlineAction>
  );
}

export function LongText({
  text,
  quoted,
  escaped,
  json,
  whole,
  rendered,
  onRender,
  startOpen = false,
  onCollapse,
}: TextProps & { text: string; startOpen?: boolean; onCollapse?: () => void }) {
  const { t } = useTranslation();
  const query = useContext(SearchContext);
  const limit = whole ? WHOLE_CHARS : PREVIEW_CHARS;
  const [steps, setSteps] = useState<number | null>(startOpen ? 1 : null);
  // A match behind the preview opens the text, or the search would point at nothing.
  const hit = query ? text.toLowerCase().indexOf(query.toLowerCase()) : -1;
  const needed =
    hit >= limit ? Math.ceil((hit + query.length) / STEP_CHARS) : 0;
  const open = Math.max(steps ?? 0, needed);
  const end = open > 0 ? open * STEP_CHARS : limit;
  const shown = text.length > end ? text.slice(0, end) : text;
  const quote = quoted ? '"' : "";
  const collapse =
    onCollapse ?? (text.length > limit ? () => setSteps(null) : undefined);
  const isMarkdown = !json && !query && looksLikeMarkdown(shown);
  const isRendered = rendered && isMarkdown;
  const Frame = isRendered ? "div" : "span";
  const action =
    isMarkdown && onRender ? (
      <RenderAction rendered={rendered} onRender={onRender} />
    ) : null;
  return (
    <Frame
      className={isRendered ? "font-sans text-foreground" : textClass(quoted)}
    >
      {isRendered ? (
        <>
          {action}
          <RichText text={shown} />
        </>
      ) : (
        <>
          {quote}
          {json ? (
            <JsonText text={shown} />
          ) : (
            <Marked text={escaped ? escapeText(shown) : shown} />
          )}
          {shown.length < text.length ? "…" : quote}
          {action}
        </>
      )}
      {shown.length < text.length ? (
        <InlineAction onClick={() => setSteps(open + 1)} expanded={open > 0}>
          {open > 0
            ? t("capture.text.more", {
                shown: count.format(end),
                total: count.format(text.length),
              })
            : t("capture.text.all", { size: count.format(text.length) })}
        </InlineAction>
      ) : null}
      {open > 0 && needed === 0 && collapse ? (
        <InlineAction onClick={collapse} expanded>
          {t("capture.text.collapse")}
        </InlineAction>
      ) : null}
    </Frame>
  );
}

/** Loads as soon as it is on screen. */
function ClipImage({ clip, media }: { clip: ClipInfo; media: string }) {
  const { t } = useTranslation();
  const frame = useRef<HTMLSpanElement>(null);
  const isSeen = useInView(frame, { once: true });
  const [isWanted, setWanted] = useState(clip.chars <= AUTO_IMAGE_CHARS);
  const [isBroken, setBroken] = useState(false);
  const { data, error, isValidating, mutate } = useClipText(
    isSeen && isWanted ? clip.ref : null,
  );
  let content: ReactNode;
  if (isBroken) {
    content = (
      <span className="text-muted-foreground">
        {t("capture.text.imageBroken")}
      </span>
    );
  } else if (data !== undefined) {
    content = (
      <img
        src={data.startsWith("data:") ? data : `data:${media};base64,${data}`}
        alt={t("capture.text.imageAlt")}
        onError={() => setBroken(true)}
        className="max-h-80 max-w-full rounded-md border bg-background object-contain"
      />
    );
  } else if (error && !isValidating) {
    content = (
      <span role="alert" className="text-error-foreground">
        {t("capture.text.failed")}
        <InlineAction onClick={() => void mutate()}>
          {t("common.retry")}
        </InlineAction>
      </span>
    );
  } else if (isWanted) {
    content = <Skeleton className="h-24 w-40" />;
  } else {
    content = (
      <InlineAction onClick={() => setWanted(true)}>
        {`${t("capture.text.showImage")} (${formatBytes(clip.chars)})`}
      </InlineAction>
    );
  }
  return (
    <span ref={frame} className="my-1 block font-sans text-xs">
      {content}
    </span>
  );
}

function ClipText({
  clip,
  quoted,
  escaped,
  json,
  whole,
  rendered,
  onRender,
}: TextProps & { clip: ClipInfo }) {
  const { t } = useTranslation();
  const query = useContext(SearchContext);
  const frame = useRef<HTMLSpanElement>(null);
  const isNear = useInView(frame, { once: true, margin: "600px" });
  const opensItself =
    whole === true && !clip.media && clip.chars <= WHOLE_CHARS;
  const [wanted, setOpen] = useState(false);
  const open = wanted || (opensItself && isNear);
  const { data, error, isValidating, mutate } = useClipText(
    open ? clip.ref : null,
  );
  if (clip.omitted) {
    return (
      <span className="rounded-sm border border-warning-border bg-warning-soft px-1.5 py-0.5 font-sans text-xs text-warning-foreground">
        {t("capture.text.omitted", { size: formatBytes(clip.chars) })}
      </span>
    );
  }
  const quote = quoted ? '"' : "";
  const waiting = isValidating && data === undefined;
  const isWhole = clip.head.length >= clip.chars;
  const head =
    clip.media && !query ? clip.head.slice(0, MEDIA_HEAD_CHARS) : clip.head;
  const text = { quoted, escaped, json, whole, rendered, onRender };
  const isMarkdown = !json && !query && !clip.media && looksLikeMarkdown(head);
  const load = () => {
    setOpen(true);
    if (error) void mutate();
  };
  const action =
    isMarkdown && onRender ? (
      <RenderAction
        rendered={rendered}
        onRender={(next) => {
          onRender(next);
          if (next) load();
        }}
      />
    ) : null;
  return (
    <>
      {isWhole ? (
        <LongText text={clip.head} {...text} />
      ) : open && data !== undefined ? (
        <LongText
          text={data}
          {...text}
          startOpen={!opensItself}
          onCollapse={() => setOpen(false)}
        />
      ) : (
        <span
          ref={frame}
          className={
            rendered && isMarkdown
              ? "font-sans text-foreground"
              : textClass(quoted)
          }
        >
          {rendered && isMarkdown ? (
            <>
              {action}
              <RichText text={head} />
            </>
          ) : (
            <>
              {quote}
              {json ? (
                <JsonText text={head} />
              ) : (
                <Marked text={escaped ? escapeText(head) : head} />
              )}
              …{action}
            </>
          )}
          <InlineAction disabled={waiting} expanded={false} onClick={load}>
            {waiting
              ? t("common.loading")
              : t("capture.text.all", { size: count.format(clip.chars) })}
          </InlineAction>
        </span>
      )}
      {error && !isValidating ? (
        <span role="alert" className="font-sans text-xs text-error-foreground">
          {t("capture.text.failed")}
        </span>
      ) : null}
      {clip.media ? <ClipImage clip={clip} media={clip.media} /> : null}
    </>
  );
}

/** A text of the capture. A clip shows its start and loads the rest on demand. */
export function TextValue({
  value,
  ...props
}: TextProps & { value: string | Clip }) {
  const clip = clipOf(value);
  if (clip) return <ClipText clip={clip} {...props} />;
  return <LongText text={value as string} {...props} />;
}

/** A text of the request. It follows the switch above the tabs until its own is used. */
export function RenderableText(props: TextProps & { value: string | Clip }) {
  const all = useContext(MarkdownContext);
  const [own, setOwn] = useState<{ all: boolean; rendered: boolean } | null>(
    null,
  );
  return (
    <TextValue
      {...props}
      rendered={own?.all === all ? own.rendered : all}
      onRender={(rendered) => setOwn({ all, rendered })}
    />
  );
}
