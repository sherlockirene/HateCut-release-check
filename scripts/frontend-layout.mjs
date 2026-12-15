import { execFileSync } from "node:child_process";
import { lstatSync } from "node:fs";
import { join } from "node:path";

const roots = new Set(["app", "features", "platform", "shared"]);
const entryFiles = new Set(["src/main.tsx", "src/vite-env.d.ts"]);
// List the units already moved as a group, not every possible "trace" name.
const traceFiles = new Set([
  "EditTraceReview.css", "EditTraceReview.stories.tsx", "EditTraceReview.test.ts",
  "EditTraceReview.tsx", "EditTraceReviewStory.css", "MoveTraceLink.css",
  "MoveTraceLink.test.ts", "MoveTraceLink.tsx", "traceEntries.ts",
]);
const traceRoot = "src/features/manuscript/traces";
// Only classify source families already grouped by responsibility.
// Match the stem so their tests, stories and CSS stay beside them.
const featureGroups = {
  manuscript: {
    "document": ("TranscriptSurface article manuscriptChanges manuscriptUnits speechPages transcriptImport " +
      "transcriptDecorations transcriptPositions transcriptProjection useMainDocument useManuscriptProjection " +
      "useNearbyParagraphs").split(" "),
    "selection": ("ManuscriptSelectionTools SelectionTools textSelection useManuscriptMove useTextSelection").split(" "),
    "annotations": ("ManuscriptOutline MarkSidebar emotions marks useManuscriptAnnotation").split(" "),
    "speech": ("CueAlignment SpeechIssues SpeechModels SpeechProgress SpeechReviewForm SpeechReviewPopover " +
      "SpeechReviewSidebar TaskTimings alignmentRanges cueAlignment reviewPlacement speechBusy " +
      "speechEvents speechSession speechTrackState transcriptionReview useSpeechJobs " +
      "useTranscriptionReview").split(" "),
  },
  projects: {
    "import": ("ImportPage NewProjectSheet importMedia").split(" "),
    storage: ["StorageDialog", "StorageDialogFlow", "StoragePlanView", "useStorageDialog"],
    recent: ["RecentProjectsView", "manageRecentProject", "recentProjects", "useRecentProjects"],
    relink: ["ProjectRelinkView", "useProjectRelink"],
  },
  editor: {
    media: ["useEditorMediaImport", "useEditorWaveforms", "useProjectAssetInventory", "useSourceAudition", "useSourceTrackDocument"],
    playback: ["useNativePlaybackSession", "useNativePlaybackCache"],
    "workspace": ("EditorSidebar EditorToolbar EditorTransport EditorWorkspace WorkbenchPreview Workspace " +
      "WorkspaceFrame editorLayout workspaceSample").split(" "),
    "sessions": ("LiveReview ProjectOpening ProjectSnapshots liveSync saveVersionedTimelineEdit snapshotTree useProjectExit").split(" "),
    "activity": ("AgentActivityPreview AgentDebugMenu CliActivityIndicator ProjectCliActivity " +
      "SpeechPerformance cliActivity").split(" "),
  },
};
const vague = /^(?:utils?|helpers?|misc|polyfills?|part[0-9]+)$/i;
const collection = /^(?:__tests__|__stories__|tests|stories)$/i;
const appFile = /\.(tsx?|jsx?|[cm][jt]s|css)$/i;
const directoryName = /^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/;
const componentName = /^[A-Z][A-Za-z0-9]*$/;
const scriptName = /^[a-z][A-Za-z0-9]*$/;

export function gitWorktreePaths(root, scopes) {
  // Git already knows what counts as private/generated, including local ignore
  // rules. Include new files before staging; omit names deleted from the worktree.
  const paths = execFileSync("git", [
    "ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", ...scopes,
  ], { cwd: root, encoding: "utf8" }).split("\0").filter(Boolean);
  return [...new Set(paths)].sort().filter(path => {
    try {
      const info = lstatSync(join(root, path));
      return info.isFile() || info.isSymbolicLink();
    } catch (error) {
      if (error.code === "ENOENT" || error.code === "ENOTDIR") return false;
      throw error;
    }
  });
}

export const gitFrontendPaths = root => gitWorktreePaths(root, ["src/"]);

function inspect(path) {
  if (!path.startsWith("src/") || !appFile.test(path) || entryFiles.has(path)) return;
  const [, area, ...inside] = path.split("/");
  const issue = (rule, fix) => ({ path, rule, fix });
  if (!roots.has(area) || inside.length === 0) {
    return issue("SRC_ROOT", "请按职责放到 src/app/、src/features/<功能>/、src/platform/ 或 src/shared/；src 根只保留 main.tsx 和 vite-env.d.ts。");
  }
  if (area === "features" && inside.length < 2) {
    return issue("FEATURE_OWNER", "请把文件放到具体功能目录中，例如 src/features/projects/，不要直接放在 features/。");
  }
  const file = inside.pop();
  if (area === "features" && inside[0] === "manuscript" &&
      traceFiles.has(file) && path !== traceRoot + "/" + file) {
    return issue("TRACE_OWNER", "剪辑痕迹的组件、样式、测试和预览放在 " + traceRoot + "/。");
  }
  if (area === "features" && Object.hasOwn(featureGroups, inside[0])) {
    const [feature, group] = inside;
    const groups = featureGroups[feature];
    const stem = file.split(".", 1)[0];
    const owner = Object.keys(groups).find(name => groups[name].includes(stem));
    if (owner && path !== `src/features/${feature}/${owner}/${file}`) {
      return issue("GROUP_OWNER", `请把 ${file} 放到 src/features/${feature}/${owner}/，同职责的测试、样式和预览就近放置。`);
    }
    if (inside.length > 2 && Object.hasOwn(groups, group)) {
      return issue("GROUP_DEPTH", `请将文件直接放在 src/features/${feature}/${group}/；不要在这个职责下再叠一层目录。`);
    }
  }
  for (const dir of inside) {
    if (collection.test(dir)) return issue("COLOCATION", "测试和 Storybook 请与被验证的功能文件就近放置，不另建 tests/、__tests__/ 或 stories/ 汇总目录。");
    if (vague.test(dir)) return issue("GENERIC_NAME", "请用具体职责命名目录，不要用 utils、helpers、misc、polyfills 或 partN。");
    if (!directoryName.test(dir)) return issue("DIR_NAME", "目录使用小写英文加连字符，例如 editor 或 storage-plan。");
  }
  if (file.endsWith(".css")) {
    const stem = file.slice(0, -4);
    if (vague.test(stem)) return issue("GENERIC_NAME", "请用具体职责给样式命名。");
    if (!/^[A-Za-z][A-Za-z0-9]*(?:-[a-z0-9]+)*$/.test(stem)) {
      return issue("STYLE_NAME", "样式名与组件名一致，例如 EditorToolbar.css；跨组件样式可用 theme.css 或 cue-overlay.css。");
    }
    return;
  }
  if (!/\.(?:ts|tsx)$/.test(file)) {
    return issue("EXTENSION", "手写前端用小写 .ts 或 .tsx，样式用 .css；不要用 JS/JSX 或大写扩展名。");
  }
  const match = /^([^.]+)(?:\.(test|stories|d))?\.(ts|tsx)$/.exec(file);
  if (!match || match[2] === "d" && match[3] !== "ts") {
    return issue("SUFFIX", "测试用 .test.ts/.test.tsx，预览用 .stories.tsx，类型声明用 .d.ts。");
  }
  const [, stem, kind, suffix] = match;
  if (kind === "stories" && suffix !== "tsx") {
    return issue("STORY_EXTENSION", "当前 Storybook 只加载 .stories.tsx，请使用该后缀。");
  }
  if (vague.test(stem)) return issue("GENERIC_NAME", "请用具体职责命名文件，不要用 utils、helpers、misc、polyfills 或 partN。");
  if (area === "platform" && (kind === "stories" || !kind && suffix === "tsx")) {
    return issue("PLATFORM_UI", "原生适配留在 src/platform/*.ts，带视图的组件移到 src/features/<功能>/ 或 src/shared/。");
  }
  if (kind === "test") {
    if (!scriptName.test(stem) && !componentName.test(stem)) {
      return issue("TEST_NAME", "测试名称沿用功能或文件名，例如 projectFiles.test.ts 或 ProjectHome.test.tsx。");
    }
  } else if (kind === "stories" || !kind && suffix === "tsx" && !/^use[A-Z][A-Za-z0-9]*$/.test(stem)) {
    if (!componentName.test(stem)) {
      return issue("COMPONENT_NAME", "组件与 Storybook 用 PascalCase，例如 EditorToolbar.tsx；包含 JSX 的 Hook 用 useProjectExit.tsx。");
    }
  } else if (!scriptName.test(stem)) {
    return issue("TS_NAME", "普通 TypeScript 文件用 lowerCamelCase，例如 formatTime.ts；Hook 用 useX，例如 useMainDocument.ts。");
  }
}

export function checkFrontendLayout(paths) {
  return [...new Set(paths)].sort().flatMap(path => {
    const error = inspect(path);
    return error ? [error] : [];
  });
}
