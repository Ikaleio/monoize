# Monoize frontend

Run the following commands from `frontend/` with the Bun version pinned in `package.json`. The local `bunfig.toml` selects the Bun runtime for package scripts.

| Command | Purpose |
| --- | --- |
| `bun install --frozen-lockfile` | Install the locked dependencies |
| `bun run dev` | Start Vite with React Fast Refresh |
| `bun run typecheck` | Check the app and Vite config with native TypeScript |
| `bun run lint` | Run the full Oxlint configuration |
| `bun run build` | Build production assets into `dist/` with Vite 8 and Rolldown |
| `bun run preview` | Preview the production build |

Set `VITE_API_TARGET` to change the development proxy target. It defaults to `http://127.0.0.1:8080`.

Vite 8 bundles Rolldown. The build keeps Vite 7's browser targets and separates the React framework and translations from application code so browsers can cache them independently. Keep the AI SDK and Prettier out of the login page's initial imports.

## Lint policy

`.oxlintrc.json` lists the rules and levels explicitly. Oxlint handles JavaScript, TypeScript, Fast Refresh, Rules of Hooks and exhaustive dependencies. The React compiler checks use `eslint-plugin-react-hooks` through Oxlint's JavaScript plugin interface under the name `react-hooks-js`. This keeps the compiler checks for configuration, gating and component factories. The parser rejects legacy octal literals in modules.

Run `bun run oxlint --print-config` to inspect the effective rules. When editing the policy, keep Fast Refresh's constant-export option and the warning levels for exhaustive dependencies, incompatible libraries and unsupported syntax.
