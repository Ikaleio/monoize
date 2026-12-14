import { Streamdown } from "streamdown";

export function AnnouncementBody({ content }: { content: string }) {
  return (
    <Streamdown
      mode="static"
      controls={false}
      skipHtml
      remarkRehypeOptions={{ allowDangerousHtml: false }}
      className="min-w-0 space-y-3 text-sm leading-relaxed [overflow-wrap:anywhere] [&_img]:max-w-full [&_pre]:overflow-x-auto"
    >
      {content}
    </Streamdown>
  );
}
