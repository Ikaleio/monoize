/**
 * What this build contains. The build replaces each name by its value and drops the code behind a
 * name that is off, so ask only `features.x`, and never which product the code runs in.
 *
 * This is the console's list. `vite build --mode desktop` resolves `@/features` to `./desktop`.
 */

/** Sign-in, users, the user menu, account settings and the site's public settings. */
export const accounts: boolean = true;
export const apiKeys: boolean = true;
export const groups: boolean = true;
/** Model prices and metadata, and what a request costs. */
export const prices: boolean = true;
/** Plans, payments and the wallet. */
export const billing: boolean = true;
/** Usage over time: the home page and the system dashboard. */
export const usage: boolean = true;
export const announcements: boolean = true;
export const playground: boolean = true;
export const marketplace: boolean = true;
/** The address each request came from, as a column of the log. */
export const clientIps: boolean = true;
/** Recordings of whole requests. */
export const capture: boolean = true;
/** The pages that edit capability rules and custom transforms. The provider dialog has its own part. */
export const capabilityRules: boolean = true;
export const customTransforms: boolean = true;
/** Settings that each server node stores for itself, such as its memory limits and addresses. */
export const serverSettings: boolean = true;
/** Named orders of providers, one of which is in use. */
export const profiles: boolean = false;
/**
 * Keys are kept in the config file. A write names the state of the file it is based on, a key may
 * have no name or come from an environment variable, and requests without a key can be allowed.
 */
export const fileKeys: boolean = false;
/** Coding tools on this computer that can be pointed at this gateway. */
export const clients: boolean = false;
/** The page runs in a window of its own, which can also install and start the service. */
export const shell: boolean = false;

/** The entries of the system settings, or null for all of them. */
export const settingEntries: readonly string[] | null = null;
