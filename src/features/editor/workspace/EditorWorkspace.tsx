import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { Group, Panel, Separator, usePanelRef, type PanelImperativeHandle } from "react-resizable-panels";
import { libraryMinWidth, reviewMinWidth, readingLimits, readEditorLayout, writeEditorLayout, type EditorLayout, type EditorLayoutStorage } from "./editorLayout";

function panelSpaceInPixels(group: HTMLElement | null, dimension: "width" | "height") {
  // The completed layout arrives before the DOM updates the individual panel sizes.
  return Array.from(group?.children ?? []).reduce((size, child) =>
    child.hasAttribute("data-panel") ? size + child.getBoundingClientRect()[dimension] : size, 0);
}

export function useEditorLayout(layoutStorage: EditorLayoutStorage | undefined, canReview: boolean, multiTrack: boolean) {
  const [initialLayout] = useState(() => readEditorLayout(layoutStorage));
  const savedLayout = useRef(initialLayout);
  function saveLayout(patch: Partial<EditorLayout>) {
    savedLayout.current = { ...savedLayout.current, ...patch };
    writeEditorLayout(layoutStorage, savedLayout.current);
  }
  const [showMarks, setShowMarks] = useState(initialLayout.showMarks);
  const [reviewTab, setReviewTab] = useState<"speech" | "traces">(initialLayout.reviewTab ?? "speech");
  const [showWave, setShowWave] = useState(initialLayout.waveExpanded);
  function defaultCompactHeight() {
    const wraps = typeof window !== "undefined" && window.matchMedia("(max-width: 700px)").matches;
    return wraps || multiTrack ? 126 : 96;
  }
  const [initialTimelineHeight] = useState(() => initialLayout.waveExpanded
    ? initialLayout.waveHeight : initialLayout.compactHeight ?? defaultCompactHeight());
  const timelinePanel = usePanelRef();
  const sidebarPanel = usePanelRef();
  const reviewPanel = usePanelRef();
  const readingGroup = useRef<HTMLDivElement>(null);
  const editorStack = useRef<HTMLDivElement>(null);
  const manuscriptPanel = useRef<HTMLDivElement>(null);
  const [initialReviewWidth] = useState(() => canReview && initialLayout.reviewOpen ? initialLayout.reviewWidth : 0);
  const [sidebarVisible, setSidebarVisible] = useState(initialLayout.libraryOpen);
  const [showReview, setShowReview] = useState(canReview && initialLayout.reviewOpen);
  const [readingWidth, setReadingWidth] = useState(Infinity);
  useEffect(() => {
    const group = readingGroup.current;
    if (!group) return;
    const measure = () => setReadingWidth(group.clientWidth);
    const observer = new ResizeObserver(measure);
    observer.observe(group);
    measure();
    return () => observer.disconnect();
  }, []);
  const { manuscriptMinimum, libraryMaximum, reviewMaximum } = readingLimits(readingWidth, canReview);
  const openSidebar = useCallback((panel: PanelImperativeHandle | null, preferred: number, minimum: number) => {
    if (!panel?.isCollapsed()) return;
    const manuscriptWidth = manuscriptPanel.current?.getBoundingClientRect().width ?? 0;
    panel.resize(Math.max(minimum, Math.min(preferred, Math.floor(manuscriptWidth - manuscriptMinimum))));
  }, [manuscriptMinimum]);

  useEffect(() => {
    if (!canReview || !savedLayout.current.reviewOpen) reviewPanel.current?.collapse();
    else openSidebar(reviewPanel.current, savedLayout.current.reviewWidth, reviewMinWidth);
  }, [canReview, openSidebar, reviewPanel]);

  function toggleWave() {
    const expanded = !showWave;
    const { waveHeight, compactHeight } = savedLayout.current;
    timelinePanel.current?.resize(expanded ? waveHeight : compactHeight ?? defaultCompactHeight());
    setShowWave(expanded);
    saveLayout({ waveExpanded: expanded });
  }

  function toggleLibrary() {
    const panel = sidebarPanel.current;
    if (!panel) return;
    const open = panel.isCollapsed();
    if (open) openSidebar(panel, savedLayout.current.libraryWidth, libraryMinWidth);
    else panel.collapse();
    saveLayout({ libraryOpen: open });
  }
  function toggleReview() {
    const panel = reviewPanel.current;
    if (!panel) return;
    const open = panel.isCollapsed();
    if (open) openSidebar(panel, savedLayout.current.reviewWidth, reviewMinWidth);
    else panel.collapse();
    saveLayout({ reviewOpen: open });
  }
  function toggleMarks() {
    setShowMarks(!showMarks);
    saveLayout({ showMarks: !showMarks });
  }
  function selectReview(tab: "speech" | "traces") {
    setReviewTab(tab);
    saveLayout({ reviewTab: tab });
  }
  function openSpeech() {
    setReviewTab("speech");
    openSidebar(reviewPanel.current, savedLayout.current.reviewWidth, reviewMinWidth);
    saveLayout({ reviewOpen: true, reviewTab: "speech" });
  }

  return {
    sidebarVisible, showReview, showWave, showMarks, reviewTab, canReview,
    toggleLibrary, toggleReview, toggleWave, toggleMarks, selectReview, openSpeech,
    revealMarks: () => setShowMarks(true),
    panels: { initialLayout, editorStack, readingGroup, sidebarPanel, manuscriptPanel, reviewPanel, timelinePanel,
      initialReviewWidth, initialTimelineHeight, libraryMaximum, manuscriptMinimum, reviewMaximum,
      saveLayout, setSidebarVisible, setShowReview },
  };
}

export function EditorWorkspace({ layout, library, children, review, timeline, onReviewClose }: {
  layout: ReturnType<typeof useEditorLayout>;
  library: ReactNode;
  children: ReactNode;
  review: ReactNode;
  timeline: ReactNode;
  onReviewClose?: () => void;
}) {
  const { sidebarVisible, showReview, showWave, canReview } = layout;
  const { initialLayout, editorStack, readingGroup, sidebarPanel, manuscriptPanel, reviewPanel, timelinePanel,
    initialReviewWidth, initialTimelineHeight, libraryMaximum, manuscriptMinimum, reviewMaximum,
    saveLayout, setSidebarVisible, setShowReview } = layout.panels;
  return (
    <Group orientation="vertical" className="editor-stack" elementRef={editorStack} onLayoutChanged={(layout, { isUserInteraction }) => {
      if (!isUserInteraction) return;
      const height = panelSpaceInPixels(editorStack.current, "height") * layout["editor-timeline"] / 100;
      if (height > 0) saveLayout(showWave ? { waveHeight: height } : { compactHeight: height });
    }}>
      <Panel id="editor-reading" minSize="34%">
        <Group orientation="horizontal" className="editor-body" elementRef={readingGroup} onLayoutChanged={(layout, { isUserInteraction }) => {
          if (!isUserInteraction) return;
          const space = panelSpaceInPixels(readingGroup.current, "width");
          if (!space) return;
          const left = space * layout["editor-library"] / 100;
          const right = space * layout["editor-speech-review"] / 100;
          saveLayout({
            libraryOpen: left > 0,
            ...(left > 0 && { libraryWidth: left }),
            ...(canReview && { reviewOpen: right > 0 }),
            ...(canReview && right > 0 && { reviewWidth: right }),
          });
        }}>
          <Panel id="editor-library" panelRef={sidebarPanel} defaultSize={initialLayout.libraryOpen ? initialLayout.libraryWidth : 0}
            minSize={libraryMinWidth} maxSize={libraryMaximum} collapsible groupResizeBehavior="preserve-pixel-size"
            onResize={(size) => setSidebarVisible(size.inPixels > 0)}>
            {library}
          </Panel>
          <Separator className="editor-divider vertical" aria-label="调整侧栏宽度" disabled={!sidebarVisible} hidden={!sidebarVisible} />
          <Panel id="editor-manuscript" elementRef={manuscriptPanel} minSize={manuscriptMinimum}>
            {children}
          </Panel>
          <Separator className="editor-divider vertical" aria-label="调整核对侧栏宽度" disabled={!showReview} hidden={!showReview} />
          <Panel id="editor-speech-review" panelRef={reviewPanel} defaultSize={initialReviewWidth}
            minSize={reviewMinWidth} maxSize={reviewMaximum}
            collapsible groupResizeBehavior="preserve-pixel-size" onResize={(size, _id, previous) => {
              if (size.inPixels === 0 && previous && previous.inPixels > 0) onReviewClose?.();
              setShowReview(size.inPixels > 0);
            }}>
            {review}
          </Panel>
        </Group>
      </Panel>
      <Separator className="editor-divider horizontal" aria-label="调整时间线高度" />
      <Panel id="editor-timeline" panelRef={timelinePanel} defaultSize={initialTimelineHeight} minSize={82} maxSize="66%"
        groupResizeBehavior="preserve-pixel-size">
        {timeline}
      </Panel>
    </Group>
  );
}
