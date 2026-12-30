import { useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight } from "lucide-react";
import { clipOf, type Json } from "@/lib/request-capture-types";
import { cn } from "@/lib/utils";
import {
  commonEnds,
  countDiff,
  diffJson,
  isConversation,
  type DiffCounts,
  type DiffName,
  type DiffNode,
  type History,
} from "./json-diff";
import { JsonLeaf, JsonName, JsonTree, ShowMore } from "./json-tree";
import { isSpoken, isUserText } from "./spoken";
import { InlineAction, LongText } from "./text-value";
import { useClipText } from "./use-clip-text";

const STEP = 100;
const CONTEXT_CHARS = 80;
const LATEST_MESSAGES = 3;
const MAX_OPEN_MESSAGES = 20;

/** A request is about what the user said last. Tools can have run many times since. */
function latestCount(nodes: DiffNode[]): number {
  let count = 1;
  for (const node of nodes.slice(-MAX_OPEN_MESSAGES).reverse()) {
    if (node.kind === "same" && isUserText(node.value)) break;
    count += 1;
  }
  return Math.min(Math.max(count, LATEST_MESSAGES), MAX_OPEN_MESSAGES);
}

type Side = "left" | "right";
type Mark = keyof DiffCounts;

const MARKS: Record<Mark, { sign: string; tint: string; text: string }> = {
  changed: {
    sign: "~",
    tint: "bg-warning-soft",
    text: "text-warning-foreground",
  },
  added: {
    sign: "+",
    tint: "bg-success-soft",
    text: "text-success-foreground",
  },
  removed: { sign: "−", tint: "bg-error-soft", text: "text-error-foreground" },
};

function nameOn(
  name: DiffName,
  side: Side,
): { name?: string; index?: boolean } {
  if (name === null) return {};
  if (typeof name === "string") return { name };
  const index = name[side];
  return index === null ? {} : { name: String(index), index: true };
}

function Label({ name, side }: { name: DiffName; side: Side }) {
  const label = nameOn(name, side);
  return label.name === undefined ? null : (
    <JsonName name={label.name} index={label.index} />
  );
}

function indentStyle(depth: number) {
  return { paddingLeft: `${0.75 + depth * 0.75}rem` };
}

function Cell({
  side,
  depth,
  mark,
  children,
}: {
  side: Side;
  depth: number;
  mark?: Mark;
  children?: ReactNode;
}) {
  const { t } = useTranslation();
  const style = mark && MARKS[mark];
  return (
    <div
      style={indentStyle(depth)}
      className={cn(
        "min-w-0 py-0.5 pr-3 [overflow-wrap:anywhere] md:border-l md:first:border-l-0",
        style?.tint,
      )}
    >
      {style ? (
        <div className="flex gap-2">
          <span
            aria-hidden="true"
            className={cn("w-2 shrink-0 select-none font-semibold", style.text)}
          >
            {style.sign}
          </span>
          <div className="min-w-0 flex-1">
            <span
              className={cn("block font-sans text-xs md:sr-only", style.text)}
            >
              {t(`capture.diff.${mark}`)} ·{" "}
              {t(
                side === "left"
                  ? "capture.side.client"
                  : "capture.side.upstream",
              )}
            </span>
            {children}
          </div>
        </div>
      ) : (
        children
      )}
    </div>
  );
}

/** The other side of an added or removed value. Narrow screens stack the sides and need no filler. */
function NoCell() {
  return (
    <div
      aria-hidden="true"
      className="hidden bg-muted/40 md:block md:border-l md:first:border-l-0"
    />
  );
}

function Row({ children }: { children: ReactNode }) {
  return <div className="grid md:grid-cols-2">{children}</div>;
}

/** A text with the part marked that the other side does not have. */
function ChangedText({
  text,
  start,
  end,
}: {
  text: string;
  start: number;
  end: number;
}) {
  const [open, setOpen] = useState(false);
  const { t } = useTranslation();
  const stop = text.length - end;
  const from = open ? 0 : Math.max(0, start - CONTEXT_CHARS);
  const to = open ? text.length : Math.min(text.length, stop + CONTEXT_CHARS);
  return (
    <span className="whitespace-pre-wrap [overflow-wrap:anywhere]">
      {from > 0 ? "…" : '"'}
      {text.slice(from, start)}
      {stop > start ? (
        <span className="rounded-sm bg-warning/30 font-medium">
          <LongText text={text.slice(start, stop)} />
        </span>
      ) : null}
      {text.slice(stop, to)}
      {to < text.length ? "…" : '"'}
      {from > 0 || to < text.length || open ? (
        <InlineAction onClick={() => setOpen(!open)} expanded={open}>
          {t(open ? "capture.text.collapse" : "capture.diff.wholeText")}
        </InlineAction>
      ) : null}
    </span>
  );
}

/** The ref to load before two texts can be compared, or null when there is nothing to compare. */
function comparableRef(value: Json): string | null {
  const clip = clipOf(value);
  return clip && !clip.omitted && !clip.media ? clip.ref : null;
}

const isText = (value: Json) =>
  typeof value === "string" || comparableRef(value) !== null;

function ChangedValues({
  node,
  depth,
}: {
  node: Extract<DiffNode, { kind: "changed" }>;
  depth: number;
}) {
  const { t } = useTranslation();
  const [comparing, setComparing] = useState(false);
  const wholeLeft = useClipText(comparing ? comparableRef(node.left) : null);
  const wholeRight = useClipText(comparing ? comparableRef(node.right) : null);
  const left = wholeLeft.data ?? node.left;
  const right = wholeRight.data ?? node.right;
  const ends = useMemo(
    () =>
      typeof left === "string" && typeof right === "string"
        ? commonEnds(left, right)
        : null,
    [left, right],
  );
  const failed = wholeLeft.error || wholeRight.error;
  const compare = () => {
    setComparing(true);
    if (wholeLeft.error) void wholeLeft.mutate();
    if (wholeRight.error) void wholeRight.mutate();
  };
  const cell = (side: Side, value: Json) => (
    <Cell side={side} depth={depth} mark="changed">
      {ends ? (
        <>
          <Label name={node.name} side={side} />
          <ChangedText text={value as string} {...ends} />
        </>
      ) : (
        <Value name={node.name} side={side} value={value} />
      )}
    </Cell>
  );
  return (
    <>
      {!ends && isText(left) && isText(right) ? (
        <div
          style={indentStyle(depth)}
          className="bg-warning-soft pr-3 pt-1 font-sans text-xs"
        >
          <InlineAction onClick={compare} disabled={comparing && !failed}>
            {t(
              comparing && !failed
                ? "common.loading"
                : "capture.diff.findChange",
            )}
          </InlineAction>
          {failed ? (
            <span role="alert" className="text-error-foreground">
              {t("capture.text.failed")}
            </span>
          ) : null}
        </div>
      ) : null}
      <Row>
        {cell("left", left)}
        {cell("right", right)}
      </Row>
    </>
  );
}

function isLeaf(value: Json) {
  return value === null || typeof value !== "object";
}

function Value({
  name,
  side,
  value,
}: {
  name: DiffName;
  side: Side;
  value: Json;
}) {
  if (!isLeaf(value))
    return <JsonTree value={value} {...nameOn(name, side)} openDepth={2} />;
  const label = nameOn(name, side);
  return (
    <>
      <Label name={name} side={side} />
      <JsonLeaf
        value={value}
        whole={isSpoken(value, label.name, label.index, undefined)}
      />
    </>
  );
}

function NestedNode({
  node,
  depth,
}: {
  node: Extract<DiffNode, { kind: "nested" }>;
  depth: number;
}) {
  return (
    <>
      {node.name === null ? null : (
        <Row>
          {(["left", "right"] as const).map((side) => (
            <div
              key={side}
              style={indentStyle(depth)}
              className="py-0.5 pr-3 md:border-l md:first:border-l-0 max-md:last:hidden"
            >
              <Label name={node.name} side={side} />
              <span className="text-muted-foreground">
                {node.array ? "[ ]" : "{ }"}
              </span>
            </div>
          ))}
        </Row>
      )}
      <DiffNodes
        nodes={node.children}
        depth={node.name === null ? depth : depth + 1}
        conversation={node.array && isConversation(node.name)}
      />
    </>
  );
}

function Node({ node, depth }: { node: DiffNode; depth: number }) {
  switch (node.kind) {
    case "nested":
      return <NestedNode node={node} depth={depth} />;
    case "changed":
      return <ChangedValues node={node} depth={depth} />;
    case "added":
      return (
        <Row>
          <NoCell />
          <Cell side="right" depth={depth} mark="added">
            <Value name={node.name} side="right" value={node.value} />
          </Cell>
        </Row>
      );
    case "removed":
      return (
        <Row>
          <Cell side="left" depth={depth} mark="removed">
            <Value name={node.name} side="left" value={node.value} />
          </Cell>
          <NoCell />
        </Row>
      );
    case "held":
      return (
        <Row>
          <Cell side="left" depth={depth}>
            <Value name={node.name} side="left" value={node.value} />
          </Cell>
          <NoCell />
        </Row>
      );
    case "restored":
      return (
        <Row>
          <NoCell />
          <Cell side="right" depth={depth}>
            <Value name={node.name} side="right" value={node.value} />
          </Cell>
        </Row>
      );
    case "same":
      if (isLeaf(node.value)) {
        return (
          <Row>
            <Cell side="left" depth={depth}>
              <Value name={node.name} side="left" value={node.value} />
            </Cell>
            <div className="max-md:hidden md:border-l">
              <Cell side="right" depth={depth}>
                <Value name={node.name} side="right" value={node.value} />
              </Cell>
            </div>
          </Row>
        );
      }
      return (
        <div
          style={indentStyle(depth)}
          className="py-0.5 pr-3 [overflow-wrap:anywhere]"
        >
          <Value name={node.name} side="right" value={node.value} />
        </div>
      );
  }
}

function foldTitle(nodes: DiffNode[]): string {
  const [first] = nodes;
  if (first.name === null) return "";
  if (typeof first.name === "string") {
    const names = nodes.slice(0, 6).map(({ name }) => String(name));
    return names.join(", ") + (nodes.length > names.length ? ", …" : "");
  }
  const last = nodes[nodes.length - 1].name;
  const side = first.name.right === null ? "left" : "right";
  const from = first.name[side];
  const to = last !== null && typeof last === "object" ? last[side] : from;
  return from === to ? `[${from}]` : `[${from}–${to}]`;
}

const FOLDS: readonly string[] = ["same", "held", "restored"];

/** Neighbours of one kind that need no attention, folded into one line. */
function Fold({
  nodes,
  depth,
  startOpen,
}: {
  nodes: DiffNode[];
  depth: number;
  startOpen?: boolean;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(startOpen ?? false);
  const [shown, setShown] = useState(STEP);
  const title = foldTitle(nodes);
  return (
    <div className={cn(open && "border-y bg-muted/20")}>
      <button
        type="button"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        style={indentStyle(depth)}
        className="flex w-full items-center gap-1.5 bg-muted/40 py-1 pr-3 text-left font-sans text-xs text-muted-foreground hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
      >
        <ChevronRight
          aria-hidden="true"
          className={cn(
            "size-3 shrink-0 transition-transform",
            open && "rotate-90",
          )}
        />
        <span>
          {t(`capture.diff.${nodes[0].kind}`, { count: nodes.length })}
        </span>
        <span className="min-w-12 truncate font-mono">{title}</span>
      </button>
      {open
        ? nodes
            .slice(0, shown)
            .map((node, index) => (
              <Node key={index} node={node} depth={depth} />
            ))
        : null}
      {open && nodes.length > shown ? (
        <ShowMore
          rest={nodes.length - shown}
          onClick={() => setShown(shown + STEP)}
        />
      ) : null}
    </div>
  );
}

/** Runs to fold become one entry. A single short value costs no more room than its fold. */
function groupFolds(
  nodes: DiffNode[],
  latest: number,
): Array<DiffNode | DiffNode[]> {
  const groups: Array<DiffNode | DiffNode[]> = [];
  let run: DiffNode[] = [];
  const flush = () => {
    const [only] = run;
    if (run.length === 1 && only.kind === "same" && isLeaf(only.value))
      groups.push(only);
    else if (run.length > 0) groups.push(run);
    run = [];
  };
  for (const node of nodes) {
    if (FOLDS.includes(node.kind)) {
      if (run[0]?.kind !== node.kind) flush();
      run.push(node);
    } else {
      flush();
      groups.push(node);
    }
  }
  if (run.length > latest && run[0].kind === "same" && latest > 0) {
    groups.push(run.slice(0, -latest));
    run = run.slice(-latest);
  }
  flush();
  return groups;
}

function DiffNodes({
  nodes,
  depth,
  conversation = false,
}: {
  nodes: DiffNode[];
  depth: number;
  conversation?: boolean;
}) {
  const [shown, setShown] = useState(STEP);
  const groups = useMemo(
    () => groupFolds(nodes, conversation ? latestCount(nodes) : 0),
    [nodes, conversation],
  );
  return (
    <>
      {groups
        .slice(0, shown)
        .map((group, index) =>
          Array.isArray(group) ? (
            <Fold
              key={index}
              nodes={group}
              depth={depth}
              startOpen={
                conversation &&
                group[0].kind === "same" &&
                index === groups.length - 1
              }
            />
          ) : (
            <Node key={index} node={group} depth={depth} />
          ),
        )}
      {groups.length > shown ? (
        <ShowMore
          rest={groups.length - shown}
          onClick={() => setShown(shown + STEP)}
        />
      ) : null}
    </>
  );
}

/** The client's request on the left, what went to the upstream on the right. */
export function DiffView({
  client,
  upstream,
  history,
}: {
  client: Json;
  upstream: Json;
  history: History | null;
}) {
  const { t } = useTranslation();
  const root = useMemo(
    () => diffJson(client, upstream, history),
    [client, upstream, history],
  );
  const counts = useMemo(() => countDiff(root), [root]);
  const marks = (Object.keys(MARKS) as Mark[]).filter(
    (mark) => counts[mark] > 0,
  );
  return (
    <>
      <p className="flex flex-wrap gap-x-4 gap-y-1 border-b px-3 py-2 text-xs">
        {marks.length === 0 ? (
          <span>
            {t(
              root.kind === "same"
                ? "capture.diff.equal"
                : "capture.diff.onlyHistory",
            )}
          </span>
        ) : null}
        {marks.map((mark) => (
          <span key={mark} className={cn("tabular-nums", MARKS[mark].text)}>
            <span aria-hidden="true" className="mr-1 font-mono font-semibold">
              {MARKS[mark].sign}
            </span>
            {t(`capture.diff.${mark}Count`, { count: counts[mark] })}
          </span>
        ))}
      </p>
      <div className="py-1 font-mono text-xs leading-relaxed">
        {root.kind === "same" ? (
          <Fold nodes={[root]} depth={0} />
        ) : (
          <Node node={root} depth={0} />
        )}
      </div>
    </>
  );
}
