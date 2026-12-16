// Pure demo model for Takewise's interactive web sample.
// Mirrors takewise-core's pace_fill and prerecorded earth.takewise check results.

export const CLIP = {
  filmOffset: 22.0, // clip t=0.0 corresponds to 0:22.0 in earth.takewise
  duration: 8.2, // 22.0s -> 30.2s (3.0s count-in + 4.1s slot + 1.1s tail)
  slotStart: 3.0, // 0:25.0
  slotEnd: 7.1, // 0:29.1 (4.1s slot)
  lineId: "capsule",
  text: "A capsule waits at its port, ready to bring the crew home.",
  note: "Calm. Let it land on “home”.",
  nextLine: "From up here, a storm is something you look down on.",
};

export const LINES = [
  { id: "orbit", index: 1, takes: 1, chosen: 1, start: 1.0, end: 5.5 },
  { id: "coast", index: 2, takes: 1, chosen: 1, start: 12.5, end: 15.5 },
  { id: "capsule", index: 3, takes: 2, chosen: null, start: 25.0, end: 29.1, active: true },
  { id: "storm", index: 4, takes: 1, chosen: null, start: 32.5, end: 36.0 },
  { id: "ocean", index: 5, takes: 1, chosen: 1, start: 41.0, end: 51.5 },
  { id: "desert", index: 6, takes: 1, chosen: 1, start: 52.5, end: 57.5 },
];

// Exact word timings and check results from build/screenshots/earth.takewise/takes.jsonl
// (capsule takes 3 and 4, spoken by macOS say and checked by Takewise + whisper.cpp).
export const TAKES = [
  {
    id: 1,
    label: "Take 1",
    verdict: "retake",
    reason: "missing “home”",
    summary: "Heard up to “crew.” Missing word: “home”.",
    detail: "Speech ends 0.86 s before slot end · Peak −9.0 dBFS · Room −66.2 dBFS",
    proposed: false,
    missingIndex: 11,
    missedAt: 6.24,
    speech: [3.25, 6.24],
    audio: { ogg: "/media/take-1.ogg", mp3: "/media/take-1.mp3" },
    vtt: "/media/take-1.vtt",
    words: [
      { text: "A", start: 3.34, end: 3.56 },
      { text: "capsule", start: 3.76, end: 4.06 },
      { text: "waits", start: 4.06, end: 4.28 },
      { text: "at", start: 4.28, end: 4.41 },
      { text: "its", start: 4.44, end: 4.82 },
      { text: "port,", start: 4.82, end: 5.3 },
      { text: "ready", start: 5.3, end: 5.48 },
      { text: "to", start: 5.48, end: 5.56 },
      { text: "bring", start: 5.7, end: 5.84 },
      { text: "the", start: 5.84, end: 6.12 },
      { text: "crew", start: 6.12, end: 6.55 },
      { text: "home.", start: null, end: null, missing: true },
    ],
    captions: [
      { start: 0.0, end: 3.0, text: "[Count-in: 3, 2, 1]" },
      { start: 3.25, end: 5.3, text: "A capsule waits at its port," },
      { start: 5.3, end: 6.55, text: "ready to bring the crew." },
      { start: 6.55, end: 8.2, text: "[Silence: missing “home”]" },
    ],
    // 82 RMS bins (0.1 s per bin) extracted from takes/capsule/003.wav
    peaks: [
      0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 35, 22, 54, 42,
      14, 59, 50, 60, 15, 60, 50, 38, 14, 33, 54, 33, 1, 0, 11, 61, 56, 49, 41, 39, 68, 73, 31, 36, 55, 30, 3, 0, 0, 0,
      0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ],
  },
  {
    id: 2,
    label: "Take 2",
    verdict: "keep",
    reason: "all 12 words matched",
    summary: "All 12 words matched. Fits cleanly inside the 4.1 s slot.",
    detail: "Speech ends 0.59 s before slot end · Peak −9.0 dBFS · Room −66.2 dBFS",
    proposed: true,
    missingIndex: -1,
    missedAt: null,
    speech: [3.25, 6.51],
    audio: { ogg: "/media/take-2.ogg", mp3: "/media/take-2.mp3" },
    vtt: "/media/take-2.vtt",
    words: [
      { text: "A", start: 3.34, end: 3.56 },
      { text: "capsule", start: 3.76, end: 4.06 },
      { text: "waits", start: 4.06, end: 4.28 },
      { text: "at", start: 4.28, end: 4.41 },
      { text: "its", start: 4.46, end: 4.82 },
      { text: "port,", start: 4.82, end: 5.3 },
      { text: "ready", start: 5.3, end: 5.48 },
      { text: "to", start: 5.48, end: 5.63 },
      { text: "bring", start: 5.7, end: 5.84 },
      { text: "the", start: 5.84, end: 5.96 },
      { text: "crew", start: 6.06, end: 6.44 },
      { text: "home.", start: 6.44, end: 6.87 },
    ],
    captions: [
      { start: 0.0, end: 3.0, text: "[Count-in: 3, 2, 1]" },
      { start: 3.25, end: 5.3, text: "A capsule waits at its port," },
      { start: 5.3, end: 7.05, text: "ready to bring the crew home." },
    ],
    // 82 RMS bins (0.1 s per bin) extracted from takes/capsule/004.wav
    peaks: [
      0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 35, 22, 54, 42,
      14, 59, 50, 60, 15, 60, 50, 38, 14, 33, 54, 33, 1, 0, 11, 61, 56, 48, 41, 39, 68, 73, 30, 41, 68, 49, 62, 50, 31,
      1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ],
  },
];

// Mirrors takewise_core::timing::pace_fill.
export function paceFill(text, slotStart, slotEnd, nowS) {
  const total = [...text].length;
  const span = slotEnd - slotStart;
  if (Number.isNaN(span) || span <= 0) return nowS >= slotStart ? total : 0;
  const fraction = Math.min(1, Math.max(0, (nowS - slotStart) / span));
  return Math.min(total, Math.round(fraction * total));
}

export function createState() {
  return {
    selectedTake: 1,
    chosenTake: null,
    time: 0,
    playing: false,
    captionsOn: true,
    muted: false,
    played: false,
    compared: false,
    discoveredMissing: false,
    kept: false,
  };
}

export function currentTake(state) {
  return TAKES.find((take) => take.id === state.selectedTake) ?? TAKES[0];
}

export function selectTake(state, id) {
  const target = TAKES.find((take) => take.id === id);
  if (!target || target.id === state.selectedTake) return { changed: false, event: null };
  state.selectedTake = target.id;
  state.time = 0;
  state.compared = true;
  return { changed: true, event: "compare" };
}

export function chooseSelected(state) {
  const take = currentTake(state);
  state.chosenTake = take.id;
  if (take.verdict === "keep") {
    state.kept = true;
    return { take, isKeeper: true, event: "keep" };
  }
  return { take, isKeeper: false, event: null };
}

export function markTime(state, time) {
  state.time = Math.min(CLIP.duration, Math.max(0, time));
  const take = currentTake(state);
  if (take.missedAt !== null && state.time >= take.missedAt) {
    state.discoveredMissing = true;
  }
  return state.time;
}

export function countInAt(time, playing) {
  if (!playing || time >= CLIP.slotStart) return null;
  if (time < 1.0) return 3;
  if (time < 2.0) return 2;
  return 1;
}

export function slotFraction(time) {
  return Math.min(1, Math.max(0, (time - CLIP.slotStart) / (CLIP.slotEnd - CLIP.slotStart)));
}

export function formatFilmTime(clipTime) {
  const total = Math.max(0, CLIP.filmOffset + clipTime);
  const minutes = Math.floor(total / 60);
  const seconds = (total - minutes * 60).toFixed(1).padStart(4, "0");
  return `${minutes}:${seconds}`;
}

export function wordStates(take, clipTime) {
  const slotDone = clipTime >= CLIP.slotEnd;
  return take.words.map((word, index) => {
    if (word.missing) {
      if (clipTime >= (take.missedAt ?? CLIP.slotEnd) || slotDone) return "missing";
      return "pending";
    }
    if (clipTime < word.start) return "pending";
    if (clipTime < word.end) return "active";
    return take.verdict === "keep" && index === take.words.length - 1 ? "matched" : "spoken";
  });
}

export function captionAt(take, clipTime) {
  for (const cue of take.captions) {
    if (clipTime >= cue.start && clipTime < cue.end) return cue.text;
  }
  return "";
}

export function levelAt(take, clipTime) {
  const index = Math.min(take.peaks.length - 1, Math.max(0, Math.floor(clipTime * 10)));
  return take.peaks[index] ?? 0;
}

export function starFor(state, take) {
  if (state.chosenTake === take.id) return "★";
  if (take.proposed) return "☆";
  return "";
}
