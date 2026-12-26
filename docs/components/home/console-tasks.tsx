"use client";

import { useEffect, useRef, useState } from "react";
import { Pause, Play } from "lucide-react";
import { useTheme } from "next-themes";
import { cn } from "@/lib/cn";
import type { ConsoleContent } from "@/lib/home-content";
import { consoleLocale, type Locale } from "@/lib/i18n";
import { Screenshot } from "./screenshot";

const oneColumn = "(max-width: 767px)";

/** Recorded console tasks. They play one after another, so only one card moves at a time. */
export function ConsoleTasks({
  content,
  locale,
}: {
  content: ConsoleContent;
  locale: Locale;
}) {
  const { tasks } = content;
  // The recordings come first, so the next one is always at the next index.
  const recorded = tasks.filter((task) => task.video).length;
  const [active, setActive] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [inView, setInView] = useState(false);
  const list = useRef<HTMLUListElement>(null);
  const { resolvedTheme } = useTheme();

  useEffect(() => {
    setPlaying(!matchMedia("(prefers-reduced-motion: reduce)").matches);
    const cards = [...list.current!.children];
    const stacked = matchMedia(oneColumn);
    const visible = new Set<Element>();
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) visible.add(entry.target);
          else visible.delete(entry.target);
        }
        setInView(visible.size > 0);
        // In one column the next card can be off screen, so the reader's position picks the card.
        const first = cards.findIndex((card) => visible.has(card));
        if (stacked.matches && first >= 0) setActive(first);
      },
      // Shrinks the viewport to its middle line, which crosses one card per column.
      { rootMargin: "-50% 0px" },
    );
    for (const card of cards) observer.observe(card);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const card = list.current!.children[active];
    for (const video of list.current!.querySelectorAll("video")) {
      // A pause interrupts a pending play(), which rejects its promise.
      if (playing && inView && card.contains(video) && video.checkVisibility())
        video.play().catch(() => {});
      else video.pause();
    }
  }, [active, playing, inView, resolvedTheme]);

  return (
    <ul
      ref={list}
      className="mt-10 grid gap-x-8 gap-y-10 md:mt-12 md:grid-cols-2"
    >
      {tasks.map((task, index) => (
        <li
          key={task.id}
          onPointerEnter={(event) => {
            if (event.pointerType === "mouse" && task.video) setActive(index);
          }}
        >
          <div className="relative aspect-[8/5] overflow-hidden rounded-xl border bg-fd-background">
            {task.video ? (
              (["light", "dark"] as const).map((theme) => {
                const file = `/videos/${consoleLocale[locale]}/${task.id}-${theme}`;
                return (
                  <video
                    key={file}
                    src={`${file}.mp4`}
                    poster={`${file}.webp`}
                    aria-label={task.title}
                    muted
                    playsInline
                    preload="none"
                    onEnded={({ currentTarget }) => {
                      if (matchMedia(oneColumn).matches)
                        currentTarget.play().catch(() => {});
                      else setActive((index + 1) % recorded);
                    }}
                    className={cn(
                      "size-full object-cover",
                      theme === "light" ? "dark:hidden" : "hidden dark:block",
                    )}
                  />
                );
              })
            ) : (
              <Screenshot
                name={task.id}
                alt={task.title}
                locale={locale}
                width={1600}
                height={1000}
              />
            )}
            {task.video && index === active && (
              <button
                type="button"
                aria-label={playing ? content.pause : content.play}
                onClick={() => setPlaying(!playing)}
                className="absolute end-3 bottom-3 cursor-pointer rounded-md border bg-fd-background/90 p-2 transition-colors outline-none hover:bg-fd-accent focus-visible:ring-2 focus-visible:ring-fd-ring [&_svg]:size-4"
              >
                {playing ? <Pause /> : <Play />}
              </button>
            )}
          </div>
          <h3 className="mt-4 font-display text-xl font-semibold">
            {task.title}
          </h3>
          <p className="mt-1.5 leading-relaxed text-pretty text-fd-muted-foreground">
            {task.text}
          </p>
        </li>
      ))}
    </ul>
  );
}
