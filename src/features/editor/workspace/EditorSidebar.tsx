import * as Tabs from "@radix-ui/react-tabs";
import type { ReactNode } from "react";

export function EditorSidebar({ sidebarVisible, assets, outline, marks }: {
  sidebarVisible: boolean;
  assets?: ReactNode;
  outline: ReactNode;
  marks: ReactNode;
}) {
  return (
    <aside id="editor-library-content" className="editor-sidebar" inert={!sidebarVisible}>
      <Tabs.Root defaultValue={assets ? "assets" : "outline"}>
        <Tabs.List className="sidebar-tabs editor-tabs" aria-label="侧栏">
          {assets && <Tabs.Trigger value="assets">素材</Tabs.Trigger>}
          <Tabs.Trigger value="outline">大纲</Tabs.Trigger>
          <Tabs.Trigger value="marks">标记</Tabs.Trigger>
        </Tabs.List>
        {assets && <Tabs.Content className="editor-tab-content" value="assets">
          {assets}
        </Tabs.Content>}
        <Tabs.Content className="editor-tab-content" value="outline" forceMount>
          {outline}
        </Tabs.Content>
        <Tabs.Content className="editor-tab-content" value="marks" forceMount>
          {marks}
        </Tabs.Content>
      </Tabs.Root>
    </aside>
  );
}
