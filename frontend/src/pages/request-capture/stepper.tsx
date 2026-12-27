import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronUp } from "lucide-react";
import { Button } from "@/components/ui/button";

interface StepperProps {
  label: string;
  /** Null before the first step. */
  position: number | null;
  total: number;
  onChange: (position: number) => void;
}

/** Walks through places in a long list, and starts over at its ends. */
export function Stepper({ label, position, total, onChange }: StepperProps) {
  const { t } = useTranslation();
  const step = (by: 1 | -1) => {
    if (position === null) onChange(by === 1 ? 0 : total - 1);
    else onChange((position + by + total) % total);
  };
  return (
    <div
      role="group"
      aria-label={label}
      className="flex items-center gap-1 text-xs text-muted-foreground"
    >
      <span>{label}</span>
      <span aria-live="polite" className="min-w-10 text-center tabular-nums">
        {position === null ? total : `${position + 1} / ${total}`}
      </span>
      <Button
        type="button"
        variant="ghost"
        size="icon"
        className="sm:size-8"
        disabled={total === 0}
        aria-label={t("capture.previous")}
        onClick={() => step(-1)}
      >
        <ChevronUp aria-hidden="true" />
      </Button>
      <Button
        type="button"
        variant="ghost"
        size="icon"
        className="sm:size-8"
        disabled={total === 0}
        aria-label={t("capture.next")}
        onClick={() => step(1)}
      >
        <ChevronDown aria-hidden="true" />
      </Button>
    </div>
  );
}
