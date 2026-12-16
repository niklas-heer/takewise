// Connects demo.js to the Takewise page: synced video, prerecorded sample takes,
// captions, keyboard shortcuts and privacy-respecting daily totals.
import {
  CLIP,
  LINES,
  TAKES,
  captionAt,
  chooseSelected,
  countInAt,
  createState,
  currentTake,
  formatFilmTime,
  levelAt,
  markTime,
  selectTake,
  slotFraction,
  starFor,
  wordStates,
} from "./demo.js";

// Only these seven fixed actions can be counted, each at most once per page load.
const counted = new Set();
async function count(action) {
  if (
    location.origin !== "https://takewise.nheer.io" ||
    navigator.webdriver ||
    navigator.globalPrivacyControl ||
    navigator.doNotTrack === "1" ||
    counted.has(action)
  )
    return;
  counted.add(action);
  try {
    await fetch("/_events/" + action, {
      method: "POST",
      headers: { "X-Site-Event": "1" },
      credentials: "omit",
      referrerPolicy: "no-referrer",
      redirect: "error",
      keepalive: true,
    });
  } catch {
    // Everything on the page works when counting fails.
  }
}

function countView() {
  if (document.visibilityState !== "visible") return;
  count("view");
  document.removeEventListener("visibilitychange", countView);
}
document.addEventListener("visibilitychange", countView);
countView();

for (const link of document.querySelectorAll("a[data-count]")) {
  link.addEventListener("click", () => count(link.dataset.count));
}

const el = (id) => document.getElementById(id);
const video = el("clip");
const audio = el("voice");
const captionTrack = el("caption-track");
const scrubber = el("scrubber");

let state = createState();
let rafId = null;
let lastFrameMs = null;
let usingSyntheticClock = false;
let seekPendingUntil = 0;

function setStatus(message) {
  el("status").textContent = message;
}

function renderSteps() {
  const stepPlay = document.querySelector('[data-step="play"]');
  const stepCompare = document.querySelector('[data-step="compare"]');
  const stepKeep = document.querySelector('[data-step="keep"]');
  stepPlay.classList.toggle("done", state.played);
  stepCompare.classList.toggle("done", state.compared);
  stepKeep.classList.toggle("done", state.kept);
}

function buildWaveBars(take) {
  // Show the speech window (2.5s to 7.4s -> bins 25..74) so the missing word gap is obvious.
  const slice = take.peaks.slice(25, 74);
  const wrap = document.createElement("span");
  wrap.className = "mini-wave";
  wrap.setAttribute("aria-hidden", "true");
  for (let i = 0; i < slice.length; i++) {
    const bar = document.createElement("span");
    const height = Math.max(8, Math.round(slice[i] * 0.95));
    bar.style.height = `${height}%`;
    bar.dataset.bin = String(i + 25);
    wrap.append(bar);
  }
  return wrap;
}

function renderLines() {
  const list = el("lines-list");
  list.replaceChildren(
    ...LINES.map((line) => {
      const li = document.createElement("li");
      li.className = line.active ? "active" : "";
      const num = document.createElement("span");
      num.className = "line-num";
      num.textContent = String(line.index);
      const name = document.createElement("span");
      name.className = "line-name";
      name.textContent = line.id;
      const badge = document.createElement("span");
      badge.className = "line-badge";
      if (line.active) {
        if (state.chosenTake !== null) {
          badge.classList.add("chosen");
          badge.textContent = `✓ ${state.chosenTake}`;
        } else {
          badge.textContent = `${line.takes}`;
        }
      } else if (line.chosen !== null) {
        badge.classList.add("chosen");
        badge.textContent = `✓ ${line.chosen}`;
      } else {
        badge.textContent = String(line.takes);
      }
      li.append(num, name, badge);
      return li;
    }),
  );
}

function renderTakes() {
  const container = el("takes-list");
  container.replaceChildren(
    ...TAKES.map((take) => {
      const selected = state.selectedTake === take.id;
      const chosen = state.chosenTake === take.id;
      const button = document.createElement("button");
      button.type = "button";
      button.className = `take-row ${selected ? "selected" : ""} ${chosen ? "chosen" : ""}`.trim();
      button.dataset.take = String(take.id);
      button.setAttribute("aria-pressed", String(selected));

      const top = document.createElement("span");
      top.className = "take-top";

      const left = document.createElement("span");
      left.className = "take-main";
      const num = document.createElement("span");
      num.className = "take-num";
      num.textContent = String(take.id);
      const verdict = document.createElement("span");
      verdict.className = `verdict ${take.verdict}`;
      verdict.textContent = take.verdict;
      left.append(num, verdict);

      const star = document.createElement("span");
      star.className = `star ${chosen ? "filled" : ""}`.trim();
      star.textContent = starFor(state, take);
      if (chosen) star.setAttribute("aria-label", "Chosen take");
      else if (take.proposed) star.setAttribute("aria-label", "Suggested take");

      top.append(left, star);

      const reason = document.createElement("span");
      reason.className = "take-reason";
      reason.textContent = take.reason;

      button.append(top, reason, buildWaveBars(take));
      button.addEventListener("click", () => switchTake(take.id, { autoplay: state.playing }));
      return button;
    }),
  );
}

function renderPrompter() {
  const take = currentTake(state);
  const states = wordStates(take, state.time);
  const lineEl = el("prompter-line");
  const nodes = [];
  take.words.forEach((word, index) => {
    const span = document.createElement("span");
    span.className = `word ${states[index]}`;
    span.textContent = word.text;
    span.dataset.word = word.text.replace(/[.,]/g, "").toLowerCase();
    nodes.push(span);
    if (index < take.words.length - 1) nodes.push(document.createTextNode(" "));
  });
  lineEl.replaceChildren(...nodes);

  const badge = el("missing-callout");
  const showMissing = take.verdict === "retake" && (state.time >= take.missedAt || state.discoveredMissing);
  badge.hidden = !showMissing;
}

function renderVerdict() {
  const take = currentTake(state);
  el("verdict-badge").textContent = take.verdict;
  el("verdict-badge").className = `verdict-pill ${take.verdict}`;
  el("verdict-reason").textContent = take.reason;
  el("verdict-summary").textContent = take.summary;
  el("verdict-detail").textContent = take.detail;
}

function renderTransport() {
  const take = currentTake(state);
  const inSlot = state.time >= CLIP.slotStart && state.time <= CLIP.slotEnd;
  const timeEl = el("timecode");
  timeEl.textContent = formatFilmTime(state.time);
  timeEl.classList.toggle("in-slot", inSlot);

  const frac = slotFraction(state.time);
  el("slot-fill").style.width = `${(frac * 100).toFixed(1)}%`;
  scrubber.value = state.time.toFixed(2);

  const level = state.playing ? levelAt(take, state.time) : 0;
  el("meter-fill").style.width = `${level}%`;

  const count = countInAt(state.time, state.playing);
  const countEl = el("count-in");
  if (count !== null) {
    countEl.textContent = String(count);
    countEl.hidden = false;
  } else {
    countEl.hidden = true;
  }

  const pill = el("stage-pill");
  pill.textContent = state.playing
    ? `PLAYING · ${take.label.toUpperCase()}`
    : `SAMPLE · ${take.label.toUpperCase()}`;
  pill.className = `stage-pill ${state.playing ? `playing ${take.verdict}` : ""}`.trim();

  const overlay = el("play-overlay");
  overlay.hidden = state.playing;

  const captionBox = el("captions");
  const cue = captionAt(take, state.time);
  if (state.captionsOn && (state.playing || state.time > 0)) {
    captionBox.textContent = cue || (state.time >= CLIP.duration - 0.1 ? take.summary : "");
    captionBox.hidden = !captionBox.textContent;
  } else {
    captionBox.textContent = "";
    captionBox.hidden = true;
  }

  const playBtn = el("play-btn");
  playBtn.textContent = state.playing ? `Pause ${take.label}` : `Play ${take.label}`;
  playBtn.setAttribute("aria-pressed", String(state.playing));

  const other = TAKES.find((t) => t.id !== take.id);
  el("compare-btn").textContent = `Switch to ${other.label}`;

  const chooseBtn = el("choose-btn");
  if (state.chosenTake === take.id) {
    chooseBtn.textContent = `${take.label} chosen ★`;
    chooseBtn.classList.add("is-chosen");
  } else {
    chooseBtn.textContent = `Choose ${take.label}`;
    chooseBtn.classList.remove("is-chosen");
  }

  const ccBtn = el("cc-btn");
  ccBtn.textContent = state.captionsOn ? "CC on" : "CC off";
  ccBtn.setAttribute("aria-pressed", String(state.captionsOn));

  const muteBtn = el("mute-btn");
  muteBtn.textContent = state.muted ? "Muted" : "Sound on";
  muteBtn.setAttribute("aria-pressed", String(state.muted));

  // Highlight active bin inside the selected take's waveform
  const bin = Math.floor(state.time * 10);
  for (const row of document.querySelectorAll(".take-row")) {
    const isSelected = Number(row.dataset.take) === take.id;
    for (const bar of row.querySelectorAll(".mini-wave span")) {
      bar.classList.toggle("past", isSelected && Number(bar.dataset.bin) <= bin && state.time > 0);
    }
  }
}

function renderExportBar() {
  const seg = el("export-capsule");
  const note = el("export-note");
  if (state.chosenTake === 2) {
    seg.className = "export-seg ready";
    seg.textContent = "capsule · Take 2 ★";
    note.textContent = "export/narration.wav ready: Take 2 placed at 0:25.0 (−16.0 LUFS, true peak −1.5 dBTP).";
  } else if (state.chosenTake === 1) {
    seg.className = "export-seg warn";
    seg.textContent = "capsule · Take 1 ★";
    note.textContent = "Take 1 chosen, though Takewise flagged missing “home”. Takewise flags and never overrides you.";
  } else {
    seg.className = "export-seg pending";
    seg.textContent = "capsule · unchosen";
    note.textContent = "Choose a take to place capsule at 0:25.0 in export/narration.wav.";
  }
}

function renderAll() {
  renderSteps();
  renderLines();
  renderTakes();
  renderPrompter();
  renderVerdict();
  renderTransport();
  renderExportBar();
}

function loadTakeAudio(take) {
  audio.pause();
  const canOgg = audio.canPlayType('audio/ogg; codecs="opus"') !== "";
  const src = canOgg ? take.audio.ogg : take.audio.mp3;
  if (audio.getAttribute("src") !== src) {
    audio.setAttribute("src", src);
    audio.load();
  }
  audio.muted = state.muted;
  if (captionTrack) {
    captionTrack.src = take.vtt;
  }
}

function syncAudioTime(targetTime) {
  if (!Number.isFinite(targetTime)) return;
  try {
    if (Math.abs(audio.currentTime - targetTime) > 0.14) {
      audio.currentTime = Math.min(targetTime, Number.isFinite(audio.duration) ? audio.duration : targetTime);
    }
  } catch {
    // Ignore while media metadata is still loading.
  }
}

function stopLoop() {
  if (rafId !== null) {
    cancelAnimationFrame(rafId);
    rafId = null;
  }
  lastFrameMs = null;
}

function finishPlayback() {
  state.playing = false;
  stopLoop();
  video.pause();
  audio.pause();
  markTime(state, CLIP.duration);
  const take = currentTake(state);
  if (take.verdict === "retake") {
    setStatus("Take 1 ended at “crew.” Takewise flagged missing “home”. Switch to Take 2 to hear the full line.");
  } else if (state.chosenTake === 2) {
    setStatus("Take 2 finished cleanly and is chosen as the keeper.");
  } else {
    setStatus("Take 2 matched all 12 words inside the slot. Press Enter or click Choose Take 2 to keep it.");
  }
  renderAll();
}

function tick(nowMs) {
  if (!state.playing) return;
  if (lastFrameMs === null) lastFrameMs = nowMs;
  const dt = Math.min(0.1, Math.max(0, (nowMs - lastFrameMs) / 1000));
  lastFrameMs = nowMs;

  const settlingSeek = performance.now() < seekPendingUntil;
  if (
    !usingSyntheticClock &&
    !settlingSeek &&
    video.readyState >= 2 &&
    !video.paused &&
    !video.seeking &&
    Number.isFinite(video.currentTime)
  ) {
    markTime(state, video.currentTime);
    if (!state.muted && audio.paused && state.time < CLIP.duration - 0.4) {
      syncAudioTime(state.time);
      audio.play().catch(() => {});
    }
  } else {
    markTime(state, state.time + dt);
    if (!settlingSeek && video.readyState >= 2 && Math.abs(video.currentTime - state.time) > 0.25) {
      try {
        video.currentTime = state.time;
      } catch {}
    }
  }

  renderPrompter();
  renderTransport();
  renderSteps();

  if (state.time >= CLIP.duration - 0.04) {
    finishPlayback();
    return;
  }
  rafId = requestAnimationFrame(tick);
}

async function startPlayback() {
  const take = currentTake(state);
  if (state.time >= CLIP.duration - 0.1) {
    state.time = 0;
  }
  loadTakeAudio(take);
  state.playing = true;
  state.played = true;
  count("play");
  setStatus(
    take.verdict === "retake"
      ? "Playing Take 1 with synced script highlighting. Listen for the end of the line."
      : "Playing Take 2. Notice “home.” lands cleanly inside the slot.",
  );
  renderAll();

  usingSyntheticClock = false;
  try {
    if (video.readyState >= 1) video.currentTime = state.time;
    await video.play();
  } catch {
    usingSyntheticClock = true;
  }

  if (!state.muted) {
    syncAudioTime(state.time);
    audio.play().catch(() => {
      // Browsers without an audio device or autoplay permission still run visual sync cleanly.
    });
  }

  stopLoop();
  rafId = requestAnimationFrame(tick);
}

function pausePlayback() {
  state.playing = false;
  stopLoop();
  video.pause();
  audio.pause();
  const take = currentTake(state);
  setStatus(`Paused ${take.label} at ${formatFilmTime(state.time)}.`);
  renderTransport();
}

function togglePlay() {
  if (state.playing) pausePlayback();
  else startPlayback();
}

function switchTake(id, { autoplay = false } = {}) {
  const result = selectTake(state, id);
  if (!result.changed) {
    if (autoplay && !state.playing) startPlayback();
    return;
  }
  const wasPlaying = state.playing || autoplay;
  pausePlayback();
  const take = currentTake(state);
  loadTakeAudio(take);
  try {
    if (video.readyState >= 1) video.currentTime = 0;
  } catch {}
  if (result.event) count(result.event);
  setStatus(
    take.verdict === "keep"
      ? "Switched to Take 2 (keep). Play to hear all 12 words, or press Enter to pick it as the keeper."
      : "Switched to Take 1 (retake · missing “home”). Play to hear where the line stops.",
  );
  renderAll();
  if (wasPlaying) startPlayback();
}

function pickKeeper() {
  const { take, isKeeper, event } = chooseSelected(state);
  if (event) count(event);
  if (isKeeper) {
    setStatus("Take 2 chosen (★). Takewise marks capsule done and places Take 2 at 0:25.0 on export.");
  } else {
    setStatus("Take 1 chosen (★), though Takewise flagged missing “home”. Switch to Take 2 to pick the complete take.");
  }
  renderAll();
}

function toggleCaptions() {
  state.captionsOn = !state.captionsOn;
  setStatus(state.captionsOn ? "Captions turned on." : "Captions turned off.");
  renderTransport();
}

function toggleMute() {
  state.muted = !state.muted;
  audio.muted = state.muted;
  if (!state.muted && state.playing) {
    syncAudioTime(state.time);
    audio.play().catch(() => {});
  } else if (state.muted) {
    audio.pause();
  }
  setStatus(state.muted ? "Sample audio muted. Script sync continues." : "Sample audio unmuted.");
  renderTransport();
}

function resetDemo() {
  pausePlayback();
  state = createState();
  loadTakeAudio(currentTake(state));
  try {
    if (video.readyState >= 1) video.currentTime = 0;
  } catch {}
  setStatus("Demo reset. Press Play or Space to hear Take 1 against the ISS clip.");
  renderAll();
}

// --- Event wiring ---

el("play-btn").addEventListener("click", togglePlay);
el("play-overlay").addEventListener("click", togglePlay);
el("compare-btn").addEventListener("click", () => {
  const nextId = state.selectedTake === 1 ? 2 : 1;
  switchTake(nextId, { autoplay: false });
});
el("choose-btn").addEventListener("click", pickKeeper);
el("cc-btn").addEventListener("click", toggleCaptions);
el("mute-btn").addEventListener("click", toggleMute);
el("reset-btn").addEventListener("click", resetDemo);

el("step-play-btn").addEventListener("click", () => {
  if (state.selectedTake !== 1) switchTake(1, { autoplay: true });
  else if (!state.playing) startPlayback();
});
el("step-compare-btn").addEventListener("click", () => {
  switchTake(2, { autoplay: true });
});
el("step-keep-btn").addEventListener("click", () => {
  if (state.selectedTake !== 2) switchTake(2, { autoplay: false });
  pickKeeper();
});

scrubber.addEventListener("input", () => {
  const value = Number(scrubber.value);
  seekPendingUntil = performance.now() + 350;
  markTime(state, value);
  try {
    if (video.readyState >= 1) video.currentTime = state.time;
  } catch {}
  syncAudioTime(state.time);
  renderPrompter();
  renderTransport();
});

video.addEventListener("seeked", () => {
  seekPendingUntil = 0;
});

video.addEventListener("ended", () => {
  if (state.playing) finishPlayback();
});

// Keyboard shortcuts scoped cleanly when focus is inside the demo studio.
const studio = el("studio");
studio.addEventListener("keydown", (event) => {
  if (event.metaKey || event.ctrlKey || event.altKey) return;
  const target = event.target;
  const onControl = target instanceof HTMLButtonElement || target instanceof HTMLInputElement;

  if (event.key === " " && !onControl) {
    event.preventDefault();
    togglePlay();
  } else if (event.key === "p" || event.key === "P") {
    event.preventDefault();
    togglePlay();
  } else if (event.key === "ArrowRight" || event.key === "2") {
    if (target === scrubber && event.key === "ArrowRight") return;
    event.preventDefault();
    switchTake(2, { autoplay: false });
  } else if (event.key === "ArrowLeft" || event.key === "1") {
    if (target === scrubber && event.key === "ArrowLeft") return;
    event.preventDefault();
    switchTake(1, { autoplay: false });
  } else if (event.key === "Enter" && !onControl) {
    event.preventDefault();
    pickKeeper();
  } else if (event.key === "c" || event.key === "C") {
    event.preventDefault();
    toggleCaptions();
  } else if (event.key === "m" || event.key === "M") {
    event.preventDefault();
    toggleMute();
  }
});

// Copy buttons for install commands (with selection fallback when clipboard is blocked).
const copiedStatus = el("copied");
for (const button of document.querySelectorAll("[data-copy]")) {
  button.addEventListener("click", async () => {
    const pre = button.previousElementSibling;
    const text = pre?.textContent?.trim() ?? "";
    const kind = button.dataset.count;
    try {
      await navigator.clipboard.writeText(text);
      button.textContent = "Copied";
      copiedStatus.textContent = `Copied: ${text}`;
      if (kind) count(kind);
      setTimeout(() => {
        button.textContent = "Copy";
      }, 1800);
    } catch {
      const range = document.createRange();
      range.selectNodeContents(pre);
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      copiedStatus.textContent = "Command selected. Copy with Command+C.";
    }
  });
}

// Initial render
loadTakeAudio(currentTake(state));
renderAll();
