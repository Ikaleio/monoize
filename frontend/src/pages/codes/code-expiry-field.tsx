import { useState } from "react";
import { addDays, startOfDay, type Locale } from "date-fns";
import { enUS, ja, zhCN, zhTW } from "date-fns/locale";
import { CalendarIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { Field, FieldDescription, FieldLabel } from "@/components/ui/field";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import {
  endOfLocalDayIso,
  formatCodeExpiry,
  isEndOfLocalDay,
  parseCodeExpiry,
} from "@/lib/api-codes";
import { formatDate } from "@/lib/format-time";
import { cn } from "@/lib/utils";

const QUICK_DAYS = [7, 30] as const;

function calendarLocale(language: string): Locale {
  if (language === "zh-TW") return zhTW;
  if (language.startsWith("zh")) return zhCN;
  if (language.startsWith("ja")) return ja;
  return enUS;
}

export function CodeExpiryField({
  id,
  value,
  onChange,
  disabled,
}: {
  id: string;
  value: string;
  onChange: (value: string) => void;
  disabled?: boolean;
}) {
  const { t, i18n } = useTranslation();
  const [open, setOpen] = useState(false);
  const today = startOfDay(new Date());
  const selected = parseCodeExpiry(value);
  const hasExactTime = selected !== undefined && !isEndOfLocalDay(selected);
  const selectedDay =
    selected && isEndOfLocalDay(selected) ? formatDate(selected) : "";

  const selectDate = (date: Date) => {
    onChange(endOfLocalDayIso(date));
    setOpen(false);
  };

  return (
    <Field className="min-w-0 gap-2">
      <FieldLabel htmlFor={id}>{t("codes.expires")}</FieldLabel>
      <Popover open={open && !disabled} onOpenChange={setOpen} modal>
        <PopoverTrigger asChild>
          <Button
            id={id}
            name="expires_at"
            type="button"
            variant="outline"
            disabled={disabled}
            aria-describedby={`${id}-help`}
            className={cn(
              "h-9 w-full justify-start gap-2 font-normal tabular-nums",
              !value && "text-muted-foreground",
            )}
          >
            <CalendarIcon
              aria-hidden
              className="size-4 shrink-0 text-muted-foreground"
            />
            <span className="truncate">
              {value
                ? formatCodeExpiry(value, t("apiKeys.noExpiry"))
                : t("codes.pickDate")}
            </span>
          </Button>
        </PopoverTrigger>
        <PopoverContent className="w-auto p-2" align="start">
          <Calendar
            mode="single"
            required
            selected={selected}
            defaultMonth={selected ?? today}
            disabled={{ before: today }}
            locale={calendarLocale(i18n.language)}
            onSelect={(day) => {
              if (day) selectDate(day);
            }}
          />
        </PopoverContent>
      </Popover>
      <div
        className="flex flex-wrap gap-1.5"
        role="group"
        aria-label={t("codes.expires")}
      >
        {QUICK_DAYS.map((days) => {
          const target = addDays(today, days);
          const active = selectedDay === formatDate(target);
          return (
            <Button
              key={days}
              type="button"
              size="sm"
              variant="outline"
              disabled={disabled}
              aria-pressed={active}
              className={cn(
                "h-8 px-2.5 text-sm",
                active &&
                  "border-primary bg-primary/10 text-primary hover:bg-primary/15 hover:text-primary",
              )}
              onClick={() => onChange(endOfLocalDayIso(target))}
            >
              {t("accessTokens.days", { days })}
            </Button>
          );
        })}
        <Button
          type="button"
          size="sm"
          variant="outline"
          disabled={disabled}
          aria-pressed={!value}
          className={cn(
            "h-8 px-2.5 text-sm",
            !value &&
              "border-primary bg-primary/10 text-primary hover:bg-primary/15 hover:text-primary",
          )}
          onClick={() => onChange("")}
        >
          {t("apiKeys.noExpiry")}
        </Button>
      </div>
      <FieldDescription id={`${id}-help`}>
        {t(hasExactTime ? "codes.exactExpiryHint" : "codes.expiryHelp")}
      </FieldDescription>
    </Field>
  );
}
