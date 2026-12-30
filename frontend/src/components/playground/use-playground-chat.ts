import { useLayoutEffect, useMemo, type RefObject } from "react";
import { useChat } from "@ai-sdk/react";
import type { FileUIPart, UIMessage } from "ai";
import { toast } from "sonner";
import type { PlaygroundSession } from "./session";
import {
  imageSelection,
  selectedPictures,
  pictureId,
  removeMessage,
} from "./message-operations";
import type { PlaygroundRouting } from "./use-playground-routing";
import type { TargetPanel } from "./use-target-panel";

function editedAnswer(message: UIMessage, text: string): UIMessage {
  const parts: UIMessage["parts"] = [];
  let replaced = false;
  for (const part of message.parts) {
    if (part.type !== "text") parts.push(part);
    else if (!replaced) {
      parts.push({ type: "text", text });
      replaced = true;
    }
  }
  if (!replaced) parts.push({ type: "text", text });
  return { ...message, parts };
}

function useConversation(
  session: PlaygroundSession,
  routing: PlaygroundRouting,
) {
  const { prefs } = session.snapshot();
  const { transport } = session;
  const { auth, blocked } = routing;
  useLayoutEffect(() => {
    transport.updateConfig({ prefs, auth, blocked });
    return () => transport.updateConfig();
  }, [transport, prefs, auth, blocked]);
  const chat = useChat({ chat: session.chat });
  const failure = chat.error
    ? (transport.lastFailure ?? {
        message: chat.error.message,
        status: null,
        requestId: null,
      })
    : null;
  const busy = chat.status === "submitted" || chat.status === "streaming";
  const canDispatch = Boolean(auth && prefs.model.id && !busy);
  return { chat, failure, busy, canDispatch, blocked };
}

function selectImageEditTarget(
  session: PlaygroundSession,
  routing: PlaygroundRouting,
  panel: TargetPanel,
  messageField: RefObject<HTMLTextAreaElement | null>,
) {
  const { prefs, lastImageModel } = session.snapshot();
  const focus = () => {
    if (window.matchMedia("(pointer: fine)").matches)
      messageField.current?.focus({ preventScroll: true });
  };
  if (
    prefs.model.id &&
    prefs.model.kind !== "chat" &&
    prefs.model.image_input !== false
  ) {
    focus();
    return;
  }
  const known = routing.records.find(
    (record) =>
      record.id === lastImageModel?.id &&
      record.kind !== "chat" &&
      record.image_input !== false,
  );
  if (known) {
    session.chooseModel(known);
    focus();
  } else {
    panel.open(true);
  }
}

export function usePlaygroundChat(
  session: PlaygroundSession,
  routing: PlaygroundRouting,
  panel: TargetPanel,
  messageField: RefObject<HTMLTextAreaElement | null>,
) {
  const { prefs, base, attachments, text } = session.snapshot();
  const { chat, failure, busy, canDispatch, blocked } = useConversation(
    session,
    routing,
  );
  const { messages, setMessages, clearError, status } = chat;
  const selection = useMemo(
    () => base ?? imageSelection(messages),
    [base, messages],
  );
  const pictures = useMemo(
    () =>
      prefs.model.image_input === false
        ? []
        : selectedPictures(messages, selection.ids),
    [messages, prefs.model.image_input, selection],
  );

  function send() {
    if (!canDispatch) return;
    const files: FileUIPart[] = attachments.map(({ file, url }) => ({
      type: "file",
      mediaType: file.type || "application/octet-stream",
      filename: file.name,
      url,
    }));
    const metadata = {
      ids: pictures.map(pictureId),
      asInput: selection.asInput,
    };
    void chat.sendMessage({ text, files, metadata });
    session.update({ text: "", attachments: [], base: undefined });
  }

  function editUser(messageId: string, text: string) {
    if (busy) return;
    if (!canDispatch) return toast.error(blocked);
    const original = messages.find((message) => message.id === messageId);
    if (!original) return;
    const files = original.parts.filter((part) => part.type === "file");
    session.update({ base: undefined });
    void chat.sendMessage({
      text,
      files,
      messageId,
      metadata: original.metadata,
    });
  }

  function editImage(part: FileUIPart) {
    session.update({ base: { ids: [pictureId(part)], asInput: true } });
    selectImageEditTarget(session, routing, panel, messageField);
  }

  function regenerate(messageId?: string) {
    if (busy) return;
    if (!canDispatch) return toast.error(blocked);
    session.update({ base: undefined });
    void chat.regenerate(messageId ? { messageId } : undefined);
  }

  function reset() {
    if (busy) void chat.stop();
    setMessages([]);
    clearError();
    session.update({ text: "", attachments: [], base: undefined });
    return () => {
      setMessages(messages);
      session.update({ text, attachments, base });
    };
  }

  return {
    send,
    stop: chat.stop,
    reset,
    busy,
    canDispatch,
    failure,
    clearError,
    regenerate,
    empty: !messages.length,
    pictures,
    removePicture: (id: string) =>
      session.update({
        base: {
          ...selection,
          ids: selection.ids.filter((current) => current !== id),
        },
      }),
    list: {
      messages,
      status,
      busy,
      onEditUser: editUser,
      onEditImage: editImage,
      onEditAssistant: (id: string, value: string) =>
        setMessages((current) =>
          current.map((message) =>
            message.id === id ? editedAnswer(message, value) : message,
          ),
        ),
      onDelete: (id: string) =>
        setMessages((current) => removeMessage(current, id)),
      onRegenerate: regenerate,
    },
  };
}
