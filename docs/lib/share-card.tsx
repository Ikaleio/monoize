import { ImageResponse } from "next/og";
import type { Locale } from "./i18n";
import { appName } from "./shared";

/** Regional cut of Noto CJK, so that shared characters get the glyph shapes of the locale. */
const notoRegion: Record<Locale, "SC" | "TC" | "JP"> = {
  en: "SC",
  zh: "SC",
  "zh-TW": "TC",
  ja: "JP",
};

/** Fetches only the glyphs of `text`. The npm packages ship WOFF2, which `ImageResponse` cannot read. */
async function loadFont(family: string, weight: 400 | 600, text: string) {
  const query = new URLSearchParams({
    family: `${family}:wght@${weight}`,
    text,
  });
  const css = await fetch(`https://fonts.googleapis.com/css2?${query}`);
  const url = (await css.text()).match(
    /url\((.+?)\) format\('truetype'\)/,
  )?.[1];
  if (!url) throw new Error(`Google Fonts returned no TrueType for ${family}`);

  const font = await fetch(url);
  if (!font.ok) throw new Error(`Could not download ${family}: ${font.status}`);
  return font.arrayBuffer();
}

function Mark({ width }: { width: number }) {
  return (
    <svg viewBox="0 0 112 84" width={width} height={width * 0.75}>
      <path
        fill="#ffffff"
        d="M0 84V42A42 42 0 0 1 42 0H54V12.606Q70 18 70 42V84H42V28A14 14 0 0 0 28 42V84Z"
      />
      <path
        fill="#8d9be3"
        d="M54 12.606A42 42 0 0 1 84 0H112V84H84V28A14 14 0 0 0 70 42A35 35 0 0 0 54 12.606Z"
      />
    </svg>
  );
}

/**
 * Link preview image. The mark stands on the bottom edge.
 * Without a description, as on the landing page, the title and the mark grow.
 */
export async function renderShareCard({
  title,
  description,
  locale,
}: {
  title: string;
  description?: string;
  locale: Locale;
}) {
  const region = notoRegion[locale];
  const [display, sans] = await Promise.all([
    loadFont(`Noto Serif ${region}`, 600, title + appName),
    description && loadFont(`Noto Sans ${region}`, 400, description),
  ]);

  return new ImageResponse(
    <div
      style={{
        display: "flex",
        flexDirection: "column",
        justifyContent: "space-between",
        width: "100%",
        height: "100%",
        padding: "64px 80px 0",
        backgroundColor: "#4658a8",
        color: "#ffffff",
        fontFamily: "display",
      }}
    >
      <div style={{ display: "flex", flexDirection: "column", gap: 24 }}>
        <div
          style={{
            fontSize: description ? 80 : 100,
            lineHeight: 1.2,
            whiteSpace: "pre-wrap",
          }}
        >
          {/* The renderer loses count of the line width after a zero-width space. */}
          {title.replace(/\u200b\s*/g, "\n")}
        </div>
        {description && (
          <div
            style={{
              fontFamily: "sans",
              fontSize: 38,
              lineHeight: 1.5,
              color: "rgba(255, 255, 255, 0.8)",
            }}
          >
            {description}
          </div>
        )}
      </div>
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "flex-end",
        }}
      >
        <div style={{ paddingBottom: 48, fontSize: 52, lineHeight: 1 }}>
          {appName}
        </div>
        <Mark width={description ? 176 : 384} />
      </div>
    </div>,
    {
      width: 1200,
      height: 630,
      fonts: [
        { name: "display", data: display, weight: 600 },
        ...(sans ? [{ name: "sans", data: sans, weight: 400 as const }] : []),
      ],
    },
  );
}
