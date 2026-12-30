import { useMemo } from "react";
import useSWRImmutable from "swr/immutable";
import {
  defaultRehypePlugins,
  defaultRemarkPlugins,
  Streamdown,
  type Components,
} from "streamdown/core";
import { cjk } from "@streamdown/cjk";
import { htmlAsText } from "./html-as-text";
import { markFormulas } from "./markdown";
import type { RichTextProps } from ".";
import { RemoteImage, SafeImage, SafeLink } from "./safe-media";
import "./rich-text.css";

const COMPONENTS: Components = { a: SafeLink, img: SafeImage };
const TRUSTED: Components = { a: SafeLink, img: RemoteImage };
const REMARK = [...Object.values(defaultRemarkPlugins), htmlAsText];
const REHYPE = [defaultRehypePlugins.sanitize];

const loadCode = async () =>
  (await import("./code-highlighter")).createHighlighter();

const loadMath = async () =>
  (
    await Promise.all([
      import("@streamdown/math"),
      import("katex/dist/katex.min.css"),
    ])
  )[0].math;

export default function RichTextBody({
  text,
  streaming = false,
  trusted = false,
}: RichTextProps) {
  const markdown = useMemo(() => markFormulas(text), [text]);
  const hasCode = /^[ \t>]*(?:`{3}|~{3})/m.test(text);
  const { data: code } = useSWRImmutable(hasCode && "rich-text/code", loadCode);
  const { data: math } = useSWRImmutable(
    markdown.includes("$$") && "rich-text/math",
    loadMath,
  );
  const plugins = useMemo(() => ({ cjk, code, math }), [code, math]);
  return (
    <Streamdown
      mode={streaming ? "streaming" : "static"}
      isAnimating={streaming}
      className="rich-text"
      components={trusted ? TRUSTED : COMPONENTS}
      remarkPlugins={REMARK}
      rehypePlugins={REHYPE}
      plugins={plugins}
      controls={{ code: { download: false }, table: false }}
      lineNumbers={false}
    >
      {markdown}
    </Streamdown>
  );
}
