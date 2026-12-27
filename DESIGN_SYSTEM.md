# Monoize Design System

This document describes the Monoize visual language for designers, developers, and coding agents. Token values live in `frontend/src/index.css`; the docs site mirrors them in `docs/app/global.css`.

## Color

Use semantic tokens. Do not use raw Tailwind palette colors for repeated semantic states.

### Base tokens

| Token | Light | Dark | Use |
| --- | --- | --- | --- |
| `background` | `hsl(0 0% 98.431%)` | `hsl(0 0% 6.667%)` | Page background |
| `foreground` | `hsl(0 0% 9%)` | `hsl(0 0% 93%)` | Body text |
| `card` | `hsl(0 0% 100%)` | `hsl(0 0% 9.412%)` | Card surfaces |
| `border` | `hsl(0 0% 90%)` | `hsl(0 0% 14.902%)` | Borders and separators |
| `primary` | `#4658a8` | `#8d9be3` | Brand accent, primary actions, links, active navigation, focus rings |
| `primary-foreground` | `#ffffff` | `#171717` | Text and icons on primary buttons |
| `wallet-action` | `primary` | `primary` | Wallet primary buttons |
| `wallet-action-foreground` | `primary-foreground` | `primary-foreground` | Wallet primary button labels |
| `muted` | `hsl(0 0% 96%)` | `hsl(0 0% 12.549%)` | Subdued surfaces |

Use neutral gray surfaces and one indigo accent. Reserve other hues for status indicators and charts.

### Semantic status tokens

Error notices use `error-foreground`, `error-soft`, and `error-border`. Keep their text contrast at least 4.5:1 in both themes. Keep destructive button colors separate.

Each status has four forms: base, `-foreground` (text), `-soft` (background), and `-border`.

| Status | Light base | Dark base |
| --- | --- | --- |
| `success` | `hsl(142 76% 28%)` | `hsl(142 69% 58%)` |
| `warning` | `hsl(32 95% 36%)` | `hsl(45 93% 68%)` |
| `info` | `hsl(199 89% 32%)` | `hsl(199 89% 68%)` |
| `destructive` | `hsl(0 84% 60%)` | dark-tuned variant |

Rules:

- Text on a `-soft` background must reach a contrast ratio of at least 4.5:1 in both themes.
- Write status UI with the tokens (`bg-success-soft text-success-foreground border-success-border`). Never write `bg-green-100 text-green-800`.

### Charts

Chart series colors come from `--chart-1` through `--chart-16`. Assign a stable initial color per model. Resolve collisions within the current series before reusing a color.
Use the primary accent for the first series and a muted teal for the sixteenth. Keep them distinct in both themes.

## Typography

Monoize uses three font stacks. Set them through the CSS variables; do not hard-code font names in components.

| Variable | Stack | Use |
| --- | --- | --- |
| `--font-display` | `Noto Serif SC`, `Source Han Serif SC`, serif | Page titles, brand headings |
| `--font-sans-cjk` | `Noto Sans SC`, `PingFang SC`, `Microsoft YaHei`, `Segoe UI`, sans-serif | Body text |
| `--font-code` | `Sarasa Mono SC`, `SF Mono`, `Menlo`, `Consolas`, monospace | Code, IDs, model names |

Rules:

- Page titles use `font-display`.
- Card titles render as `text-base font-semibold leading-none tracking-tight`.
- Table cells in one table share one font size. Do not mix arbitrary smaller sizes between sibling cells.
- Badge text uses `font-medium` and never wraps.
- Button labels, including small buttons, use at least 0.875rem.
- Dashboard descriptions and API information use at least 0.875rem.
- Reserve 0.75rem text for chart ticks, chart tooltips, and dense table metadata.

## Surfaces

- Use the plain `background` surface for the dashboard and the documentation site.
- Cards are static surfaces. No hover shadow, no hover transform, unless the call site opts in.
- Badge-shaped containers use `rounded-md`. `rounded-full` is reserved for status dots, avatars, switch parts, and loading indicators.

## Page structure

### Self-explanatory controls

- Give each action one visible entry point per task. Keep shortcuts when they save steps, preserve context, or provide keyboard or touch access.
- Remove copy that repeats a title, value, or button. Keep units, scope, exceptions, fallback behavior, and irreversible consequences.
- Use one meaning for the same visual encoding. Plan progress always represents usage against the limit.
- Make selected states distinct from hover. Provide a visible boundary and expose the state to assistive technology.
- Preserve object identity before secondary metadata. Check the width available after the sidebar, padding, grid gaps, and action columns.
- Keep keyboard and touch access to details. Use a popover for interactive disclosure.

### Page headers

- Add a description only when it changes a decision.
- Outer container: `flex flex-wrap items-center justify-between gap-4`.
- Title container: `min-w-0`; the title truncates when space is insufficient.
- Action container: `flex shrink-0 flex-wrap items-center gap-2`.

### Scroll containers

- An element that scrolls vertically reserves space for its scrollbar, so its content does not move when the scrollbar shows or hides. In the dashboard, add `scrollbar-gutter-stable` to the element, or `scrollbar-gutter-both` if the element centers its content. The dashboard document does not scroll; the docs site reserves the space on `html`.

### Loading states

- Every page renders a skeleton while data loads. Use the shared skeleton components.
- A table page skeleton contains a header skeleton, a toolbar skeleton, and a content skeleton that matches the ready layout.
- A card-grid skeleton repeats card skeletons with the same grid columns as the ready state.

### Empty states

- Use `EmptyState` with a title. Include an icon or guidance when useful. Omit the action if the toolbar already offers it.
- Variants: `card` (bordered surface) and `inline` (no extra surface).

## Dialogs

- Destructive confirmation uses shadcn `AlertDialog`. Never use browser `confirm()`.
- Long dialogs bound their height to the viewport, scroll the body internally, and keep header and footer visible.
- An editor dialog with unsaved edits passes `dirty` to `DialogContent`: outside click, Escape, `DialogCancel`, and the close button then ask "Discard unsaved changes?" instead of closing. Use one `useUnsavedChangesGuard` per page. Keep drafts across tabs. Restoring the original values clears the guard.
- Closing a dialog returns focus to the element that opened it.
- Entity editors wrap their fields in `<form onSubmit>` with a `type="submit"` primary button, so Enter submits.
- Error toasts use `toastApiError` and never show the raw server message.

## Forms

- Use `SwitchField` (`frontend/src/components/ui/form-cards.tsx`) for boolean toggles inside forms: bordered card, label and `text-sm text-muted-foreground` description on the left, `Switch` on the right. Never place a `Switch` to the left of its label or leave a form toggle unbordered between bordered cards.
- Use `SectionCard` with `SegmentedControl` for mutually exclusive modes (for example, `Follow account` vs `Custom order`, or `Never expires` vs `Set date`). Do not use inverted switches or checkboxes to reveal alternative inputs.
- Optional limit and allowlist fields use "leave empty for no limit" uniformly. Do not add a redundant gate switch when an empty list already means unlimited.
- Group selectors (`GroupSingleSelect`, `GroupMultiSelect`, Playground `GroupSelector`) render compact two-line cards (name and billing multiplier on line 1; single-line truncated description with full-text `title` on line 2), search both name and description, and virtualize scrollable lists with `react-virtuoso`.
- Model selectors reuse `ModelBadge` (with `@lobehub/icons` via `ModelIcon`) and virtualize long lists.
- Dense table policy summaries use monochrome square `lucide-react` icon tiles (`size-7` / `26–28px`, capped with a matching monochrome `+N` tile) and a grouped scrollable popover. Never use rainbow badges for non-status policy metadata.
- Use sentence case for form field labels, section headings, and controls, keeping canonical English product nouns (`API Key`, `IP`, `WebSocket`, `Provider`, `Channel`).

## Motion

- All shared motion helpers respect the reduced-motion preference. With reduced motion, animate opacity only or not at all.
- Buttons get hover/press scale only through the shared `AnimatedButton` wrapper: hover `1.02`, tap `0.98`. The wrapper is never a Tab stop.
- Non-interactive rows and decorative elements never get hover transforms. Hover feedback on such rows is a color change only.

## Icons

- Icons come from `lucide-react` or the `@lobehub/icons` provider set.
- Never use emoji as icons.
- The only hand-authored inline SVG is the Monoize brand mark.
- Keep the lowercase `m` on a transparent background. Use the foreground color on the left and the primary accent on the right.
- Set the Monoize name in `font-display` at weight 600.

## Internationalization

- All user-visible copy goes through the i18n system. The frontend supports `en`, `zh`, `zh-TW`, and `ja`.
- Keep product nouns in canonical English in every locale: Provider, Channel, transform type IDs, environment variables, endpoint paths.

## Documentation site

The docs site under `docs/` reuses this design language:

- The Fumadocs theme maps the tokens above onto `--color-fd-*` variables in `docs/app/global.css`. Pages use Fumadocs components. The site does not carry a second component library.
- The landing page opens on a full-width `brand` field with white text. The title says in everyday words what using Monoize is like. The text under it lists the work Monoize takes over. Two figures hang over the lower edge: which clients reach which upstreams, and a measured chart of incremental requests whose caption names the conditions.
- Below the hero comes the web console: one large screenshot, then four cards with recordings or screenshots of daily tasks. Only one recording plays at a time. With reduced motion, nothing moves until the reader asks. Short feature texts follow, and each one links to the page that explains it.
- Lead with what differs from other gateways. Skip what every gateway does. State facts. No slogans, couplets, praise, or trophy numbers. Section titles name the topic.
- Recordings come from a real Monoize instance with demo data, in both themes. Do not draw or mock the console.
- Link preview images use the light `brand` color with white text. The title is at the top in `font-display`, and the brand mark stands on the bottom edge with its left half in white. The landing page image shows only its title and a larger mark.
- Article text stays within 46rem, about 42 Chinese characters per line. Page titles use `font-display`. Section headings use the body font.
- Tables look like console lists: a quiet header, row hairlines, and no column rules.
- Pages exist in Simplified Chinese and English. The English text is written for English readers and does not follow the Chinese sentence by sentence. Other locales show the Chinese page with a notice until it is translated.
- Write the way a colleague would explain it. Start from what the reader wants to get done, use the exact labels from the interface, and skip slogans and summaries.
