// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_music.ts - P-WORLDS.KG7 (ADR-0713): music in the Knowledge World. A world dialog (the frame
// dialog's look, kgw_frames.ts) with two tabs: Compose (ElevenLabs Music through bridge.kgwMusic: a description, a
// length, instrumental or not; the song joins the playlist and plays) and Playlist (the playlist in order, every other
// song the world keeps, Add music files and Add a folder through bridge.kgwAssetUpload, reorder, take off, shuffle,
// repeat). The player is one <audio> element owned by this module, so the music keeps playing when the dialog closes;
// stop() silences it when the world closes. The playlist (asset ids), volume, shuffle and repeat persist as one
// preference, lucid.kgw.music.v1, through uiPrefs (engine-kept once the key is listed in ui_pref_keys.ts, else the
// localStorage mirror alone).
//
// Composing and uploading belong to the module, not the dialog: closing the dialog does not cancel them, a song that
// lands while it is closed still joins the playlist, and reopening shows the work still running. A song composed after
// stop() is kept but not played.

import type { KgwAsset } from "../kgw_assets.ts";
import { pickFiles } from "./attach_ui.ts";
import { bridge } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { tipValue } from "./tip_text.ts";
import { uiPrefs } from "./ui_prefs.ts";

export type KgwMusicTab = "compose" | "playlist";
export type KgwMusicRepeat = "off" | "all" | "one";

export interface KgwMusicPrefs { ids: string[]; volume: number; shuffle: boolean; repeat: KgwMusicRepeat }

export interface KgwMusicDeps {
  stage: HTMLElement;
  /** The dialog closed (the music may still be playing). */
  onClose(): void;
  /** Optional: the track or play state changed (for a now-playing pill). */
  onNowPlaying?(np: { name: string; playing: boolean } | null): void;
}

export interface KgwMusicProbe {
  open: boolean;
  playing: boolean;
  track: string | null;
  queue: number;
  busy: boolean;
  error: string | null;
  tab: KgwMusicTab | null;
}

export interface KgwMusic {
  open(): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: closes the dialog (true), else false. The music keeps playing. */
  escape(): boolean;
  probe(): KgwMusicProbe;
  /** Silence the player (the world closed). The playlist stays. */
  stop(): void;
  nowPlaying(): { name: string; playing: boolean } | null;
}

export const MUSIC_PREFS_KEY = "lucid.kgw.music.v1";
const AUDIO_ID = /^[a-f0-9]{24}\.(mp3|wav|ogg|flac|m4a)$/;
const AUDIO_EXT = /\.(mp3|wav|ogg|oga|opus|flac|m4a)$/i;
/** desktop/kgw_assets.ts KGW_ASSET_LIMITS.audioBytes: refused here before the upload. */
const AUDIO_MAX = 60 * 1024 * 1024;
const PLAYLIST_MAX = 500;
const LENGTHS: readonly { s: number; label: string }[] = [{ s: 30, label: "30 seconds" }, { s: 60, label: "1 minute" }, { s: 120, label: "2 minutes" }];
const IDEAS: readonly string[] = [
  "Campfire guitar under the stars",
  "Steel drums at sunset",
  "Banjo and crickets on the porch",
  "Soft piano on a rainy night",
  "Ukulele and ocean waves",
  "Cozy lo-fi beats by the fire",
];
const NO_ANSWER = "Could not reach the engine. Try again.";

const tipAttr = (title: string, desc?: string): string => esc(tipValue(title, desc));

// Glyphs icons.ts does not have, drawn like icon(): 24 x 24, stroked.
const P = (d: string): string => `<path d='${d}'/>`;
const GLYPHS: Readonly<Record<string, string>> = {
  music: P("M9 17.5V6.5l10-2v11") + "<circle cx='7' cy='17.5' r='2'/><circle cx='17' cy='15.5' r='2'/>",
  pause: P("M8.5 6v12") + P("M15.5 6v12"),
  next: P("M6.5 6.5v11l8-5.5z") + P("M17.5 6v12"),
  prev: P("M17.5 6.5v11l-8-5.5z") + P("M6.5 6v12"),
  shuffle: P("M4 7.5h3.2c1.7 0 2.8.8 3.7 2.2l2.2 4.6c.9 1.4 2 2.2 3.7 2.2H20") + P("M4 16.5h3.2c1.2 0 2.1-.4 2.8-1.1") + P("M14 8.6c.7-.7 1.6-1.1 2.8-1.1H20") + P("M17.5 5l2.5 2.5-2.5 2.5") + P("M17.5 14l2.5 2.5-2.5 2.5"),
  repeat: P("M5 11V9.5A2.5 2.5 0 0 1 7.5 7H18") + P("M15.5 4.5 18 7l-2.5 2.5") + P("M19 13v1.5a2.5 2.5 0 0 1-2.5 2.5H6") + P("M8.5 19.5 6 17l2.5-2.5"),
  up: P("M7 14l5-5 5 5"),
  down: P("M7 10l5 5 5-5"),
};
function glyph(name: string, size: number): string {
  return `<svg class="ic" viewBox="0 0 24 24" width="${size}" height="${size}" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${GLYPHS[name] ?? ""}</svg>`;
}

/** PURE: the stored music preferences, tolerant of anything (junk reads as the defaults). */
export function parseMusicPrefs(raw: string | null): KgwMusicPrefs {
  const def: KgwMusicPrefs = { ids: [], volume: 0.6, shuffle: false, repeat: "all" };
  if (!raw) return def;
  let v: unknown;
  try { v = JSON.parse(raw); } catch { return def; }
  if (!v || typeof v !== "object" || Array.isArray(v)) return def;
  const o = v as Record<string, unknown>;
  const ids: string[] = [];
  if (Array.isArray(o.ids)) for (const id of o.ids) if (typeof id === "string" && AUDIO_ID.test(id) && !ids.includes(id) && ids.length < PLAYLIST_MAX) ids.push(id);
  const vol = typeof o.volume === "number" && Number.isFinite(o.volume) ? Math.min(1, Math.max(0, o.volume)) : def.volume;
  const repeat = o.repeat === "off" || o.repeat === "all" || o.repeat === "one" ? o.repeat : def.repeat;
  return { ids, volume: vol, shuffle: o.shuffle === true, repeat };
}

/** A song's name without its extension. */
function trackName(a: KgwAsset | undefined): string {
  return a ? a.name.replace(/\.[a-z0-9]{2,4}$/i, "") || "Untitled song" : "Song";
}

function clock(sec: number): string {
  if (!Number.isFinite(sec) || sec < 0) return "0:00";
  const s = Math.floor(sec);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export function createMusic(d: KgwMusicDeps): KgwMusic {
  const prefs = parseMusicPrefs(uiPrefs.getItem(MUSIC_PREFS_KEY));
  const library = new Map<string, KgwAsset>();
  let loaded = false;
  const draft = { prompt: "", seconds: 60, instrumental: true };
  let composing = false;
  let uploading: { done: number; total: number } | null = null;
  let error = "";
  let note = "";
  /** Bumped by stop(): a song composed after it is kept but not played. */
  let epoch = 0;

  // ── the player ──
  const audio = new Audio();
  audio.preload = "auto";
  audio.volume = prefs.volume;
  let cur: string | null = null;
  let bag: string[] = prefs.shuffle ? [...prefs.ids] : []; // shuffle: the songs not yet played this round
  const played: string[] = []; // the songs played before this one, for Previous under shuffle
  let errStreak = 0;

  const save = (): void => { uiPrefs.setItem(MUSIC_PREFS_KEY, JSON.stringify(prefs)); };
  const playing = (): boolean => cur !== null && !audio.paused && !audio.ended;
  const nowPlaying = (): { name: string; playing: boolean } | null => (cur ? { name: trackName(library.get(cur)), playing: playing() } : null);

  function changed(): void {
    d.onNowPlaying?.(nowPlaying());
    if (dlg) { paintPlayer(dlg); paintList(dlg); }
  }

  function playId(id: string): void {
    if (!prefs.ids.includes(id)) return;
    if (cur && cur !== id) { played.push(cur); if (played.length > 50) played.shift(); }
    cur = id;
    bag = bag.filter((x) => x !== id);
    audio.loop = prefs.repeat === "one";
    audio.src = bridge.kgwAssetUrl(id);
    audio.volume = prefs.volume;
    void audio.play().catch(() => { /* autoplay refused or the source failed (the error event reports it) */ changed(); });
    changed();
  }

  /** The next song (dir 1) or the previous (dir -1); `auto` when a song ended by itself. Null: stop there. */
  function pick(dir: 1 | -1, auto: boolean): string | null {
    const ids = prefs.ids;
    if (!ids.length) return null;
    const at = cur ? ids.indexOf(cur) : -1;
    if (prefs.shuffle && ids.length > 1) {
      if (dir < 0) {
        while (played.length) { const h = played.pop(); if (h && ids.includes(h)) return h; }
        return cur;
      }
      bag = bag.filter((x) => ids.includes(x) && x !== cur);
      if (!bag.length) {
        if (auto && prefs.repeat === "off") return null;
        bag = ids.filter((x) => x !== cur);
      }
      return bag[Math.floor(Math.random() * bag.length)] ?? null;
    }
    let j = at + dir;
    if (j >= ids.length) { if (auto && prefs.repeat === "off") return null; j = 0; }
    if (j < 0) j = ids.length - 1;
    return ids[j] ?? null;
  }

  function step(dir: 1 | -1, auto: boolean): void {
    if (dir < 0 && !auto && cur && audio.currentTime > 3) { audio.currentTime = 0; return; } // Previous restarts a song under way
    const id = pick(dir, auto);
    if (id) {
      if (dir < 0 && prefs.shuffle && cur && id !== cur) { cur = null; } // going back: do not push the song we leave
      playId(id);
    } else changed();
  }

  function toggle(): void {
    if (!cur || !prefs.ids.includes(cur)) {
      const first = prefs.shuffle ? prefs.ids[Math.floor(Math.random() * prefs.ids.length)] : prefs.ids[0];
      if (first) playId(first);
      return;
    }
    if (audio.paused || audio.ended) void audio.play().catch(() => changed());
    else audio.pause();
  }

  function stopPlayback(): void {
    audio.pause();
    cur = null;
    audio.removeAttribute("src");
    audio.load();
    changed();
  }

  audio.addEventListener("play", changed);
  audio.addEventListener("pause", changed);
  audio.addEventListener("playing", () => { errStreak = 0; if (error === "That song could not be played.") setError(""); });
  audio.addEventListener("ended", () => step(1, true));
  audio.addEventListener("error", () => {
    if (!cur || !audio.getAttribute("src")) return;
    setError("That song could not be played.");
    errStreak++;
    if (errStreak < prefs.ids.length) step(1, true);
    else { cur = null; changed(); }
  });
  audio.addEventListener("timeupdate", () => { if (dlg) paintTime(dlg); });
  audio.addEventListener("loadedmetadata", () => { if (dlg) paintTime(dlg); });

  // ── the library and the playlist ──
  async function loadLibrary(): Promise<void> {
    let list: KgwAsset[];
    try { list = await bridge.kgwAssets("audio"); } catch { list = []; }
    library.clear();
    for (const a of list) if (a.kind === "audio") library.set(a.id, a);
    loaded = true;
    if (library.size) { // an id the store no longer has is gone for good (an empty answer may be an engine that did not answer)
      const kept = prefs.ids.filter((id) => library.has(id));
      if (kept.length !== prefs.ids.length) { prefs.ids = kept; save(); }
    }
    if (dlg) { paintList(dlg); paintCount(dlg); }
    d.onNowPlaying?.(nowPlaying());
  }

  function setIds(ids: string[]): void {
    prefs.ids = ids.slice(0, PLAYLIST_MAX);
    save();
    if (cur && !prefs.ids.includes(cur)) stopPlayback();
    if (dlg) { paintList(dlg); paintCount(dlg); }
  }

  function addToPlaylist(a: KgwAsset): boolean {
    library.set(a.id, a);
    if (prefs.ids.includes(a.id) || prefs.ids.length >= PLAYLIST_MAX) return false;
    prefs.ids.push(a.id);
    if (prefs.shuffle) bag.push(a.id);
    return true;
  }

  function move(from: number, to: number): void {
    const ids = [...prefs.ids];
    if (from < 0 || from >= ids.length || to < 0 || to >= ids.length || from === to) return;
    const [it] = ids.splice(from, 1);
    if (it === undefined) return;
    ids.splice(to, 0, it);
    setIds(ids);
  }

  // ── composing and uploading ──
  async function compose(): Promise<void> {
    if (composing) return;
    const prompt = draft.prompt.trim();
    if (!prompt) { setError("Describe the music first."); return; }
    composing = true;
    setError("");
    setNote("");
    paintBusy();
    const my = epoch;
    const res = await bridge.kgwMusic({ prompt, seconds: draft.seconds, instrumental: draft.instrumental })
      .catch(() => ({ ok: false as const, error: NO_ANSWER }));
    composing = false;
    if (res.ok) {
      addToPlaylist(res.data);
      save();
      setNote(`"${trackName(res.data)}" is in your playlist.`);
      if (my === epoch) playId(res.data.id);
      if (dlg) { paintList(dlg); paintCount(dlg); }
    } else setError(res.error);
    paintBusy();
  }

  async function addFiles(folder: boolean): Promise<void> {
    if (uploading) return;
    setError("");
    setNote("");
    const files = await pickFiles(folder ? { folder: true } : {});
    if (!files.length || uploading) return;
    const music = files.filter((f) => f.type.startsWith("audio/") || AUDIO_EXT.test(f.name)).sort((a, b) => (a.webkitRelativePath || a.name).localeCompare(b.webkitRelativePath || b.name, undefined, { numeric: true }));
    const other = files.length - music.length;
    if (!music.length) {
      setError(folder ? "That folder has no music files (MP3, WAV, OGG, FLAC or M4A)." : "Those are not music files. Pick MP3, WAV, OGG, FLAC or M4A.");
      return;
    }
    const progress = { done: 0, total: music.length };
    uploading = progress;
    paintBusy();
    let added = 0, tooBig = 0, firstErr = "";
    const startWith = cur === null;
    let first: string | null = null;
    for (const f of music) {
      if (f.size > AUDIO_MAX) tooBig++;
      else {
        const res = await bridge.kgwAssetUpload(f, "audio", f.name).catch(() => ({ ok: false as const, error: NO_ANSWER }));
        if (res.ok) { if (addToPlaylist(res.data)) { added++; first ??= res.data.id; } } else if (!firstErr) firstErr = res.error;
      }
      progress.done++;
      paintBusy();
    }
    uploading = null;
    save();
    const bits = [added ? `Added ${added} ${added === 1 ? "song" : "songs"} to the playlist.` : "No new songs were added."];
    if (tooBig) bits.push(`${tooBig} ${tooBig === 1 ? "file is" : "files are"} over 60 MB.`);
    if (other) bits.push(`${other} ${other === 1 ? "file was" : "files were"} not music.`);
    setNote(bits.join(" "));
    if (firstErr) setError(firstErr);
    if (dlg) { paintList(dlg); paintCount(dlg); }
    paintBusy();
    if (startWith && first && cur === null) playId(first);
  }

  // ── the dialog ──
  interface Dialog { panel: HTMLElement; tab: KgwMusicTab; returnTo: HTMLElement | null; seeking: boolean }
  let dlg: Dialog | null = null;
  let dragFrom: number | null = null;
  const q = <T extends HTMLElement = HTMLElement>(g: Dialog, sel: string): T => g.panel.querySelector<T>(sel)!;

  function setError(text: string): void {
    error = text;
    if (!dlg) return;
    const p = q(dlg, "[data-music-err]");
    p.textContent = text;
    p.hidden = !text;
  }

  function setNote(text: string): void {
    note = text;
    if (!dlg) return;
    const p = q(dlg, "[data-music-note]");
    p.textContent = text;
    p.hidden = !text;
  }

  const TAB_LABEL: Record<KgwMusicTab, string> = { compose: "Compose", playlist: "Playlist" };

  function paintTabs(g: Dialog): void {
    q(g, "[data-music-tabs]").innerHTML = (["playlist", "compose"] as const).map((t) =>
      `<button type="button" class="kgw-frame-tab" role="tab" data-music-tab="${t}" aria-selected="${g.tab === t}"><span>${esc(TAB_LABEL[t])}</span></button>`).join("");
    for (const pane of g.panel.querySelectorAll<HTMLElement>("[data-pane]")) pane.hidden = pane.dataset.pane !== g.tab;
  }

  function paintCount(g: Dialog): void {
    const n = prefs.ids.length;
    q(g, "[data-music-count]").textContent = n ? `${n} ${n === 1 ? "song" : "songs"} in the playlist` : "";
  }

  /** The compose pane's and the add buttons' locks, the spinners and the progress line. */
  function paintBusy(): void {
    const g = dlg;
    if (!g) return;
    for (const el of g.panel.querySelectorAll<HTMLButtonElement | HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>("[data-pane=compose] button, [data-pane=compose] input, [data-pane=compose] select, [data-pane=compose] textarea")) el.disabled = composing;
    q(g, "[data-music-busy]").hidden = !composing;
    for (const el of g.panel.querySelectorAll<HTMLButtonElement>("[data-music-files], [data-music-folder]")) el.disabled = uploading !== null;
    const up = q(g, "[data-music-up]");
    up.hidden = !uploading;
    if (uploading) q(g, "[data-music-up-text]").textContent = `Adding ${Math.min(uploading.total, uploading.done + 1)} of ${uploading.total}`;
  }

  function paintList(g: Dialog): void {
    const ids = prefs.ids;
    const on = playing();
    q(g, "[data-music-list]").innerHTML = ids.length
      ? `<ol class="kgw-music-list">${ids.map((id, i) => {
          const name = trackName(library.get(id));
          const isCur = id === cur;
          const mark = isCur && on ? `<span class="kgw-music-eq" aria-hidden="true"><i></i><i></i><i></i></span>` : `<span class="kgw-music-n">${i + 1}</span>`;
          return `<li class="kgw-music-row${isCur ? " on" : ""}" draggable="true" data-music-pos="${i}">
            <button type="button" class="kgw-music-pick" data-music-play="${i}" aria-label="${esc(`Play ${name}`)}" title="${esc(name)}"${isCur ? ` aria-current="true"` : ""}>${mark}<span class="kgw-music-name">${esc(name)}</span></button>
            <span class="kgw-music-acts">
              <button type="button" class="viz-panel-btn" data-music-upd="${i}" aria-label="Play earlier"${i === 0 ? " disabled" : ""}>${glyph("up", 11)}</button>
              <button type="button" class="viz-panel-btn" data-music-dn="${i}" aria-label="Play later"${i === ids.length - 1 ? " disabled" : ""}>${glyph("down", 11)}</button>
              <button type="button" class="viz-panel-btn" data-music-drop="${i}" aria-label="Take it off the playlist" data-tip="${tipAttr("Take it off the playlist", "The song stays in your songs below.")}">${icon("close", 10)}</button>
            </span></li>`;
        }).join("")}</ol>`
      : `<p class="kgw-frame-hint">The playlist is empty. Compose a song, add music files or a folder, or add songs from the list below.</p>`;
    const rest = [...library.values()].filter((a) => !ids.includes(a.id));
    q(g, "[data-music-more-h]").hidden = !rest.length;
    q(g, "[data-music-more]").innerHTML = !loaded
      ? `<p class="kgw-frame-hint">Loading your songs.</p>`
      : rest.length
        ? `<ul class="kgw-music-list">${rest.map((a) => {
            const name = trackName(a);
            return `<li class="kgw-music-row off">
              <span class="kgw-music-name" title="${esc(name)}">${esc(name)}</span>
              <span class="kgw-music-acts"><button type="button" class="viz-panel-btn" data-music-add="${esc(a.id)}" aria-label="${esc(`Add ${name} to the playlist`)}" data-tip="${tipAttr("Add to the playlist")}">${icon("plus", 11)}</button></span>
            </li>`;
          }).join("")}</ul>`
        : "";
  }

  function paintPlayer(g: Dialog): void {
    const on = playing();
    const pp = q<HTMLButtonElement>(g, "[data-music-pp]");
    pp.innerHTML = on ? glyph("pause", 16) : icon("play", 16);
    pp.setAttribute("aria-label", on ? "Pause" : "Play");
    pp.dataset.tip = tipValue(on ? "Pause" : "Play");
    pp.disabled = !prefs.ids.length;
    for (const sel of ["[data-music-prev]", "[data-music-next]"]) q<HTMLButtonElement>(g, sel).disabled = !prefs.ids.length;
    const name = cur ? trackName(library.get(cur)) : prefs.ids.length ? "Nothing playing" : "No songs yet";
    const t = q(g, "[data-music-track]");
    t.textContent = name;
    t.title = name;
    const sh = q<HTMLButtonElement>(g, "[data-music-shuffle]");
    sh.setAttribute("aria-pressed", String(prefs.shuffle));
    sh.dataset.tip = tipValue(prefs.shuffle ? "Shuffle is on" : "Shuffle is off");
    const rp = q<HTMLButtonElement>(g, "[data-music-repeat]");
    const rpLabel = prefs.repeat === "one" ? "Repeat this song" : prefs.repeat === "all" ? "Repeat the playlist" : "Repeat is off";
    rp.setAttribute("aria-pressed", String(prefs.repeat !== "off"));
    rp.setAttribute("aria-label", rpLabel);
    rp.dataset.tip = tipValue(rpLabel, "Click to switch: the playlist, this song, off.");
    q(g, "[data-music-one]").hidden = prefs.repeat !== "one";
    paintTime(g);
  }

  function paintTime(g: Dialog): void {
    const dur = cur && Number.isFinite(audio.duration) ? audio.duration : 0;
    const at = cur ? audio.currentTime : 0;
    q(g, "[data-music-time]").textContent = cur ? `${clock(at)} / ${clock(dur)}` : "";
    const seek = q<HTMLInputElement>(g, "[data-music-seek]");
    seek.disabled = !dur;
    if (!g.seeking) seek.value = String(dur ? Math.round((at / dur) * 1000) : 0);
  }

  function open(): void {
    if (dlg) { dlg.panel.focus({ preventScroll: true }); return; }
    const panel = document.createElement("section");
    panel.className = "kgw-frame kgw-music";
    panel.tabIndex = -1;
    panel.setAttribute("role", "dialog");
    panel.setAttribute("aria-modal", "true");
    panel.setAttribute("aria-label", "Music");
    panel.innerHTML = `
      <header class="kgw-frame-h">
        <span class="kgw-music-glyph" aria-hidden="true">${glyph("music", 16)}</span>
        <b class="kgw-frame-title" title="Music">Music</b>
        <span class="kgw-frame-ratio" data-music-count></span>
        <button type="button" class="viz-panel-btn" data-music-close aria-label="Close" data-tip="${tipAttr("Close (Esc)", "The music keeps playing.")}">${icon("close", 12)}</button>
      </header>
      <nav class="kgw-frame-tabs" role="tablist" aria-label="Music" data-music-tabs></nav>
      <div class="kgw-frame-body">
        <div class="kgw-frame-pane kgw-music-pane" data-pane="playlist" role="tabpanel" hidden>
          <div class="kgw-frame-row">
            <button type="button" class="btn-mini" data-music-files data-tip="${tipAttr("Add music files", "MP3, WAV, OGG, FLAC or M4A, up to 60 MB each.")}">${icon("plus", 12)}<span>Add music files</span></button>
            <button type="button" class="btn-mini" data-music-folder data-tip="${tipAttr("Add a folder", "Every music file in a folder and the folders inside it.")}">${icon("folder", 12)}<span>Add a folder</span></button>
            <span class="kgw-music-up" data-music-up hidden><span class="kgw-frame-spin" aria-hidden="true"></span><span class="kgw-music-up-text" data-music-up-text></span></span>
          </div>
          <b class="kgw-frame-sub">Playlist</b>
          <div data-music-list></div>
          <b class="kgw-frame-sub" data-music-more-h hidden>Your other songs</b>
          <div data-music-more></div>
        </div>
        <div class="kgw-frame-pane kgw-music-pane" data-pane="compose" role="tabpanel" hidden>
          <label class="kgw-music-field"><span>Describe the music</span><textarea class="kgw-frame-in kgw-music-prompt" data-music-prompt rows="4" maxlength="600" placeholder="campfire guitar under the stars"></textarea></label>
          <div class="kgw-music-ideas" role="group" aria-label="Ideas">${IDEAS.map((t) => `<button type="button" class="kgw-music-idea" data-music-idea="${esc(t)}" title="${esc(t)}"><span>${esc(t)}</span></button>`).join("")}</div>
          <div class="kgw-frame-row">
            <label class="kgw-frame-field kgw-music-len"><span>Length</span><select class="kgw-frame-in" data-music-len>${LENGTHS.map((l) => `<option value="${l.s}"${l.s === draft.seconds ? " selected" : ""}>${esc(l.label)}</option>`).join("")}</select></label>
            <label class="kgw-music-check"><input type="checkbox" data-music-inst${draft.instrumental ? " checked" : ""}><span>Instrumental</span></label>
          </div>
          <div class="kgw-frame-row">
            <button type="button" class="btn-mini ok primary" data-music-compose>${icon("sparkle", 12)}<span>Compose</span></button>
          </div>
          <div class="kgw-music-busy" data-music-busy hidden>
            <span class="kgw-frame-spin" aria-hidden="true"></span>
            <p class="kgw-frame-hint">Composing, this takes about a minute. You can close this window: the song joins your playlist when it is ready.</p>
          </div>
          <p class="kgw-frame-hint">ElevenLabs composes the music from your description with your ElevenLabs key. Every song you make joins the playlist.</p>
        </div>
      </div>
      <p class="kgw-frame-note" data-music-note role="status" hidden></p>
      <p class="kgw-frame-note kgw-music-err" data-music-err role="alert" hidden></p>
      <footer class="kgw-frame-f kgw-music-player">
        <span class="kgw-music-ctl">
          <button type="button" class="viz-panel-btn" data-music-prev aria-label="Previous" data-tip="${tipAttr("Previous")}">${glyph("prev", 14)}</button>
          <button type="button" class="kgw-music-pp" data-music-pp aria-label="Play">${icon("play", 16)}</button>
          <button type="button" class="viz-panel-btn" data-music-next aria-label="Next" data-tip="${tipAttr("Next")}">${glyph("next", 14)}</button>
        </span>
        <span class="kgw-music-now">
          <span class="kgw-music-line"><b class="kgw-music-track" data-music-track></b><span class="kgw-music-time" data-music-time></span></span>
          <input type="range" class="kgw-music-seek" data-music-seek min="0" max="1000" step="1" value="0" aria-label="Position in the song">
        </span>
        <span class="kgw-music-ctl">
          <button type="button" class="viz-panel-btn kgw-music-tog" data-music-shuffle aria-label="Shuffle">${glyph("shuffle", 14)}</button>
          <button type="button" class="viz-panel-btn kgw-music-tog" data-music-repeat aria-label="Repeat">${glyph("repeat", 14)}<b class="kgw-music-one" data-music-one hidden>1</b></button>
          <label class="kgw-music-vol" data-tip="${tipAttr("Volume")}">${icon("volume", 14)}<input type="range" min="0" max="100" step="1" value="${Math.round(prefs.volume * 100)}" data-music-vol aria-label="Volume"></label>
        </span>
      </footer>`;
    d.stage.appendChild(panel);
    const g: Dialog = {
      panel,
      tab: composing || !prefs.ids.length ? "compose" : "playlist",
      returnTo: document.activeElement instanceof HTMLElement ? document.activeElement : null,
      seeking: false,
    };
    dlg = g;
    q<HTMLTextAreaElement>(g, "[data-music-prompt]").value = draft.prompt;
    wire(g);
    paintTabs(g);
    paintCount(g);
    paintList(g);
    paintPlayer(g);
    paintBusy();
    setError(error);
    setNote(note);
    panel.focus({ preventScroll: true });
    void loadLibrary();
  }

  function wire(g: Dialog): void {
    const { panel } = g;
    panel.addEventListener("click", (e) => {
      const t = e.target instanceof Element ? e.target : null;
      if (!t || dlg !== g) return;
      if (t.closest("[data-music-close]")) { close(); return; }
      const tab = t.closest<HTMLElement>("[data-music-tab]")?.dataset.musicTab;
      if (tab === "compose" || tab === "playlist") {
        if (g.tab !== tab) { g.tab = tab; setNote(""); paintTabs(g); }
        return;
      }
      const idea = t.closest<HTMLElement>("[data-music-idea]")?.dataset.musicIdea;
      if (idea !== undefined && !composing) {
        const ta = q<HTMLTextAreaElement>(g, "[data-music-prompt]");
        ta.value = idea;
        draft.prompt = idea;
        ta.focus();
        return;
      }
      if (t.closest("[data-music-compose]")) { void compose(); return; }
      if (t.closest("[data-music-files]")) { void addFiles(false); return; }
      if (t.closest("[data-music-folder]")) { void addFiles(true); return; }
      if (t.closest("[data-music-pp]")) { toggle(); return; }
      if (t.closest("[data-music-prev]")) { step(-1, false); return; }
      if (t.closest("[data-music-next]")) { step(1, false); return; }
      if (t.closest("[data-music-shuffle]")) {
        prefs.shuffle = !prefs.shuffle;
        bag = prefs.shuffle ? prefs.ids.filter((x) => x !== cur) : [];
        save();
        paintPlayer(g);
        return;
      }
      if (t.closest("[data-music-repeat]")) {
        prefs.repeat = prefs.repeat === "all" ? "one" : prefs.repeat === "one" ? "off" : "all";
        audio.loop = prefs.repeat === "one";
        save();
        paintPlayer(g);
        return;
      }
      const play = t.closest<HTMLElement>("[data-music-play]")?.dataset.musicPlay;
      if (play !== undefined) {
        const id = prefs.ids[Number(play)];
        if (id === cur && cur) toggle();
        else if (id) playId(id);
        return;
      }
      const up = t.closest<HTMLElement>("[data-music-upd]")?.dataset.musicUpd;
      if (up !== undefined) { move(Number(up), Number(up) - 1); return; }
      const dn = t.closest<HTMLElement>("[data-music-dn]")?.dataset.musicDn;
      if (dn !== undefined) { move(Number(dn), Number(dn) + 1); return; }
      const drop = t.closest<HTMLElement>("[data-music-drop]")?.dataset.musicDrop;
      if (drop !== undefined) { setIds(prefs.ids.filter((_, i) => i !== Number(drop))); return; }
      const add = t.closest<HTMLElement>("[data-music-add]")?.dataset.musicAdd;
      if (add) {
        const a = library.get(add);
        if (a && addToPlaylist(a)) { save(); paintList(g); paintCount(g); paintPlayer(g); }
      }
    });

    panel.addEventListener("input", (e) => {
      const t = e.target;
      if (dlg !== g) return;
      if (t instanceof HTMLTextAreaElement && t.matches("[data-music-prompt]")) draft.prompt = t.value;
      else if (t instanceof HTMLInputElement && t.matches("[data-music-vol]")) {
        prefs.volume = Math.min(1, Math.max(0, Number(t.value) / 100));
        audio.volume = prefs.volume;
      } else if (t instanceof HTMLInputElement && t.matches("[data-music-seek]")) {
        g.seeking = true;
        const dur = Number.isFinite(audio.duration) ? audio.duration : 0;
        q(g, "[data-music-time]").textContent = `${clock((Number(t.value) / 1000) * dur)} / ${clock(dur)}`;
      }
    });

    panel.addEventListener("change", (e) => {
      const t = e.target;
      if (dlg !== g) return;
      if (t instanceof HTMLSelectElement && t.matches("[data-music-len]")) {
        const v = Number(t.value);
        if (LENGTHS.some((l) => l.s === v)) draft.seconds = v;
      } else if (t instanceof HTMLInputElement && t.matches("[data-music-inst]")) draft.instrumental = t.checked;
      else if (t instanceof HTMLInputElement && t.matches("[data-music-vol]")) save();
      else if (t instanceof HTMLInputElement && t.matches("[data-music-seek]")) {
        g.seeking = false;
        const dur = Number.isFinite(audio.duration) ? audio.duration : 0;
        if (cur && dur) audio.currentTime = (Number(t.value) / 1000) * dur;
        paintTime(g);
      }
    });

    // Ctrl+Enter in the description composes
    q(g, "[data-music-prompt]").addEventListener("keydown", (e) => {
      if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); void compose(); }
    });

    // reorder the playlist by dragging its rows
    panel.addEventListener("dragstart", (e) => {
      const li = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-music-pos]") : null;
      if (!li) return;
      dragFrom = Number(li.dataset.musicPos);
      e.dataTransfer?.setData("text/plain", String(dragFrom));
      if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
      li.classList.add("dragging");
    });
    panel.addEventListener("dragover", (e) => {
      if (dragFrom === null) return;
      const li = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-music-pos]") : null;
      if (!li) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    });
    panel.addEventListener("drop", (e) => {
      const li = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-music-pos]") : null;
      const from = dragFrom;
      dragFrom = null;
      if (!li || from === null) return;
      e.preventDefault();
      move(from, Number(li.dataset.musicPos));
    });
    panel.addEventListener("dragend", () => {
      dragFrom = null;
      for (const el of panel.querySelectorAll(".kgw-music-row.dragging")) el.classList.remove("dragging");
    });

    // keys typed in the dialog stay in it; Esc goes on to the world's handler (which calls escape())
    panel.addEventListener("keydown", (e) => { if (e.key !== "Escape") e.stopPropagation(); });
  }

  function close(): void {
    const g = dlg;
    if (!g) return;
    dlg = null;
    dragFrom = null;
    const hadFocus = g.panel.contains(document.activeElement);
    g.panel.remove();
    if (hadFocus && g.returnTo?.isConnected) g.returnTo.focus({ preventScroll: true });
    d.onClose();
  }

  return {
    open,
    close,
    isOpen: () => dlg !== null,
    escape() {
      if (!dlg) return false;
      close();
      return true;
    },
    probe() {
      return {
        open: dlg !== null,
        playing: playing(),
        track: cur ? trackName(library.get(cur)) : null,
        queue: prefs.ids.length,
        busy: composing || uploading !== null,
        error: error || null,
        tab: dlg?.tab ?? null,
      };
    },
    stop() {
      epoch++;
      if (cur) stopPlayback();
      else audio.pause();
    },
    nowPlaying,
  };
}
