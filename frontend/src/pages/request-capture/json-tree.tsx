import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight } from "lucide-react";
import { clipOf, type Clip, type Json } from "@/lib/request-capture-types";
import { cn } from "@/lib/utils";
import { Marked, TextValue } from "./text-value";

const OPEN_DEPTH = 3;
const OPEN_ITEMS = 20;
const OPEN_KEYS = 50;
/** Children appear in steps, a conversation can have thousands of messages. */
const STEP = 100;

export function JsonName({ name, index }: { name: string; index?: boolean }) {
  return (
    <>
      <span className={index ? "text-muted-foreground" : "text-info"}>
        {index ? name : <Marked text={JSON.stringify(name)} />}
      </span>
      <span className="text-muted-foreground">: </span>
    </>
  );
}

export function JsonLeaf({
  value,
  escaped,
}: {
  value: Json;
  escaped?: boolean;
}) {
  if (typeof value === "string" || clipOf(value)) {
    return (
      <TextValue value={value as string | Clip} quoted escaped={escaped} />
    );
  }
  if (value === null)
    return <span className="italic text-muted-foreground">null</span>;
  if (typeof value === "object") {
    return (
      <span className="text-muted-foreground">
        {Array.isArray(value) ? "[]" : "{}"}
      </span>
    );
  }
  return (
    <span
      className={
        typeof value === "number" ? "text-warning" : "text-error-foreground"
      }
    >
      <Marked text={String(value)} />
    </span>
  );
}

/** What an object is, from the fields that name it in the known protocols. */
function jsonHint(value: Json): string {
  if (value === null || typeof value !== "object" || Array.isArray(value))
    return "";
  const fields = value as { [key: string]: Json };
  return ["type", "role", "name"]
    .map((key) => fields[key])
    .filter((item) => typeof item === "string" && item.length <= 64)
    .join(" · ");
}

interface JsonTreeProps {
  value: Json;
  name?: string;
  index?: boolean;
  depth?: number;
  /** Levels that start unfolded. */
  openDepth?: number;
}

/** A foldable view of one JSON value. */
export function JsonTree({
  value,
  name,
  index,
  depth = 0,
  openDepth = OPEN_DEPTH,
}: JsonTreeProps) {
  const { t } = useTranslation();
  const isLeaf =
    value === null || typeof value !== "object" || clipOf(value) !== null;
  const array = Array.isArray(value);
  const entries: Array<[string, Json]> = isLeaf ? [] : Object.entries(value);
  const [open, setOpen] = useState(
    depth < openDepth && entries.length <= (array ? OPEN_ITEMS : OPEN_KEYS),
  );
  const [shown, setShown] = useState(STEP);
  const label =
    name === undefined ? null : <JsonName name={name} index={index} />;

  if (entries.length === 0) {
    return (
      <div className="pl-4 [overflow-wrap:anywhere]">
        {label}
        <JsonLeaf value={value} />
      </div>
    );
  }
  const hint = jsonHint(value);
  return (
    <div>
      <button
        type="button"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        className="flex max-w-full items-start rounded-sm text-left hover:bg-accent/60 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
      >
        <ChevronRight
          aria-hidden="true"
          className={cn(
            "mt-1 size-3 shrink-0 text-muted-foreground transition-transform",
            open && "rotate-90",
          )}
        />
        <span className="min-w-0 pl-1 [overflow-wrap:anywhere]">
          {label}
          <span className="text-muted-foreground">
            {array ? "[" : "{"}
            {open
              ? null
              : `…${array ? "]" : "}"} ${t(array ? "capture.json.items" : "capture.json.fields", { count: entries.length })}${hint ? ` · ${hint}` : ""}`}
          </span>
        </span>
      </button>
      {open ? (
        <>
          <div className="ml-1.5 border-l pl-2">
            {entries.slice(0, shown).map(([key, child]) => (
              <JsonTree
                key={key}
                name={key}
                index={array}
                value={child}
                depth={depth + 1}
                openDepth={openDepth}
              />
            ))}
            {entries.length > shown ? (
              <ShowMore
                rest={entries.length - shown}
                onClick={() => setShown(shown + STEP)}
              />
            ) : null}
          </div>
          <div className="pl-4 text-muted-foreground">{array ? "]" : "}"}</div>
        </>
      ) : null}
    </div>
  );
}

export function ShowMore({
  rest,
  onClick,
}: {
  rest: number;
  onClick: () => void;
}) {
  const { t } = useTranslation();
  return (
    <button
      type="button"
      onClick={onClick}
      className="ml-4 rounded-sm px-1 py-0.5 font-sans text-xs text-info underline underline-offset-2 hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
    >
      {t("capture.json.more", { count: rest })}
    </button>
  );
}

export function JsonPane({ value }: { value: Json }) {
  return (
    <div className="min-w-0 p-3 font-mono text-xs leading-relaxed">
      <JsonTree value={value} />
    </div>
  );
}
