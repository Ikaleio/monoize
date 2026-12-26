import Image from "next/image";
import { cn } from "@/lib/cn";
import { consoleLocale, type Locale } from "@/lib/i18n";

/** A console screenshot from public/images/<locale>/home-<name>-<theme>.webp in the reader's theme. */
export function Screenshot({
  name,
  alt,
  locale,
  width,
  height,
  className,
}: {
  name: string;
  alt: string;
  locale: Locale;
  width: number;
  height: number;
  className?: string;
}) {
  return (["light", "dark"] as const).map((theme) => (
    <Image
      key={theme}
      src={`/images/${consoleLocale[locale]}/home-${name}-${theme}.webp`}
      alt={alt}
      width={width}
      height={height}
      className={cn(
        className,
        theme === "light" ? "dark:hidden" : "hidden dark:block",
      )}
    />
  ));
}
