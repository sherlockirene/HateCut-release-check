import { expect, test } from "vitest";
import { speechTrackState } from "./speechTrackState";

const job = { paused: true, running: 0, queued: 3, cancelled: 0 };
test("暂停整轨只唤醒手动任务，旧取消记录在无活动任务时可继续", () => {
  expect(speechTrackState(job)).toMatchObject({ paused: true, active: false, shouldRun: false });
  expect(speechTrackState({ ...job, manualQueued: 2 })).toMatchObject({ paused: true, active: false, shouldRun: true, waitingForResume: 1 });
  expect(speechTrackState({ ...job, paused: false, cancelled: 1 })).toMatchObject({ active: true, paused: false });
  expect(speechTrackState({ ...job, paused: false, queued: 0, cancelled: 1 })).toMatchObject({ paused: true, shouldRun: false });
});
