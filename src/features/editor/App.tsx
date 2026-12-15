import { EditorToolbar } from "./workspace/EditorToolbar";
import { EditorTransport } from "./workspace/EditorTransport";
import { useEditorPlayback } from "../playback/useEditorPlayback";
import { useManuscriptProjection } from "../manuscript/document/useManuscriptProjection";
import type { SequenceTimeline } from "../timeline/WorkspaceTimeline";
import { useManuscriptMove } from "../manuscript/selection/useManuscriptMove";
import { useDraftCommands } from "./useDraftCommands";
import { useEditorShortcuts } from "./useEditorShortcuts";
import { useTextSelection } from "../manuscript/selection/useTextSelection";
import { useManuscriptAnnotation } from "../manuscript/annotations/useManuscriptAnnotation";
import { ManuscriptSelectionTools } from "../manuscript/selection/ManuscriptSelectionTools";
import { EditorSidebar } from "./workspace/EditorSidebar";
import { AssetLibrary, type AssetLibrarySource } from "../projects/AssetLibrary";
import { OutlineSidebar } from "../manuscript/annotations/ManuscriptOutline";
import { MarkSidebar } from "../manuscript/annotations/MarkSidebar";
import { unitAt } from "../manuscript/document/manuscriptUnits";
import { EditorWorkspace, useEditorLayout } from "./workspace/EditorWorkspace";
import { speechTrackState } from "../manuscript/speech/speechTrackState";
import { cueAlignmentSummary, type CueAlignment, type CueTarget } from "../manuscript/speech/cueAlignment";
import { useTranscriptionReview } from "../manuscript/speech/useTranscriptionReview";
import { EditTraceSidebar, EditorReviewTabs } from "../manuscript/traces/EditTraceReview";
import { reviewTraces } from "../manuscript/traces/traceEntries";
import { SpeechReviewSidebar } from "../manuscript/speech/SpeechReviewSidebar";
import type { SpeechIssueAccess } from "../manuscript/speech/SpeechIssues";
import { SpeechModelStatus, type SpeechModels } from "../manuscript/speech/SpeechModels";
import SpeechProgress, { SpeechTranscriptSkeleton } from "../manuscript/speech/SpeechProgress";
import type { SpeechJob, SpeechRepairResult, SpeechStage } from "../manuscript/speech/useSpeechJobs";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { rangeWithPoint } from "../timeline/timelineGestures";
import LiveReview from "./sessions/LiveReview";
import { type EditorLayoutStorage } from "./workspace/editorLayout";
import { useLiveProject, type Draft, type LiveSession } from "./sessions/liveSync";
import TranscriptSurface from "../manuscript/document/TranscriptSurface";
import { type Mark } from "../manuscript/annotations/marks";
import type { Workspace } from "../../shared/workspace";
import type { ImportedMedia } from "../projects/import/importMedia";
import type { SavedEdit } from "../../platform/projects";
import { fileName, trackName, type SourceTrack, type StructureKind, type WaveActions } from "../../shared/multitrack";
import { type AssetDrag } from "../../shared/mainSequence";
import "./App.css";
import "./workspace/WorkspaceFrame.css";

type DocumentView = "edit" | "source";

function time(seconds: number) {
  const tenths = Math.max(0, Math.floor(seconds * 10 + 0.0001));
  const hours = Math.floor(tenths / 36_000);
  const minutes = Math.floor(tenths / 600) % 60;
  return `${hours ? `${String(hours).padStart(2, "0")}:` : ""}${String(minutes).padStart(2, "0")}:${String(Math.floor(tenths / 10) % 60).padStart(2, "0")}.${tenths % 10}`;
}

const emptyWorkspace: Workspace = { source: { start: 0, end: 0 }, groups: [], order: [], firstEdit: { order: [], deleted: [] }, clipMap: new Map(), paragraphs: new Map() };

type AppProps = {
  layoutStorage?: EditorLayoutStorage;
  waveformLoading?: boolean;
  projectTitle?: string;
  versionControl?: ReactNode;
  demo?: Workspace;
  media?: ImportedMedia;
  active?: boolean;
  liveSession?: LiveSession;
  onHome?: (stop: () => void) => void;
  onCopyCodex?: () => Promise<void>;
  debugTools?: ReactNode;
  savedEdit?: SavedEdit;
  onSave?: (edit: SavedEdit) => void;
  projectError?: string;
  saveStatus?: string;
  sourceTrack?: SourceTrack;
  waveActions?: WaveActions;
  review?: ReactNode;
  trackControl?: SourceTrack;
  startAtSource?: number;
  initialSelection?: string[];
  onVisibleText?(id: string): void;
  sourceMarks?: Mark[];
  onSourceMark?: (mark: Mark) => Promise<void>;
  onCorrectText?: (ids: readonly string[], expected: string, text: string) => Promise<void>;
  onSourceStructure?: (id: string, entry: StructureKind) => Promise<void>;
  sequenceTimeline?: SequenceTimeline;
  cueAlignment?: ReadonlyMap<string, CueAlignment>;
  onRetryAlignment?(cues: readonly CueTarget[]): Promise<void>;
  sourceLibrary?: AssetLibrarySource & {
    speechModels?: SpeechModels | null;
    speechRepair?(target: { assetId: string; stream: number }, stage?: SpeechStage): Promise<SpeechRepairResult>;
    speechIssues?: SpeechIssueAccess;
    timingPath?: string;
    playbackCache?: ReactNode;
    speechLoading?: boolean;
    speechSetupError?: string;
  };
};

export default function App({
  layoutStorage, waveformLoading, projectTitle, versionControl, demo = emptyWorkspace, media, active: isActive = true,
  liveSession, onHome, onCopyCodex, debugTools, savedEdit, onSave, projectError, saveStatus, sourceTrack, waveActions,
  review, trackControl, startAtSource, initialSelection, onVisibleText, sourceMarks, onSourceMark, onCorrectText,
  onSourceStructure, sourceLibrary, sequenceTimeline, cueAlignment, onRetryAlignment,
}: AppProps) {
  const { source, groups, firstEdit, editTraces } = demo;
  const [history, setHistory] = useState<Draft[]>(savedEdit?.history ?? [{ ...firstEdit, moved: [], placements: {} }]);
  const [revision, setRevision] = useState(savedEdit?.revision ?? 0);
  const [draftView, setView] = useState<DocumentView>("edit");
  const view = sourceTrack ? "source" : draftView;
  const layout = useEditorLayout(layoutStorage, Boolean(sourceLibrary?.speechIssues || editTraces),
    Boolean(sourceTrack && waveActions && !sourceTrack.sequenceOnly));
  const { sidebarVisible, showReview, canReview, showMarks, showWave, toggleWave, reviewTab } = layout;
  const [localMarks, setLocalMarks] = useState(() => savedEdit?.marks ?? []);
  useEffect(() => {
    onSave?.({ history, revision, marks: localMarks });
  }, [history, revision, localMarks, onSave]);
  const [draggedAsset, setDraggedAsset] = useState<AssetDrag>();

  const [notice, setNotice] = useState("");
  const [codexFeedback, setCodexFeedback] = useState("");
  useEffect(() => {
    if (!codexFeedback) return;
    const timeout = window.setTimeout(() => setCodexFeedback(""), 5500);
    return () => window.clearTimeout(timeout);
  }, [codexFeedback]);

  const documentRef = useRef<HTMLDivElement>(null);
  const [traceRequest, setTraceRequest] = useState<{ id: string }>();
  const [activeTrace, setActiveTrace] = useState<string>();
  const traceList = useMemo(() => editTraces
    ? reviewTraces([...editTraces.before.values()].flat().concat(editTraces.trailing))
    : [], [editTraces]);
  const visibleReviewTab = sourceLibrary?.speechIssues ? reviewTab : "traces";
  const [reviewHost, setReviewHost] = useState<HTMLDivElement | null>(null);
  const live = useLiveProject(liveSession, isActive);
  const snapshot = live.snapshot;
  const marks = sourceMarks ?? snapshot?.data.marks ?? localMarks;
  const sourceDraft = useMemo<Draft>(() => ({ ...firstEdit, moved: [], placements: {} }), [firstEdit]);
  const edit = snapshot?.draft ?? (sourceTrack ? sourceDraft : history[revision]);
  const removedWords = waveActions?.removedWords;
  const { order, place, clipOf, visible, blocks, filters, emotionGroups, emotionNotes, wordTiming } = useManuscriptProjection({
    workspace: demo, edit, view, showMarks, removedWords, marks, hasTrack: Boolean(sourceTrack), time,
  });
  const selection = useTextSelection({
    initialSelection, order, clipOf, deleted: edit.deleted, removedWords, view, busy: live.busy,
    onChange(id, keepPlayback) {
      annotations.reset();
      seekSelection(id, keepPlayback);
    },
    onDismiss() { annotations.closeForms(); },
  });
  const { chosen, first, active, partialSlices, changeSelection, dismissSelection } = selection;
  const annotations = useManuscriptAnnotation({
    chosen, clipOf, order, groups, place, marks, canMark: !sourceTrack || Boolean(onSourceMark),
    onSourceStructure, onCorrectText, dismissSelection, setNotice,
    onSourceMark,
    saveMark(mark) {
      if (snapshot) return live.write({ op: "add_mark", mark });
      setLocalMarks([...marks, mark]);
    },
    onMarkSaved() {
      filters.reset();
      layout.revealMarks();
    },
  });
  const { openHeading } = annotations;
  const playback = useEditorPlayback({
    media, isActive, sourceTrack, trackControl, source, startAtSource, speechCues: demo.speech?.cues,
    initialEdit: savedEdit?.history[savedEdit.revision] ?? firstEdit, edit, order, clipOf, view,
    revision: snapshot?.revision, selection, setNotice,
  });
  const { playing, currentPosition, total, ready, playSequence, preview, trackStatus,
    playbackCue, followPlayback, timelineSeek, pauseFollowing, seekSelection } = playback;
  const pendingDeletes = waveActions?.pendingDeletes;
  const scopedSpeech = sourceLibrary?.selected
    ? sourceLibrary.speechJobs?.filter((job) => job.assetId === sourceLibrary.selected && job.stream === sourceTrack?.track)
    : sourceLibrary?.speechJobs;
  const speechFallbackAsset = sourceLibrary?.assets.find((asset) => asset.id === sourceLibrary.selected) ?? sourceLibrary?.assets[0];
  const { transcriptionGaps, openInlineReview, closeInlineReview, reviewAnchor, popover: reviewPopover, retryReview } = useTranscriptionReview({
    jobs: sourceLibrary?.speechJobs, issueAccess: sourceLibrary?.speechIssues, visible, clipOf, time,
    reviewHost, documentRef, dismissSelection, locateReview,
  });
  const hasTimedText = wordTiming.characters > 0 || wordTiming.cues > 0;
  const waitingForFirstWords = !hasTimedText && scopedSpeech?.some((job) => job.kind === "transcribe" && speechTrackState(job).active);
  function setWavePoint(point: "start" | "end") {
    if (!waveActions || waveActions.busy || !total) return;
    if (sequenceTimeline) dismissSelection();
    waveActions.select(rangeWithPoint(waveActions.range, Math.max(0, Math.min(total, currentPosition)), point));
  }

  function changeView(next: DocumentView) {
    playback.positionForView(next);
    setView(next);
    if (first && next === "source") selection.selectSources();
  }

  const alignmentSummary = useMemo(() => cueAlignment && cueAlignmentSummary(cueAlignment), [cueAlignment]);
  function revealAlignment(id: string) {
    const target = documentRef.current?.querySelector<HTMLElement>(`[data-align-cue="${CSS.escape(id)}"]`);
    target?.scrollIntoView({ block: "center" });
    target?.focus({ preventScroll: true });
    return Boolean(target);
  }

  function reveal(ids: string[]) {
    changeSelection(ids);
    requestAnimationFrame(() => {
      const target = documentRef.current?.querySelector(`[data-piece="${ids[0]}"]`);
      target?.scrollIntoView({ block: "center" });
    });
  }

  async function apply(next: Draft, message: string, ids = chosen) {
    playback.stop();
    if (snapshot) {
      if (!await live.write({ op: "commit", revision: snapshot.revision, draft: next })) return;
    } else {
      setHistory([...history.slice(0, revision + 1), next]);
      setRevision(revision + 1);
    }
    selection.afterEdit(ids);
    if (ids.length) playback.positionAfterEdit(next, ids[0]);
    setNotice(message);
  }

  function travel(index: number) {
    if (snapshot) {
      playback.stop();
      void live.write({ op: index < revision ? "undo" : "redo", revision: snapshot.revision });
      return;
    }
    if (!history[index]) return;
    playback.stop();
    setRevision(index);
    selection.retain(history[index].order);
    setNotice(index < revision ? "已撤销" : "已重做");
  }

  const commands = useDraftCommands({ selection, view, edit, place, sourceTrack, waveActions, apply, setNotice });
  const move = useManuscriptMove({
    selection, order, groups, place, clipOf, sourceTrack, waveActions, editing: view === "edit",
    documentRef, setNotice, moveDraft: commands.moveDraft,
  });
  const handleKeys = useEditorShortcuts({
    play: isActive && ready ? playSequence : undefined,
    mark: isActive && waveActions && !waveActions.busy && total > 0 ? setWavePoint : undefined,
  }, { commands, move: move.shortcuts, selection, waveActions, sourceTrack, documentRef, travel, revision });

  const title = projectTitle ?? sourceTrack?.name ?? (media ? media.name.replace(/\.[^.]+$/, "") : "未命名项目");
  const status = projectError || sourceTrack?.error || playback.error || live.error || waveActions?.deleteError || codexFeedback || waveActions?.status ||
    (sourceTrack?.preparing ? "正在准备试听…" : live.busy ? "正在同步…" : notice || saveStatus);
  const versionStatus = status?.match(/^(?:主序列|已保存) · 音频版本 \d+(?: · (\d+ 处静音))?$/);
  const handleStatus = versionStatus ? ["已保存", versionStatus[1]].filter(Boolean).join(" · ") : status;

  function speechTrackLabel({ assetId, stream }: Pick<SpeechJob, "assetId" | "stream">) {
    const asset = sourceLibrary?.assets.find((item) => item.id === assetId);
    const track = asset?.media.tracks.find((item) => item.streamIndex === stream);
    if (!asset || !track) return undefined;
    return (sourceLibrary?.assets.length ?? 0) > 1 ? `${trackName(track)} / ${fileName(asset.path)}` : trackName(track);
  }

  function locateReview(filter: Parameters<SpeechIssueAccess["locate"]>[0], target: Parameters<SpeechIssueAccess["locate"]>[1]) {
    if (!sourceLibrary?.speechIssues?.locate(filter, target)) return false;
    dismissSelection();
    playback.resumeFollowing();
    return true;
  }

  return (
    <div className="desktop editing-workspace" onKeyDown={handleKeys} onDragEnd={() => { move.finishDrag(); setDraggedAsset(undefined); }}
      onDragOver={move.clearOutside}>
      <EditorToolbar layout={layout} title={title} subtitle={sourceTrack?.sequenceOnly && projectTitle ? sourceTrack.name : undefined}
        onHome={onHome} versionControl={versionControl} onCopyCodex={onCopyCodex} setCodexFeedback={setCodexFeedback}
        sourceTrack={sourceTrack} waveActions={waveActions} speechReview={Boolean(sourceLibrary?.speechIssues)}
        playback={playback} view={view} changeView={changeView}
        history={{
          busy: live.busy, canUndo: snapshot ? snapshot.canUndo : revision > 0,
          canRedo: snapshot ? snapshot.canRedo : revision < history.length - 1,
          undo: () => travel(revision - 1), redo: () => travel(revision + 1),
        }} />

      <EditorWorkspace layout={layout} onReviewClose={sourceLibrary?.speechIssues?.stopListening}
        library={
          <EditorSidebar sidebarVisible={sidebarVisible}
            assets={sourceLibrary && <AssetLibrary sourceLibrary={sourceLibrary} sequenceOnly={sourceTrack?.sequenceOnly}
              sequenceTimeline={sequenceTimeline} currentPosition={currentPosition} onDrag={setDraggedAsset} />}
            outline={<OutlineSidebar groups={groups} visible={visible} order={order} place={place} first={first}
              source={Boolean(sourceTrack)} editing={view === "edit"} {...move.outline}
              rename={onSourceStructure ? openHeading : undefined} reveal={reveal} />}
            marks={<MarkSidebar filters={filters} emotionGroups={emotionGroups} chosen={chosen} clipOf={clipOf} reveal={reveal} />} />
        }
        review={showReview && canReview && <EditorReviewTabs tab={visibleReviewTab} setTab={tab => {
          if (tab === "traces") closeInlineReview();
          layout.selectReview(tab);
        }} speech={sourceLibrary?.speechIssues && <SpeechReviewSidebar jobs={sourceLibrary.speechJobs ?? []} trackLabel={speechTrackLabel}
          host={reviewHost} access={{ ...sourceLibrary.speechIssues, locate: locateReview, anchor: reviewAnchor }} />}
          traces={<EditTraceSidebar traces={traceList} active={activeTrace} locate={trace => {
            closeInlineReview();
            layout.revealMarks();
            setTraceRequest({ id: trace.id });
          }} />} />}
        timeline={<EditorTransport playback={playback} sourceTrack={sourceTrack} waveActions={waveActions}
          sequenceTimeline={sequenceTimeline} draggedAsset={draggedAsset} waveformLoading={waveformLoading}
          showWave={showWave} toggleWave={toggleWave} setWavePoint={setWavePoint} first={first}
          dismissSelection={dismissSelection} setPrimary={sourceLibrary?.setPrimary} />}>
        <main className="manuscript editor-manuscript"
          onWheel={playing ? pauseFollowing : undefined}
          onTouchMove={playing ? pauseFollowing : undefined}>
          <div className="document-page">
            <div className="manuscript-chrome" role="group" aria-label="文稿工具栏">
              <div className="manuscript-context"><span>{trackStatus}</span>
                {media?.subtitleName && <span title={media.subtitleName}>{media.subtitleName}</span>}
                {alignmentSummary?.first ? <button type="button" className="cue-alignment-summary"
                  onClick={() => revealAlignment(alignmentSummary.first!)}>
                  {[
                    alignmentSummary.pending > 0 && `${alignmentSummary.pending} 句待对齐`,
                    alignmentSummary.aligning > 0 && `${alignmentSummary.aligning} 句正在对齐`,
                    alignmentSummary.review > 0 && `${alignmentSummary.review} 句需核对`,
                    alignmentSummary.paused > 0 && `${alignmentSummary.paused} 句暂停`,
                    alignmentSummary.confirmed > 0 && `${alignmentSummary.confirmed} 句保留句级时间`,
                  ].filter(Boolean).join(" · ")}
                </button> : sourceLibrary && (wordTiming.cues > 0 || wordTiming.characters > 0) &&
                  <span>{[wordTiming.characters > 0 && `已对齐 ${wordTiming.characters} 字`,
                    wordTiming.cues > 0 && `${wordTiming.cues} 条仅有句级时间`].filter(Boolean).join(" · ")}</span>}
              </div>
            </div>
            {move.cutStatus}
            {pendingDeletes?.filter(({ anchor }) => !visible.includes(anchor)).map((pending) => <div key={pending.key} className="pending-delete-status">
              <span role="status">{pending.committing ? "正在保存删除" : "正在定位剪口"} · {pending.text}</span>
              {!pending.committing && <button type="button" onClick={() => waveActions?.cancelDelete?.(pending.key)}>取消删除</button>}
            </div>)}
            {review}
            {liveSession && snapshot && <LiveReview path={liveSession.path} snapshot={snapshot}
              describe={(id) => clipOf(id).text} busy={live.busy} error={live.error}
              onApprove={(id) => { void live.write({ op: "approve", id }); }} onReveal={reveal} />}

            <ManuscriptSelectionTools selection={selection} documentRef={documentRef} dragging={move.dragging}
              sourceTrack={sourceTrack} waveActions={waveActions} cueAlignment={cueAlignment} onRetryAlignment={onRetryAlignment}
              notice={notice} setNotice={setNotice} remove={commands.remove} annotations={annotations} time={time}
              editButtons={commands.buttons}
              audition={<>
                {!sourceTrack?.sequenceOnly && <button className={playback.previewKind === "original" ? "audition playing" : "audition"} disabled={!first || !ready} onClick={() => preview("original")}>试听原版</button>}
                {(!sourceTrack || waveActions?.deleteWords) && <button className={playback.previewKind === "edited" ? "audition playing" : "audition"} disabled={!first || !ready || (!sourceTrack && !playback.hasEditedAudio)} onClick={() => preview("edited")}>试听剪后</button>}
              </>} />
            {!(showMarks && traceList.length) && (waitingForFirstWords || !blocks.length && !hasTimedText) ? (
              sourceLibrary?.assets.length ? transcriptionGaps.map((gap) => <button key={gap.id} className="transcription-gap" data-transcription-review={gap.id} onClick={() => openInlineReview(gap.id)}>{gap.label}</button>) : <section className="untimed-document" aria-label="待对齐文稿">
                <h2>{media?.draft ? "文稿待对齐" : "还没有带时间的文稿"}</h2>
                <p>{waveActions ? "拖选底部波形即可剪辑。也可定位后设置选区起点和终点。" : sourceTrack ? "对齐文稿准备好后会显示在这里。当前可以切换音轨或定位试听。" : "当前可试听原音。可从「导入素材」选配 SRT，按字幕时间剪辑。"}</p>
                {media?.draft && <pre>{media.draft}</pre>}
              </section>
            ) : <div ref={documentRef} {...move.clipboard}>
              <TranscriptSurface prioritizeViewport={Boolean(demo.speech && blocks.length >= 80)} transcriptionGaps={transcriptionGaps} onTranscriptionGap={openInlineReview} blocks={blocks} emotionNotes={emotionNotes} cueAlignment={cueAlignment} onRetryAlignment={onRetryAlignment} selected={chosen} partialSlices={partialSlices} {...move.surface}
                traceReview={{ entries: showMarks ? traceList : [], host: reviewHost, request: traceRequest, onActive: setActiveTrace }}
                onVisibleText={onVisibleText} onRestoreMove={waveActions?.restoreMove} onRestoreDelete={waveActions?.restoreDelete} pendingDeletes={pendingDeletes} onCancelDelete={waveActions?.cancelDelete}
                playbackId={playbackCue?.id} playbackKind={playbackCue?.kind}
                playing={playing} followPlayback={followPlayback && !annotations.editing} timelineSeek={timelineSeek}
                onSuspendFollowing={pauseFollowing}
                onRange={(left, right, extend, ranged, slices) => selection.selectRange(left, right, extend, playing && (ranged || extend), slices)}
                onChapter={(id) => onSourceStructure ? openHeading(id) : changeSelection(unitAt(order, id, "chapter", place))}
                onHeadingAtCaret={onSourceStructure ? (id, after) => {
                  const target = after ? order[order.indexOf(id) + 1] : id;
                  if (target) openHeading(target);
                  else setNotice("标题需要有后续正文。请把光标放到该段正文之前。");
                } : undefined}
                headingAnchor={annotations.headingAnchor} headingEditor={annotations.headingEditor}
              />
              {move.endTarget}
            </div>}
            {sourceLibrary && <SpeechTranscriptSkeleton jobs={scopedSpeech ?? []}
              hasMedia={Boolean(sourceLibrary.assets.length)} hasText={hasTimedText || Boolean(speechFallbackAsset?.alignedStreams.length)}
              loading={sourceLibrary.speechLoading ?? false} error={sourceLibrary.speechSetupError} />}
          </div>
        </main>
        <div className="speech-review-host" ref={setReviewHost} />
        {reviewPopover}
      </EditorWorkspace>

      <footer className="editor-status" aria-label="剪辑状态">
        <span role="status" title={versionStatus ? status : undefined}>{handleStatus ?? ""}</span>
        {sourceLibrary && <SpeechProgress timingPath={sourceLibrary.timingPath} playbackCache={sourceLibrary.playbackCache} retryReview={retryReview} jobs={scopedSpeech ?? []} hasMedia={Boolean(sourceLibrary.assets.length)}
          loading={sourceLibrary.speechLoading ?? false} hasText={hasTimedText}
          hasSubtitle={({ assetId, stream }) => sourceLibrary.assets.some(item => item.id === assetId && item.alignedStreams.includes(stream))}
          subtitleFor={({ assetId, stream }) => {
            const asset = sourceLibrary.assets.find(item => item.id === assetId);
            const add = sourceLibrary.importSubtitle;
            return asset && add && !asset.alignedStreams.includes(stream) && !sourceLibrary.busy
              ? () => add(asset, stream) : undefined;
          }}
          fallback={speechFallbackAsset && { assetId: speechFallbackAsset.id, stream: sourceLibrary.selected
            ? sourceTrack?.track ?? speechFallbackAsset.media.primaryStreamIndex : speechFallbackAsset.media.primaryStreamIndex }}
          trackLabel={speechTrackLabel} openReview={sourceLibrary.speechIssues ? layout.openSpeech : undefined}
          inlineReview={Boolean(alignmentSummary?.review)} error={sourceLibrary.speechSetupError} onControl={sourceLibrary.speechControl} onRepair={sourceLibrary.speechRepair} />}
        <span><i aria-hidden="true" />{playing ? "正在听" : "试听"}：{trackStatus}</span>
        {active && <span>选区 {(chosen.reduce((sum, id) => { const clip = clipOf(id); return sum + clip.end - clip.start; }, 0)).toFixed(3)} 秒</span>}
        {sourceLibrary?.speechModels !== undefined && <SpeechModelStatus models={sourceLibrary.speechModels} />}
        {debugTools}
      </footer>
    </div>
  );
}
