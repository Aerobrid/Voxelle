import { useState, type ReactNode } from "react";
import { NAV_ITEMS, useAppStore, type SectionId } from "../state/store";
import { IconAssistant, IconChevron, IconDictionary, IconHistory, IconHome, IconModels, IconSettings, IconSnippets, IconStats, IconTranslate, IconVocab } from "./Icons";

const ICONS: Partial<Record<SectionId, ReactNode>> = {
  dashboard: <IconHome />,
  history: <IconHistory />,
  snippets: <IconSnippets />,
  dictionary: <IconDictionary />,
  translation: <IconTranslate />,
  stats: <IconStats />,
  models: <IconModels />,
  settings: <IconSettings />,
  vocabulary: <IconVocab />,
  assistant: <IconAssistant />,
};

export function Sidebar() {
  const section = useAppStore((s) => s.section);
  const setSection = useAppStore((s) => s.setSection);
  const live = NAV_ITEMS.filter((i) => !i.planned);
  const planned = NAV_ITEMS.filter((i) => i.planned);
  const [soonOpen, setSoonOpen] = useState(planned.some((p) => p.id === section));

  return (
    <nav className="side" aria-label="Sections">
      {live.map((item) => (
        <button
          key={item.id}
          className={`side__item${section === item.id ? " side__item--active" : ""}`}
          aria-current={section === item.id ? "page" : undefined}
          onClick={() => setSection(item.id)}
        >
          {ICONS[item.id]}
          {item.label}
        </button>
      ))}

      {planned.length > 0 && (
        <>
          <button className="side__group" aria-expanded={soonOpen} onClick={() => setSoonOpen(!soonOpen)}>
            Coming soon
            <IconChevron open={soonOpen} />
          </button>
          {soonOpen &&
            planned.map((item) => (
              <button
                key={item.id}
                className={`side__soon${section === item.id ? " side__soon--active" : ""}`}
                onClick={() => setSection(item.id)}
              >
                {item.label}
                <span className="tag tag--soon">planned</span>
              </button>
            ))}
        </>
      )}

      <div className="side__spacer" />
    </nav>
  );
}
