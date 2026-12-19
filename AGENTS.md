# Monoize Repository Rules

## Canonical URP ownership

- Use typed URP fields whenever URP can represent the value; add a typed URP field when shared protocol semantics need a new representation.
- Do not use internal fields or native replay snapshots to bypass typed URP, and do not keep a second copy of text, summary, instruction, or request-control data in internal fields.
- Keep only unknown fields, source provenance, and native shape metadata in adapter extras. Typed values (including deletion and absence) take precedence over replay metadata.

## Backend and workspace layout

- Place SeaORM migrations under `src/migration/` and register them in `src/migration/mod.rs`. Do not introduce Drizzle commands.
- Put one-off reports, diagnostic captures, experiments, and machine-specific scripts under ignored `artifacts/` paths; never commit them.

## Frontend

- Run frontend commands from `frontend/` with Bun (`bun install`, `bun add <package>`, `bun run <script>`), and add shadcn components with `bunx --bun shadcn@latest add <component>`.
- Do not edit `package.json` manually to install dependencies or hand-copy shadcn components. Preserve local customizations if the CLI proposes an overwrite.
- Prefer SWR for data fetching. Provide a skeleton during loading or hydration, and use optimistic updates for user-triggered mutations so fresh data renders without reopening or refreshing.

## Code comments

- Write all code comments in English.
- Comment only reasoning, counter-intuitive behavior, non-obvious invariants, complexity guarantees, or trade-offs; do not repeat the code. Use docstrings on public APIs.

## Git hooks, limits, and tests

- Local Git hooks live in `.githooks` (enable on new clones with `git config --local core.hooksPath .githooks`).
- Pre-commit limits: Rust files ≤ 800 lines, JS/TS ≤ 700 lines, test files ≤ 1200 lines (do not grow files already over the limit); functions ≤ 120 lines, ≤ 7 parameters, and ≤ 5 nested block levels.
- Pre-push checks outgoing commits for new 100-token duplicates, dependency licenses/sources/advisories (`cargo-deny`), and Clippy warnings.
- Never bypass hooks with `--no-verify`, relax limits, add exemptions, compress formatting, or split files into numbered fragments; fix the underlying code.
- Do not add or write tests unless explicitly requested.
