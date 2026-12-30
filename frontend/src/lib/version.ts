declare const __MONOIZE_BUILD__: {
  version: string;
  /** Absent when the sources were built outside a Git checkout. */
  commit?: string;
  time: string;
};

/** What this page was built from, set by the Vite config. */
export const build = __MONOIZE_BUILD__;
