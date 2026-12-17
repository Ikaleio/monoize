import { createContext, useContext } from "react";

export const Cursor = createContext<{
  at: number | null;
  source: string;
  move: (at: number | null, source: string) => void;
} | null>(null);

export function useCursor() {
  const cursor = useContext(Cursor);
  if (!cursor) throw new Error("Usage plots must be rendered inside Linked");
  return cursor;
}
