import { lazy, Suspense } from "react";

const RichTextBody = lazy(() => import("./rich-text-body"));

export interface RichTextProps {
  text: string;
  /** The text is still growing. */
  streaming?: boolean;
  /** An administrator wrote it, so its images load at once. */
  trusted?: boolean;
}

/**
 * Renders Markdown that nobody vouches for. HTML stays visible as text, images load only on a click
 * and links show where they lead. The renderer, the highlighter and the formulas load when a text
 * needs them. Until then the text itself is on screen.
 */
export function RichText(props: RichTextProps) {
  return (
    <Suspense
      fallback={
        <div className="whitespace-pre-wrap [overflow-wrap:anywhere]">
          {props.text}
        </div>
      }
    >
      <RichTextBody {...props} />
    </Suspense>
  );
}
