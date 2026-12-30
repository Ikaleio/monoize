/** Code comes first, so that nothing inside it counts as a formula. */
const FORMULAS =
  /(^[ \t]*(`{3,}|~{3,})[\s\S]*?(?:^[ \t]*\2|$(?![\s\S]))|`[^`\n]*`)|^([ \t]*)\\\[([\s\S]+?)\\\]|\\\(([\s\S]+?)\\\)|(?<![\\$\w])\$(?=[^\s$])([^$\n]*[^\s$\\])\$(?![\w$])/gm;

/** Prices and shell variables stand between dollar signs too, but have none of these. */
const LOOKS_LIKE_FORMULA = /[\\^_=]|^[A-Za-z]$/;

/** Writes every way that models mark a formula as `$$`, the only one that the parser takes. */
export function markFormulas(text: string): string {
  return text.replace(
    FORMULAS,
    (all, code, _fence, indent, block, bracketed, dollars) => {
      if (code !== undefined) return code;
      if (block !== undefined)
        return `${indent}$$\n${indent}${block.trim()}\n${indent}$$`;
      const inline = bracketed ?? dollars;
      return bracketed !== undefined || LOOKS_LIKE_FORMULA.test(inline)
        ? `$$${inline}$$`
        : all;
    },
  );
}

const MARKDOWN =
  /^(?:#{1,6} |[-*+] |\d+\. |> |`{3}|~{3}|\|.*\|)|\*\*\S|\]\(|\$\$|\\[([]|`[^`\n]+`/m;

/** Whether rendering would show anything that the plain text does not. */
export function looksLikeMarkdown(text: string): boolean {
  return MARKDOWN.test(text);
}
