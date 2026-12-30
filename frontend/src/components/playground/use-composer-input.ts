import { useRef, useState, type ClipboardEvent, type DragEvent } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import type { PlaygroundSession } from "./session";
import {
  playgroundMessageId,
  type ComposerAttachment,
} from "./message-operations";

function readAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") resolve(reader.result);
      else reject(new Error("read failed"));
    };
    reader.onerror = () => reject(reader.error ?? new Error("read failed"));
    reader.readAsDataURL(file);
  });
}

export interface ComposerInputState {
  text: string;
  attachments: ComposerAttachment[];
  isDraggingFiles: boolean;
  onAddFiles: (files: FileList | File[]) => Promise<void>;
  onRemoveAttachment: (id: string) => void;
  onTextChange: (text: string) => void;
}

export function useComposerInput(session: PlaygroundSession) {
  const { t } = useTranslation();
  const { text, attachments } = session.snapshot();
  const [isDraggingFiles, setIsDraggingFiles] = useState(false);
  const dragDepth = useRef(0);

  async function addFiles(files: FileList | File[]) {
    const incoming = Array.from(files);
    const accepted =
      session.snapshot().prefs.model.kind === "image"
        ? incoming.filter((file) => file.type.startsWith("image/"))
        : incoming;
    if (accepted.length < incoming.length)
      toast.error(t("playground.imageFilesOnly"));
    try {
      const staged = await Promise.all(
        accepted.map(async (file) => ({
          id: playgroundMessageId(),
          file,
          url: await readAsDataUrl(file),
        })),
      );
      if (staged.length)
        session.update({
          attachments: [...session.snapshot().attachments, ...staged],
        });
    } catch {
      toast.error(t("playground.attachmentFailed"));
    }
  }

  const dropTarget = {
    onDragEnter(event: DragEvent) {
      if (!event.dataTransfer.types.includes("Files")) return;
      event.preventDefault();
      dragDepth.current++;
      setIsDraggingFiles(true);
    },
    onDragOver(event: DragEvent) {
      if (!event.dataTransfer.types.includes("Files")) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = "copy";
    },
    onDragLeave(event: DragEvent) {
      if (!dragDepth.current) return;
      event.preventDefault();
      if (--dragDepth.current === 0) setIsDraggingFiles(false);
    },
    onDrop(event: DragEvent) {
      if (!event.dataTransfer.types.includes("Files")) return;
      event.preventDefault();
      dragDepth.current = 0;
      setIsDraggingFiles(false);
      void addFiles(event.dataTransfer.files);
    },
    onPasteCapture(event: ClipboardEvent) {
      if (!event.clipboardData.files.length) return;
      event.preventDefault();
      void addFiles(event.clipboardData.files);
    },
  };

  return {
    dropTarget,
    composer: {
      text,
      attachments,
      isDraggingFiles,
      onAddFiles: addFiles,
      onRemoveAttachment: (id: string) =>
        session.update({
          attachments: attachments.filter((item) => item.id !== id),
        }),
      onTextChange: (text: string) => session.update({ text }),
    },
  };
}
