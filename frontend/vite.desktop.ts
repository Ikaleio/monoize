import { resolve } from "node:path";
import type { UserConfig } from "vite";
import * as features from "./src/features/desktop.ts";
import { inlineFeatures } from "./vite.features.ts";
import { trimTexts } from "./vite.texts.ts";

const root = import.meta.dirname;

/**
 * The desktop build: the same app with the features of `src/features/desktop.ts`.
 * It must not ask the network for anything but the dashboard API.
 */
export const desktopConfig: UserConfig = {
  plugins: [inlineFeatures(features), trimTexts(["en", "zh", "zh-TW", "ja"])],
  resolve: {
    alias: [
      {
        find: /^@\/features$/,
        replacement: resolve(root, "src/features/desktop.ts"),
      },
      {
        find: /^@\/fonts\.css$/,
        replacement: resolve(root, "src/features/fonts/fonts.css"),
      },
    ],
  },
  build: {
    outDir: "dist-desktop",
    rolldownOptions: {
      treeshake: {
        // Lists that these modules compute when they load would keep them in the bundle after the
        // last use is gone. None of them is imported only for what it does.
        moduleSideEffects: [
          {
            test: /[\\/]src[\\/](?:components|pages)[\\/].*\.tsx?$/,
            sideEffects: false,
          },
        ],
      },
    },
  },
};
