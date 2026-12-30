import type { Nodes, Parents, PhrasingContent } from "mdast";

/** Keeps the lines and their indentation, which Markdown would join. */
function linesOf(value: string): PhrasingContent[] {
  return value.split("\n").flatMap((line, index): PhrasingContent[] => {
    const text = {
      type: "text",
      value: line.replace(/^\s+/, (space) => "\u00a0".repeat(space.length)),
    } as const;
    return index > 0 ? [{ type: "break" }, text] : [text];
  });
}

function visit(parent: Parents) {
  parent.children = parent.children.map((node: Nodes) => {
    if (node.type === "html") {
      const children = linesOf(node.value);
      const isInline =
        parent.type !== "root" &&
        parent.type !== "blockquote" &&
        parent.type !== "listItem";
      return isInline
        ? { type: "text", value: node.value }
        : { type: "paragraph", children };
    }
    if ("children" in node) visit(node);
    return node;
  }) as typeof parent.children;
}

/** Prompts are full of tags such as `<instructions>`. Dropping them would hide what was sent. */
export function htmlAsText() {
  return (tree: Nodes) => visit(tree as Parents);
}
