import type { ReactNode } from "react";
import type { VirtualPageSection } from "./VirtualPage";
import { VirtualPage } from "./VirtualPage";
import styles from "./PageContent.module.scss";

type PageContentProps = {
  title?: ReactNode;
  sections: VirtualPageSection[];
  contentClassName?: string;
  fixed?: "title" | "page";
};

export function PageContent({ title, sections, contentClassName, fixed }: PageContentProps) {
  return <div className={styles.root} data-fixed={fixed}>
    {fixed && title != null && <div className={styles.title}>{title}</div>}
    {fixed === "page"
      ? <div className={[styles.fixedContent, contentClassName].filter(Boolean).join(" ")}>{sections.map((section) => <section className={styles.fixedSection} key={section.key}>{section.content}</section>)}</div>
      : <VirtualPage title={fixed ? undefined : title} sections={sections} contentClassName={contentClassName} />}
  </div>;
}
