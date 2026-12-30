import { useCallback, useLayoutEffect, useRef } from "react";
import type { UIMessage, FileUIPart } from "ai";
import { ChatMessage } from "./chat-message";

export interface MessageListProps {
  messages: UIMessage[];
  status: "submitted" | "streaming" | "ready" | "error";
  busy: boolean;
  onEditUser: (messageId: string, text: string) => void;
  onEditAssistant: (messageId: string, text: string) => void;
  onDelete: (messageId: string) => void;
  onRegenerate: (messageId: string) => void;
  onEditImage: (image: FileUIPart) => void;
}

export function MessageList({
  messages,
  status,
  ...actions
}: MessageListProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const pinnedToBottom = useRef(true);
  const followedTo = useRef(0);
  const handleScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    // A queued event from follow() may arrive after the answer has grown again.
    if (pinnedToBottom.current && el.scrollTop === followedTo.current) return;
    pinnedToBottom.current =
      el.scrollHeight - el.scrollTop - el.clientHeight <= 80;
  }, []);
  useLayoutEffect(() => {
    if (status === "submitted") pinnedToBottom.current = true;
  }, [status]);
  useLayoutEffect(() => {
    const el = scrollRef.current;
    const content = contentRef.current;
    if (!el || !content) return;
    const follow = () => {
      if (!pinnedToBottom.current) return;
      el.scrollTop = el.scrollHeight;
      followedTo.current = el.scrollTop;
    };
    follow();
    const observer = new ResizeObserver(follow);
    observer.observe(content);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const last = messages.at(-1);
  const waiting =
    status === "submitted" ||
    (status === "streaming" && last?.role !== "assistant");

  return (
    <div
      ref={scrollRef}
      onScroll={handleScroll}
      className="min-h-0 flex-1 overflow-y-auto overscroll-contain scrollbar-gutter-both [overflow-anchor:none]"
    >
      <div
        ref={contentRef}
        className="mx-auto flex w-full max-w-4xl flex-col gap-4 px-1 py-2 md:gap-5 md:pb-9 md:pt-4"
      >
        {messages.map((message) => (
          <ChatMessage
            key={message.id}
            message={message}
            {...actions}
            isStreaming={
              status === "streaming" &&
              message === last &&
              message.role === "assistant"
            }
          />
        ))}
        {waiting && (
          <div
            className="flex animate-pulse gap-1 py-1 motion-reduce:animate-none"
            aria-hidden
          >
            {[0, 1, 2].map((index) => (
              <span
                key={index}
                className="size-1.5 rounded-full bg-muted-foreground"
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
