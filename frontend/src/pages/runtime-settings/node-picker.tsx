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

/** Chooses the node whose settings are shown, or names one that has none yet. */
export function NodePicker({
  data,
  dirty,
  saving,
  onSelect,
  onAdd,
}: {
  data: RuntimeSettings;
  dirty: boolean;
  saving: boolean;
  onSelect: (node: string) => void;
  onAdd: (node: string) => void;
}) {
  const { t } = useTranslation();
  const [target, setTarget] = useState("");
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-2 md:contents">
      <Select
        value={data.node}
        disabled={dirty || saving}
        onValueChange={onSelect}
      >
        <SelectTrigger
          aria-label={t("runtime.nodes")}
          className="min-w-0 gap-2 text-left max-md:h-10 max-md:w-0 max-md:flex-1"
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
      <details className="max-md:open:w-full">
        <summary className="cursor-pointer text-xs text-muted-foreground max-md:py-3">
          {t("runtime.addNode")}
        </summary>
        <form
          className="flex gap-1 md:mt-2"
          onSubmit={(e) => {
            e.preventDefault();
            if (!dirty && target.trim()) {
              onAdd(target.trim());
              setTarget("");
            }
          }}
        >
          <Input
            disabled={dirty}
            aria-label={t("runtime.addNode")}
            placeholder="host@0.0.0.0:8080"
            value={target}
            onChange={(e) => setTarget(e.target.value)}
          />
          <Button
            disabled={dirty || !target.trim()}
            variant="outline"
            size="icon"
            aria-label={t("common.create")}
          >
            <Check />
          </Button>
        </form>
      </details>
    </div>
  );
}
