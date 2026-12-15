import { useEffect, useState } from "react";
import type { Editor } from "@tiptap/core";

// Keep the editor's *complete* text, search and selection model. Give the
// engine a head start laying out about one viewport on either side. Do not
// report these as visible text: that would incorrectly retarget recognition.
export function useNearbyParagraphs(editor: Editor | null, enabled?: boolean) {
  const [nearby, setNearby] = useState<Set<Element>>();
  useEffect(() => {
    if (!editor || !enabled || typeof IntersectionObserver !== "function" ||
        !globalThis.CSS?.supports?.("content-visibility", "auto")) return;
    const doc = editor.view.dom;
    const root = doc.closest(".editor-manuscript");
    if (!root) return;
    let height = -1;
    let observer: IntersectionObserver | undefined;
    let frame: number | undefined;
    const active = new Set<Element>();
    const request = () => {
      if (frame !== undefined) return;
      frame = requestAnimationFrame(() => {
        frame = undefined;
        const nodes = new Set([...active].filter(p => p.parentElement === doc));
        setNearby(old => old && old.size === nodes.size && [...old].every(p => nodes.has(p)) ? old : nodes);
      });
    };
    const observe = () => {
      if (height === root.clientHeight) return;
      height = root.clientHeight;
      observer?.disconnect();
      active.clear();
      observer = new IntersectionObserver((entries, current) => {
        if (current !== observer) return;
        for (const { target, isIntersecting } of entries) {
          if (isIntersecting) active.add(target);
          else active.delete(target);
        }
        request();
      }, { root, rootMargin: height + "px 0px" });
      for (const child of doc.children) observer.observe(child);
    };
    observe();
    const resize = new ResizeObserver(observe);
    resize.observe(root);
    const changes = new MutationObserver(records => {
      for (const record of records) {
        for (const node of record.removedNodes) if (node instanceof Element) {
          observer?.unobserve(node);
          if (active.delete(node)) request();
        }
        for (const node of record.addedNodes) if (node instanceof Element) observer?.observe(node);
      }
    });
    // PM reuses a paragraph DOM element when only the first word's ID changes.
    changes.observe(doc, { childList: true, subtree: false });
    return () => {
      observer?.disconnect();
      observer = undefined;
      changes.disconnect();
      resize.disconnect();
      if (frame !== undefined) cancelAnimationFrame(frame);
    };
  }, [editor, enabled]);
  return enabled ? nearby : undefined;
}
