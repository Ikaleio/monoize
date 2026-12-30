import type { FileUIPart, UIMessage } from "ai";

let seq = 0;
export function playgroundMessageId() {
  return `${Date.now()}_${++seq}`;
}

export interface ComposerAttachment {
  id: string;
  file: File;
  url: string;
}

/** References, not another copy of a generated image, travel with the user turn. */
export interface ImageSelection {
  ids: string[];
  asInput: boolean;
}

export interface AnswerMetadata {
  requestId: string | null;
  image: boolean;
  replyTo?: string;
  previous?: string[];
}

export function isPicture(
  part: UIMessage["parts"][number],
): part is FileUIPart {
  return part.type === "file" && part.mediaType.startsWith("image/");
}

export function pictureId(part: FileUIPart) {
  return String(part.providerMetadata?.openai?.itemId);
}

export function selectedPictures(messages: UIMessage[], ids: string[]) {
  if (!ids.length) return [];
  const found: FileUIPart[] = [];
  for (const message of messages) {
    if (message.role !== "assistant" || !message.metadata) continue;
    for (const part of message.parts) {
      if (isPicture(part) && ids.includes(pictureId(part))) found.push(part);
    }
  }
  return found;
}

export function imageSelection(messages: UIMessage[]): ImageSelection {
  for (let index = messages.length - 1; index >= 0; index--) {
    const message = messages[index];
    if (message.role === "user" && message.metadata)
      return message.metadata as ImageSelection;
    if (message.role !== "assistant" || !message.metadata) continue;
    const pictures = message.parts.filter(isPicture);
    // A text answer, such as a question about the picture, keeps the picture that it was about.
    if (pictures.length)
      return { ids: pictures.map(pictureId), asInput: false };
  }
  return { ids: [], asInput: false };
}

/** A deleted intermediate picture must not sever the older context of its descendants. */
export function removeMessage(messages: UIMessage[], id: string) {
  const removed = messages.find((message) => message.id === id);
  const remaining = messages.filter((message) => message.id !== id);
  if (removed?.role !== "assistant") return remaining;
  const deleted = removed.parts.filter(isPicture).map(pictureId);
  if (!deleted.length) return remaining;
  const previous = (removed.metadata as AnswerMetadata | undefined)?.previous;
  return remaining.map((message) => {
    if (message.role !== "assistant") return message;
    const metadata = message.metadata as AnswerMetadata | undefined;
    if (!metadata?.previous?.some((value) => deleted.includes(value)))
      return message;
    const next = Array.from(
      new Set([
        ...metadata.previous.filter((value) => !deleted.includes(value)),
        ...(previous ?? []),
      ]),
    );
    return { ...message, metadata: { ...metadata, previous: next } };
  });
}

const HISTORY =
  "Earlier requests, for context. The attached image is the current result. Keep what still applies and do not start over:";
const INSTRUCTION = "\n\nDo this now:\n";

function words(message: UIMessage) {
  return message.parts
    .filter((part) => part.type === "text")
    .map((part) => part.text)
    .join("\n");
}

function characters(value: string) {
  let count = 0;
  for (let i = 0; i < value.length && count <= 32000; i++) {
    if (value.codePointAt(i)! > 0xffff) i++;
    count++;
  }
  return count;
}

/** Follow the selected picture's ancestry, not later edits of a different branch. */
export function imagePrompt(messages: UIMessage[], base: string[]) {
  const current = words(messages[messages.length - 1]);
  if (!base.length) return current;
  let room = 32000 - HISTORY.length - INSTRUCTION.length - characters(current);
  const instructions: string[] = [];
  let wanted = base;
  for (let i = messages.length - 2; i > 0 && wanted.length && room > 0; i--) {
    const answer = messages[i];
    if (
      answer.role !== "assistant" ||
      !answer.parts.some(
        (part) => isPicture(part) && wanted.includes(pictureId(part)),
      )
    )
      continue;
    const user = messages[i - 1];
    const meta = answer.metadata as AnswerMetadata | undefined;
    wanted = meta?.previous ?? [];
    if (user.role !== "user" || meta?.replyTo !== user.id) continue;
    const text = words(user);
    if (!text.trim()) continue;
    room -= characters(text) + 3;
    if (room < 0) break;
    instructions.push(`\n- ${text}`);
  }
  if (!instructions.length) return current;
  return HISTORY + instructions.reverse().join("") + INSTRUCTION + current;
}
