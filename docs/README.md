# Monoize documentation site

A [Fumadocs](https://fumadocs.dev) site on Next.js, exported as static files.

```bash
bun install
bun run dev          # http://localhost:3000
bun run types:check
bun run build        # writes out/
```

- Pages live in `content/docs`, as `<slug>.zh.mdx` in Simplified Chinese and `<slug>.mdx` in English. Change both together. The sidebar order is in `meta.zh.json` and `meta.json`.
- Other languages go next to them as `<slug>.zh-TW.mdx` and `<slug>.ja.mdx`. Until a page exists, that locale shows the Chinese one with a notice.
- Dashboard labels use the exact text of `frontend/src/locales/`: 「标签」 in Chinese, **Label** in English. English pages use bold for nothing else.
- Link between pages with relative paths and no locale, such as `[Pricing](./pricing.mdx)`.
- `public/videos/<zh|en>/` holds the console recordings on the landing page, one `.mp4` and one `.webp` still per task and theme. `public/images/<zh|en>/home-*.webp` holds its screenshots. Capture them again when those pages of the dashboard change.
- `lib/upload-measurement.json` holds the chart on the landing page: bytes per request while the real Claude Code ran one task through Monoize in front of a fake upstream, once over HTTP and once with `auto_prefix`. Measure it again instead of editing it.
- Landing page copy is in `lib/home-content.ts`, interface labels in `lib/translations.ts`.
- Link preview images are drawn during the build by `lib/share-card.tsx`. It downloads the glyphs from Google Fonts, so the build needs network access.
- Visual rules are in the "Documentation site" section of `../DESIGN_SYSTEM.md`.
