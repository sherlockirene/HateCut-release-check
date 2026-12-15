import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { vi } from "vitest";

// Minimal host for real React state and delegated events, not a browser layout test.
export class TestElement extends EventTarget {
  nodeType = 1;
  tagName: string;
  namespaceURI = "http://www.w3.org/1999/xhtml";
  firstChild: TestElement | null = null;
  children: TestElement[] = [];
  parentNode: TestElement | null = null;
  textContent = "";
  open = false;
  disabled = false;
  value = "";
  get nodeName() { return this.tagName; }
  set nodeValue(value: string) { this.textContent = value; }
  isConnected = true;
  showModal() { this.open = true; }
  close() { this.open = false; }
  focus() {}
  matches(selector: string) { return selector === ":popover-open" && this.open; }
  attributes = new Map<string, string>();
  constructor(readonly ownerDocument: EventTarget, element: string) {
    super(); this.tagName = element.toUpperCase();
  }
  appendChild(child: TestElement) {
    this.children.push(child); this.firstChild = this.children[0]; child.parentNode = this;
  }
  insertBefore(child: TestElement, reference: TestElement) {
    child.parentNode?.removeChild(child);
    const index = this.children.indexOf(reference);
    this.children.splice(index < 0 ? this.children.length : index, 0, child);
    this.firstChild = this.children[0]; child.parentNode = this;
  }
  removeChild(child: TestElement) {
    this.children = this.children.filter(node => node !== child); this.firstChild = this.children[0] ?? null;
    child.parentNode = null;
  }
  setAttribute(key: string, value: string) { this.attributes.set(key, value); }
  removeAttribute(key: string) { this.attributes.delete(key); }
  find(predicate: (node: TestElement) => boolean): TestElement | undefined {
    if (predicate(this)) return this;
    for (const child of this.children) { const found = child.find(predicate); if (found) return found; }
  }
  get options() { return this.children; }
  get allText(): string { return this.textContent + this.children.map(child => child.allText).join(""); }
}


export function mountPanelFixture() {
  const win = Object.assign(new EventTarget(), { HTMLIFrameElement: class {}, setTimeout, clearTimeout, setInterval, clearInterval });
  const doc = Object.assign(new EventTarget(), { nodeType: 9, defaultView: win, querySelector: () => null });
  Object.assign(doc, { createElement: (tag: string) => new TestElement(doc, tag),
    createElementNS: (namespaceURI: string, tag: string) => Object.assign(new TestElement(doc, tag), { namespaceURI }),
    createTextNode: (value: string) => Object.assign(new TestElement(doc, "#text"), { nodeType: 3, textContent: value }) });
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("window", win);
  vi.stubGlobal("document", doc);
  vi.stubGlobal("HTMLIFrameElement", win.HTMLIFrameElement);
  vi.stubGlobal("Element", TestElement);
  const element = new TestElement(doc, "div");
  const root = createRoot(element as unknown as HTMLElement);
  function query(by: (node: TestElement) => boolean) {
    const node = element.find(by);
    if (!node) throw new Error("Expected element not found: " + element.allText);
    return node;
  }
  function dispatch(target: TestElement, kind: string, details = {}, bubbles = true) {
    const event = Object.assign(new Event(kind, { bubbles, cancelable: true }), details);
    Object.defineProperty(event, "target", { value: target });
    (bubbles ? element : target).dispatchEvent(event);
  }
  return {
    element, query, dispatch, render: (content: ReactNode) => act(async () => root.render(content)),
    click: (label: string) => {
      const target = query(node => node.tagName === "BUTTON" &&
        (node.attributes.get("aria-label") === label || node.allText === label));
      dispatch(target, "click");
    },
    toggle: (label: string, newState: "open" | "closed") => {
      const target = query(node => node.tagName === "SECTION" && node.attributes.get("aria-label") === label);
      target.open = newState === "open";
      dispatch(target, "toggle", { newState }, false);
    },
    unmount: () => act(async () => root.unmount()),
  };
}
