import { useEffect, useState, type ReactNode } from "react";
import { PlaygroundContext, PlaygroundScope } from "./session-context";

export function PlaygroundSessionProvider({
  userId,
  children,
}: {
  userId: string;
  children: ReactNode;
}) {
  const [scope] = useState(() => new PlaygroundScope(userId));
  useEffect(() => scope.mount(), [scope]);
  return (
    <PlaygroundContext.Provider value={scope}>
      {children}
    </PlaygroundContext.Provider>
  );
}
