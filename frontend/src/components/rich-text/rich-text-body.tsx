import {
  isValidElement,
  useContext,
  useMemo,
  type ComponentProps,
} from "react";
import useSWRImmutable from "swr/immutable";
import {
  CodeBlock,
  defaultComponents,
  defaultRehypePlugins,
  defaultRemarkPlugins,
  Streamdown,
  StreamdownContext,
  useIsCodeFenceIncomplete,
  type Components,
} from "streamdown/core";
import { cjk } from "@streamdown/cjk";
import { CopyButton } from "@/components/ui/copy-button";
import { htmlAsText } from "./html-as-text";
import { markFormulas } from "./markdown";
import type { RichTextProps } from ".";
import { RemoteImage, SafeImage, SafeLink } from "./safe-media";
import "./rich-text.css";

// Streamdown's own copy action only supports the secure-context Clipboard API.
function CodeFence(props: ComponentProps<typeof defaultComponents.pre>) {
  const incomplete = useIsCodeFenceIncomplete();
  const { isAnimating } = useContext(StreamdownContext);
  const child = props.children;
  if (
    !isValidElement<ComponentProps<"code">>(child) ||
    typeof child.props.children !== "string"
  ) {
    return <defaultComponents.pre {...props} />;
  }
  const code = child.props.children;
  const language = child.props.className?.match(/\blanguage-(\S+)/)?.[1] ?? "";
  return (
    <CodeBlock
      code={code}
      language={language}
      lineNumbers={false}
      isIncomplete={incomplete}
    >
      <CopyButton value={code} disabled={isAnimating} />
    </CodeBlock>
  );
}

const COMPONENTS: Components = { a: SafeLink, img: SafeImage, pre: CodeFence };
const TRUSTED: Components = { ...COMPONENTS, img: RemoteImage };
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
      controls={{ code: false, table: false }}
      lineNumbers={false}
    >
      {markdown}
    </Streamdown>
  );
}
