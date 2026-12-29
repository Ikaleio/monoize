import type { ClientKind } from "@/lib/service";

/** Product names, which are not translated. The icon is that of the maker's model family. */
export const CLIENTS: Record<ClientKind, { name: string; model: string }> = {
  claude_code: { name: "Claude Code", model: "claude" },
  codex: { name: "Codex", model: "gpt" },
};
