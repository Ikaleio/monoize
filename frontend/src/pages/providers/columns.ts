import * as features from "@/features";

/** The grid of the Providers table from `md` up, for its header and its rows. */
export const PROVIDER_COLUMNS = features.groups
  ? "md:grid-cols-[4.25rem_minmax(0,1.9fr)_minmax(0,0.85fr)_7.75rem_3.5rem_10rem]"
  : "md:grid-cols-[4.25rem_minmax(0,1fr)_7.75rem_3.5rem_10rem]";
