export type RuntimeValue = string | number | null;

export interface RuntimeSettings {
  effective?: Record<string, number | null> | null;
  node: string;
  local: string;
  nodes: string[];
  sqlite: boolean;
  revision: string | null;
  values: Record<string, RuntimeValue>;
  defaults: Record<string, string | number>;
  bounds: Record<string, [number, number]>;
  secrets: string[];
  configured: string[];
}
