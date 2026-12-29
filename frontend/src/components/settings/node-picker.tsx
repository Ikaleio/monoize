import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Check } from "lucide-react";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { RuntimeSettings } from "@/lib/runtime-settings";

interface NodePickerProps {
  data: RuntimeSettings;
  /** Unsaved or running edits keep the node fixed. */
  disabled: boolean;
  onSelect: (node: string) => void;
  onAdd: (node: string) => void;
}

/** Chooses the node whose settings are shown, or names one that has none yet. */
export function NodePicker({
  data,
  disabled,
  onSelect,
  onAdd,
}: NodePickerProps) {
  const { t } = useTranslation();
  const [target, setTarget] = useState("");
  return (
    <div className="flex flex-wrap items-start gap-x-4 gap-y-2">
      <Select value={data.node} disabled={disabled} onValueChange={onSelect}>
        <SelectTrigger
          aria-label={t("settings.sectionServer")}
          className="w-full min-w-0 gap-2 text-left sm:w-80"
        >
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {[...new Set([data.local, ...data.nodes, data.node])].map((id) => (
            <SelectItem key={id} value={id}>
              {id}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <details className="open:w-full">
        <summary className="cursor-pointer py-2 text-sm text-muted-foreground">
          {t("runtime.addNode")}
        </summary>
        <form
          className="flex max-w-80 gap-2 pt-1"
          onSubmit={(event) => {
            event.preventDefault();
            const node = target.trim();
            if (disabled || !node) return;
            onAdd(node);
            setTarget("");
          }}
        >
          <Input
            disabled={disabled}
            aria-label={t("runtime.addNode")}
            placeholder="host@0.0.0.0:8080"
            value={target}
            onChange={(event) => setTarget(event.target.value)}
          />
          <Button
            type="submit"
            disabled={disabled || !target.trim()}
            variant="outline"
            size="icon"
            className="shrink-0"
            aria-label={t("common.create")}
          >
            <Check />
          </Button>
        </form>
      </details>
    </div>
  );
}
