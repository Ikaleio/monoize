import { normalizePlaygroundImageQuality } from "./image-quality";

export type ModelKind = "chat" | "mixed" | "image";
export interface ModelTarget {
  id: string;
  kind: ModelKind;
  image_input: boolean | null;
}

export const emptyModel: ModelTarget = {
  id: "",
  kind: "chat",
  image_input: null,
};

const keys = {
  owner: "playground_user",
  source: "playground_source",
  model: "playground_model",
  imageSize: "playground_image_size",
  imageQuality: "playground_image_quality",
  imageHistory: "playground_image_history",
  temperature: "playground_temperature",
  maxTokens: "playground_max_tokens",
  systemPrompt: "playground_system_prompt",
};

const legacy = [
  "playground_api_key",
  "playground_group",
  "playground_api_key_id",
  "playground_chat_model",
  "playground_image_model",
];
export type PreferenceName = Exclude<keyof typeof keys, "model" | "owner">;
export type PlaygroundPrefs = Record<PreferenceName, string> & {
  model: ModelTarget;
};

function readPref(name: keyof typeof keys) {
  try {
    return localStorage.getItem(keys[name]) ?? "";
  } catch {
    return "";
  }
}

function readModel(): ModelTarget {
  const raw = readPref("model");
  if (raw) {
    try {
      const model = JSON.parse(raw);
      if (
        typeof model?.id === "string" &&
        ["chat", "mixed", "image"].includes(model.kind)
      )
        return model;
    } catch {
      // Before separate chat and image preferences this key held a bare name.
    }
    writePref("model", "");
  }
  return emptyModel;
}

export function writePref(name: keyof typeof keys, value: string) {
  if (name === "source" && value.startsWith("channel:")) return;
  try {
    if (value) localStorage.setItem(keys[name], value);
    else localStorage.removeItem(keys[name]);
  } catch {
    // Storage is optional. The session still owns the active values.
  }
}

function purge(names: string[]) {
  try {
    for (const key of names) localStorage.removeItem(key);
  } catch {
    // Storage may be unavailable.
  }
}

export function syncPlaygroundPrefsOwner(userId: string) {
  try {
    if (localStorage.getItem(keys.owner) !== userId) {
      purge([...Object.values(keys), ...legacy]);
      localStorage.setItem(keys.owner, userId);
    }
  } catch {
    // Storage may be unavailable.
  }
}

export function clearPlaygroundPrefs(userId?: string) {
  try {
    if (userId && localStorage.getItem(keys.owner) !== userId) return;
  } catch {
    return;
  }
  purge(Object.values(keys));
}

export function loadPlaygroundPrefs(): PlaygroundPrefs {
  purge(legacy);
  const source = readPref("source");
  return {
    source: !source || source.startsWith("channel:") ? "auto" : source,
    model: readModel(),
    imageSize: readPref("imageSize"),
    imageQuality: normalizePlaygroundImageQuality(readPref("imageQuality")),
    imageHistory: readPref("imageHistory") || "on",
    temperature: readPref("temperature"),
    maxTokens: readPref("maxTokens"),
    systemPrompt: readPref("systemPrompt"),
  };
}
