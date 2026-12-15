import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";
import { checkFrontendLayout, gitFrontendPaths, gitWorktreePaths } from "./frontend-layout.mjs";

const repo = fileURLToPath(new URL("..", import.meta.url));

test("接受实际入口、各类源文件与就近样例", () => {
  expect(checkFrontendLayout([
    "src/main.tsx", "src/vite-env.d.ts",
    "src/app/AppShell.tsx", "src/app/UnifiedEditor.test.tsx",
    "src/features/editor/SharedSourceEditor.tsx", "src/features/editor/useRetainedPlayback.tsx",
    "src/features/editor/useEditorShortcuts.ts", "src/features/editor/useEditorShortcuts.test.tsx",
    "src/features/editor/workspace/Workspace.stories.tsx", "src/features/editor/workspace/WorkspaceFrame.test.tsx",
    "src/features/manuscript/traces/EditTraceReview.test.ts",
    "src/features/manuscript/traces/MoveTraceLink.css", "src/features/manuscript/traces/traceEntries.ts",
    "src/features/manuscript/document/TranscriptSurface.tsx",
    "src/features/manuscript/document/transcriptDecorations.ts",
    "src/features/editor/media/useEditorWaveforms.ts",
    "src/features/editor/media/useSourceAudition.ts",
    "src/features/editor/media/useEditorMediaImport.ts",
    "src/features/editor/sessions/saveVersionedTimelineEdit.ts",
    "src/features/editor/media/useProjectAssetInventory.ts",
    "src/features/manuscript/selection/useTextSelection.ts",
    "src/features/manuscript/annotations/MarkSidebar.tsx",
    "src/features/manuscript/speech/SpeechProgress.test.tsx",
    "src/features/manuscript/document/LocalBadge.tsx",
    "src/features/projects/import/NewProjectSheet.css",
    "src/features/projects/import/LocalBadge.tsx",
    "src/features/editor/workspace/WorkspaceFrame.test.tsx",
    "src/features/editor/sessions/ProjectSnapshots.stories.tsx",
    "src/features/editor/activity/cliActivity.ts",
    "src/features/editor/workspace/LocalBadge.tsx",
    "src/features/editor/workspace/EditorWorkspace.css", "src/features/timeline/cue-overlay.css",
    "src/features/new-feature/compact-view/TimelineCard.tsx",
    "src/platform/nativeProjects.ts", "src/platform/nativeProjects.test.ts",
    "src/shared/theme/theme.css", "src/shared/contract/nativeEvents.d.ts",
    "public/demo/private.tsx", "scripts/generate-fixture.mjs", "src-tauri/src/audio/pcm_cache.rs",
  ])).toEqual([]);
});

test.each([
  ["src/EditorToolbar.tsx", "SRC_ROOT", "src/features/"],
  ["src/unknown/EditorToolbar.tsx", "SRC_ROOT", "src/features/"],
  ["src/features/ProjectHome.tsx", "FEATURE_OWNER", "src/features/projects/"],
  ["src/features/Editor/ToolBar.tsx", "DIR_NAME", "editor"],
  ["src/features/editor/tests/ToolBar.test.tsx", "COLOCATION", "就近"],
  ["src/features/editor/Tool-Bar.tsx", "COMPONENT_NAME", "EditorToolbar.tsx"],
  ["src/features/editor/toolbar.tsx", "COMPONENT_NAME", "EditorToolbar.tsx"],
  ["src/features/editor/use_preview.ts", "TS_NAME", "useMainDocument.ts"],
  ["src/features/editor/FormatTime.ts", "TS_NAME", "formatTime.ts"],
  ["src/features/editor/Toolbar.spec.tsx", "SUFFIX", ".test."],
  ["src/features/editor/Toolbar.stories.ts", "STORY_EXTENSION", ".stories.tsx"],
  ["src/features/manuscript/EditTraceReview.tsx", "TRACE_OWNER", "src/features/manuscript/traces/"],
  ["src/features/manuscript/selection/MoveTraceLink.test.ts", "TRACE_OWNER", "src/features/manuscript/traces/"],
  ["src/features/manuscript/traces/legacy/traceEntries.ts", "TRACE_OWNER", "src/features/manuscript/traces/"],
  ["src/features/manuscript/TranscriptSurface.tsx", "GROUP_OWNER", "src/features/manuscript/document/"],
  ["src/features/manuscript/useTextSelection.ts", "GROUP_OWNER", "src/features/manuscript/selection/"],
  ["src/features/manuscript/MarkSidebar.tsx", "GROUP_OWNER", "src/features/manuscript/annotations/"],
  ["src/features/manuscript/SpeechProgress.test.tsx", "GROUP_OWNER", "src/features/manuscript/speech/"],
  ["src/features/manuscript/document/nested/PreviewCard.tsx", "GROUP_DEPTH", "src/features/manuscript/document/"],
  ["src/features/manuscript/document/nested/TranscriptSurface.tsx", "GROUP_OWNER", "src/features/manuscript/document/"],
  ["src/features/projects/NewProjectSheet.css", "GROUP_OWNER", "src/features/projects/import/"],
  ["src/features/projects/import/nested/PreviewCard.tsx", "GROUP_DEPTH", "src/features/projects/import/"],
  ["src/features/projects/import/nested/NewProjectSheet.css", "GROUP_OWNER", "src/features/projects/import/"],
  ["src/features/editor/WorkspaceFrame.test.tsx", "GROUP_OWNER", "src/features/editor/workspace/"],
  ["src/features/editor/ProjectSnapshots.stories.tsx", "GROUP_OWNER", "src/features/editor/sessions/"],
  ["src/features/editor/cliActivity.ts", "GROUP_OWNER", "src/features/editor/activity/"],
  ["src/features/editor/workspace/nested/PreviewCard.tsx", "GROUP_DEPTH", "src/features/editor/workspace/"],
  ["src/features/editor/workspace/nested/WorkspaceFrame.test.tsx", "GROUP_OWNER", "src/features/editor/workspace/"],
  ["src/features/manuscript/transcriptDecorations.ts", "GROUP_OWNER", "src/features/manuscript/document/"],
  ["src/features/editor/useEditorMediaImport.ts", "GROUP_OWNER", "src/features/editor/media/"],
  ["src/features/editor/media/saveVersionedTimelineEdit.ts", "GROUP_OWNER", "src/features/editor/sessions/"],
  ["src/features/editor/useSourceAudition.ts", "GROUP_OWNER", "src/features/editor/media/"],
  ["src/features/editor/useEditorWaveforms.ts", "GROUP_OWNER", "src/features/editor/media/"],
  ["src/features/editor/sessions/useProjectAssetInventory.ts", "GROUP_OWNER", "src/features/editor/media/"],
  ["src/features/editor/useNativePlaybackSession.ts", "GROUP_OWNER", "src/features/editor/playback/"],
  ["src/features/editor/workspace/useNativePlaybackCache.ts", "GROUP_OWNER", "src/features/editor/playback/"],
  ["src/features/editor/playback/nested/PlayIndicator.tsx", "GROUP_DEPTH", "src/features/editor/playback/"],
  ["src/features/projects/RecentProjectsView.tsx", "GROUP_OWNER", "src/features/projects/recent/"],
  ["src/features/projects/storage/useRecentProjects.ts", "GROUP_OWNER", "src/features/projects/recent/"],
  ["src/features/projects/recent/nested/RecentCard.tsx", "GROUP_DEPTH", "src/features/projects/recent/"],
  ["src/features/projects/StoragePlanView.tsx", "GROUP_OWNER", "src/features/projects/storage/"],
  ["src/features/projects/import/useStorageDialog.ts", "GROUP_OWNER", "src/features/projects/storage/"],
  ["src/features/projects/storage/nested/PlanRow.tsx", "GROUP_DEPTH", "src/features/projects/storage/"],
  ["src/features/editor/Toolbar.TSX", "EXTENSION", ".tsx"],
  ["src/features/editor/Toolbar.jsx", "EXTENSION", ".tsx"],
  ["src/features/editor/utils/previewBadge.ts", "GENERIC_NAME", "职责"],
  ["src/features/editor/part2.ts", "GENERIC_NAME", "职责"],
  ["src/platform/ModelCard.tsx", "PLATFORM_UI", "src/features/"],
])("拒绝 %s 并给出可执行的改法 (%s)", (path, rule, hint) => {
  const [error] = checkFrontendLayout([path]);
  expect(error).toMatchObject({ path, rule });
  expect(error.fix).toContain(hint);
});

test("诊断排序稳定，与输入顺序和重复项无关", () => {
  const a = "src/features/ProjectHome.tsx";
  const b = "src/platform/Card.tsx";
  expect(checkFrontendLayout([b, a, b]).map(d => d.path)).toEqual([a, b]);
});

test("Git 扫描包含已跟踪和非忽略的新文件，不扫已删除文件、预览和构建目录", () => {
  const root = mkdtempSync(join(tmpdir(), "hatecut-layout-fixture-"));
  const git = (...args) => execFileSync("git", args, { cwd: root, stdio: "pipe" });
  const set = (path, value = "") => {
    const target = join(root, path);
    mkdirSync(dirname(target), { recursive: true });
    writeFileSync(target, value);
  };
  try {
    git("init", "--quiet", "--template=");
    set("empty-ignore");
    git("config", "core.excludesFile", join(root, "empty-ignore"));
    set(".gitignore", "/src/private-preview/\nnode_modules/\ndist/\n");
    set("src/main.tsx");
    set("src/features/editor/Removed.tsx");
    git("add", "--", "src/main.tsx", "src/features/editor/Removed.tsx");
    rmSync(join(root, "src/features/editor/Removed.tsx"));
    set("src/features/editor/preview.tsx"); // New, unstaged and deliberately wrong.
    set("src/private-preview/Hidden.tsx");
    set("src/node_modules/Hidden.tsx");
    set("dist/Hidden.tsx");
    set("scripts/probe.mjs");
    set("scripts/node_modules/generated.mjs");
    set("docs/spec/candidate.md");
    set("src-tauri/gen/private.rs");
    expect(gitWorktreePaths(root, ["scripts/", "docs/", "src-tauri/src/"])).toEqual([
      "docs/spec/candidate.md", "scripts/probe.mjs",
    ]);
    const paths = gitFrontendPaths(root);
    expect(paths).toEqual(["src/features/editor/preview.tsx", "src/main.tsx"]);
    expect(checkFrontendLayout(paths)).toMatchObject([{ path: "src/features/editor/preview.tsx", rule: "COMPONENT_NAME" }]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test.skipIf(!existsSync(join(repo, ".git")))("当前工作树的前端布局符合约定", () => {
  const paths = gitFrontendPaths(repo);
  expect(paths).toContain("src/main.tsx");
  const errors = checkFrontendLayout(paths);
  const details = errors.map(({ path, rule, fix }) => JSON.stringify(path) + " [" + rule + "] " + fix).join("\n");
  expect(errors, "\n" + details + "\n详见 docs/architecture.md → 前端文件与命名。").toEqual([]);
});
