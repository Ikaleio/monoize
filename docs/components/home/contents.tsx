import Link from "next/link";
import type { Node } from "fumadocs-core/page-tree";
import { source } from "@/lib/source";

interface Section {
  name: Node["name"];
  pages: Extract<Node, { type: "page" }>[];
}

/** Sidebar separators open a section, so the landing page follows meta.json without its own list. */
function getSections(locale: string) {
  const sections: Section[] = [];
  for (const node of source.getPageTree(locale).children) {
    if (node.type === "separator")
      sections.push({ name: node.name, pages: [] });
    else if (node.type === "page") sections.at(-1)?.pages.push(node);
  }
  return sections;
}

export function Contents({ locale, title }: { locale: string; title: string }) {
  return (
    <section>
      <h2 className="font-display text-2xl font-semibold">{title}</h2>
      <div className="mt-6 gap-x-10 border-t pt-6 sm:columns-2 lg:columns-4">
        {getSections(locale).map((section, index) => (
          <div key={index} className="mb-8 break-inside-avoid">
            <h3 className="text-sm text-fd-muted-foreground">{section.name}</h3>
            <ul className="mt-2">
              {section.pages.map((page) => (
                <li key={page.url}>
                  <Link
                    href={page.url}
                    className="inline-block py-1 font-medium transition-colors hover:text-fd-primary"
                  >
                    {page.name}
                  </Link>
                </li>
              ))}
            </ul>
          </div>
        ))}
      </div>
    </section>
  );
}
