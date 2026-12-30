import { createContext } from "react";
import { clearPlaygroundPrefs, syncPlaygroundPrefsOwner } from "./prefs";
import type { PlaygroundSession } from "./session";

// The layout must not import the AI SDK or start a chat before the first visit.
export class PlaygroundScope {
  private session?: PlaygroundSession;
  private mounted = false;
  private readonly userId: string;

  constructor(userId: string) {
    this.userId = userId;
    // Purge another user's stored preferences before a new Playground session reads them.
    syncPlaygroundPrefsOwner(userId);
  }

  open(create: () => PlaygroundSession) {
    return (this.session ??= create());
  }

  mount() {
    this.mounted = true;
    return () => {
      this.mounted = false;
      // Strict Mode immediately remounts effects on the same scope.
      queueMicrotask(() => {
        if (this.mounted) return;
        this.session?.dispose();
        this.session = undefined;
        // The user can sign out on another page without revisiting Playground.
        clearPlaygroundPrefs(this.userId);
      });
    };
  }
}

export const PlaygroundContext = createContext<PlaygroundScope | null>(null);
