import { useContext, useState, useSyncExternalStore } from "react";
import { Chat } from "@ai-sdk/react";
import type { UIMessage } from "ai";
import { toast } from "sonner";
import i18n from "@/i18n";
import type { ComposerAttachment, ImageSelection } from "./message-operations";
import { MonoizeChatTransport } from "./chat-transport";
import { PlaygroundContext } from "./session-context";
import {
  emptyModel,
  loadPlaygroundPrefs,
  writePref,
  type ModelTarget,
  type PlaygroundPrefs,
  type PreferenceName,
} from "./prefs";

export type SourceTab = "channels" | "groups" | "keys";

interface PlaygroundState {
  text: string;
  attachments: ComposerAttachment[];
  base?: ImageSelection;
  tab: SourceTab;
  prefs: PlaygroundPrefs;
  lastImageModel?: ModelTarget;
  reconciled?: string;
}

export class PlaygroundSession {
  readonly transport = new MonoizeChatTransport();
  readonly chat = new Chat<UIMessage>({ transport: this.transport });
  private listeners = new Set<() => void>();
  private state: PlaygroundState = {
    text: "",
    attachments: [],
    tab: "channels",
    prefs: loadPlaygroundPrefs(),
  };

  subscribe = (notify: () => void) => {
    this.listeners.add(notify);
    return () => this.listeners.delete(notify);
  };

  snapshot = () => this.state;

  update(patch: Partial<PlaygroundState>) {
    this.state = { ...this.state, ...patch };
    this.listeners.forEach((notify) => notify());
  }

  setPref = (name: PreferenceName, value: string) => {
    const { prefs } = this.state;
    if (prefs[name] === value) return;
    writePref(name, value);
    this.update({ prefs: { ...prefs, [name]: value } });
  };

  chooseModel = ({ id, kind, image_input }: ModelTarget) => {
    const model = { id, kind, image_input };
    const { prefs, lastImageModel, attachments } = this.state;
    const accepted =
      kind === "image"
        ? attachments.filter(({ file }) => file.type.startsWith("image/"))
        : attachments;
    if (accepted.length !== attachments.length)
      toast.error(i18n.t("playground.imageFilesOnly"));
    writePref("model", id ? JSON.stringify(model) : "");
    this.update({
      prefs: { ...prefs, model },
      attachments: accepted,
      lastImageModel: kind === "chat" ? lastImageModel : model,
    });
  };

  reconcile(source: string, models: ModelTarget[]) {
    const { prefs, reconciled } = this.state;
    if (source !== prefs.source) return;
    const selected = models.find(({ id }) => id === prefs.model.id);
    if (
      selected &&
      (reconciled !== source ||
        selected.kind !== prefs.model.kind ||
        selected.image_input !== prefs.model.image_input)
    ) {
      this.chooseModel(selected);
    } else if (!selected && reconciled !== source) {
      this.chooseModel(models.length === 1 ? models[0] : emptyModel);
    }
    if (reconciled !== source) this.update({ reconciled: source });
  }

  dispose() {
    void this.chat.stop();
    this.chat.messages = [];
    this.chat.clearError();
    this.state = {
      ...this.state,
      text: "",
      attachments: [],
      base: undefined,
    };
  }
}

export function usePlaygroundSession() {
  const scope = useContext(PlaygroundContext);
  if (!scope) throw new Error("Playground requires an authenticated dashboard");
  const [session] = useState(() => scope.open(() => new PlaygroundSession()));
  const state = useSyncExternalStore(session.subscribe, session.snapshot);
  return { session, state };
}
