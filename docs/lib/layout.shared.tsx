import Image from "next/image";
import type { BaseLayoutProps } from "fumadocs-ui/layouts/shared";
import { appName, repoUrl } from "./shared";

export function baseOptions(locale: string): BaseLayoutProps {
  return {
    nav: {
      title: (
        <>
          <Image src="/monoize.svg" alt="" width={22} height={22} />
          <span className="font-display font-semibold">{appName}</span>
        </>
      ),
      url: `/${locale}`,
    },
    githubUrl: repoUrl,
    themeSwitch: { mode: "light-dark-system" },
  };
}
