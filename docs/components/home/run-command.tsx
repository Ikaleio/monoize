"use client";

import { Check, Copy } from "lucide-react";
import { useCopyButton } from "fumadocs-ui/utils/use-copy-button";

const command = "bunx monoize serve";

export function RunCommand({ copyLabel }: { copyLabel: string }) {
  const [copied, onCopy] = useCopyButton(() =>
    navigator.clipboard.writeText(command),
  );

  return (
    <div className="flex items-center gap-1 rounded-md border border-white/25 bg-white/10 py-1 ps-3 pe-1">
      <code className="font-mono text-sm">{command}</code>
      <button
        type="button"
        aria-label={copyLabel}
        onClick={onCopy}
        className="cursor-pointer rounded-md p-2 transition-colors outline-none hover:bg-white/10 focus-visible:ring-2 focus-visible:ring-white [&_svg]:size-4"
      >
        {copied ? <Check /> : <Copy />}
      </button>
    </div>
  );
}
