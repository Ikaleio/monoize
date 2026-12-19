import type { ReactNode } from "react";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";

interface SwitchFieldProps {
  id: string;
  label: ReactNode;
  description?: ReactNode;
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  className?: string;
}

/**
 * Standard bordered form switch row: title and muted description on the left,
 * switch on the right.
 */
export function SwitchField({
  id,
  label,
  description,
  checked,
  onCheckedChange,
  disabled,
  className,
}: SwitchFieldProps) {
  const descId = description ? `${id}-description` : undefined;
  return (
    <div
      className={cn(
        "flex items-center justify-between gap-4 rounded-lg border bg-card p-3.5",
        className,
      )}
    >
      <div className="min-w-0 flex-1 space-y-1">
        <Label htmlFor={id} className="block leading-snug">
          {label}
        </Label>
        {description ? (
          <p id={descId} className="text-sm text-muted-foreground">
            {description}
          </p>
        ) : null}
      </div>
      <Switch
        id={id}
        checked={checked}
        disabled={disabled}
        aria-describedby={descId}
        onCheckedChange={onCheckedChange}
      />
    </div>
  );
}

interface SectionCardProps {
  title: ReactNode;
  titleId?: string;
  description?: ReactNode;
  control?: ReactNode;
  children?: ReactNode;
  className?: string;
}

/**
 * Bordered form section with a responsive header row (title/description on the
 * left, mode selector or inline control on the right) and optional body below.
 */
export function SectionCard({
  title,
  titleId,
  description,
  control,
  children,
  className,
}: SectionCardProps) {
  return (
    <div className={cn("space-y-3 rounded-lg border bg-card p-3.5", className)}>
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <div className="min-w-0 flex-1 space-y-1">
          <div id={titleId} className="text-sm font-medium leading-snug">
            {title}
          </div>
          {description ? (
            <p className="text-sm text-muted-foreground">{description}</p>
          ) : null}
        </div>
        {control ? <div className="shrink-0">{control}</div> : null}
      </div>
      {children}
    </div>
  );
}
