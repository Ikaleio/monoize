import { cn } from "@/lib/utils";
import type { SVGProps } from "react";

interface MonoizeLogoProps extends SVGProps<SVGSVGElement> {
  className?: string;
}

/** Render the Monoize mark with the surrounding text color and the theme accent. */
export function MonoizeLogo({ className, ...props }: MonoizeLogoProps) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="-8 -22 128 128"
      shapeRendering="geometricPrecision"
      className={cn("block", className)}
      aria-hidden="true"
      {...props}
    >
      <path
        d="M0 84V42A42 42 0 0 1 42 0H54V12.606Q70 18 70 42V84H42V28A14 14 0 0 0 28 42V84Z"
        fill="currentColor"
      />
      <path
        d="M54 12.606A42 42 0 0 1 84 0H112V84H84V28A14 14 0 0 0 70 42A35 35 0 0 0 54 12.606Z"
        className="fill-primary"
      />
    </svg>
  );
}
