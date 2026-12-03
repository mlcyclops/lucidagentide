# P-WORLDS.KG12 (ADR-0717): the harmonica by the campfire

Binding contract for the builders. Read `AGENTS.md` (no U+2014 or U+2013, BUSL-1.1 header on new files, invariant 11
on labels, invariant 8: no new `EventName`), and the KG10 and KG11 contracts in `docs/specs/` for the tackle, points
and the scene's outdoor spots. Everything is procedural and synthesized: no audio files, no downloaded models.

## 1. What the owner asked for

1. A close-up of the agent's face, for every avatar type, playing a harmonica by the campfire.
2. Listen to the agent play tones or songs; or play yourself on a keyboard layout of the holes; lessons where the notes
   float toward the holes of a harmonica facing the user.
3. A reward for 90% or better note accuracy, in order, on a song.
4. Let the agent play lists of songs (country, and pop culture favorites) while the camera zooms away.

Songs: only public-domain melodies ship (traditional tunes, and works first published in the U.S. before 1930). Modern
popular songs are copyrighted; their melodies are not embedded. The two lists are "Country and folk classics" and "Pop
culture classics" (well-known public-domain tunes). Users can add their own songs in the simple text notation of
section 3 (kept in their save, never shipped).

## 2. Files and owners

| File | Owner |
|---|---|
| `desktop/renderer/kgw_harmonica.ts`, `kgw_harmonica.test.ts` | HarmonicaModel |
| `desktop/renderer/kgw_harmonica_audio.ts`, `kgw_harmonica_audio.test.ts`, `kgw_sound.ts` (one export only: `soundContext()`) | HarmonicaAudio |
| `desktop/renderer/kgw_harmonica_mesh.ts`, `kgw_harmonica_mesh.test.ts`, `kgw_scene.ts` | HarmonicaScene |
| `desktop/renderer/kgw_harmonica_ui.ts`, `kgw_harmonica.css` | HarmonicaUI |
| `desktop/renderer/kgw_points.ts`, `kgw_points.test.ts` | PointsModel |
| `desktop/renderer/kgw_view.ts`, `styles.css`, `DECISIONS.md`, `PROGRESS.md`, `Makefile`, `desktop/scripts/demo_p_worlds_kg12.mjs` | integrator |

## 3. The model (`kgw_harmonica.ts`, pure)

```ts
export type Breath = "blow" | "draw";
export interface HarpNote { hole: number; breath: Breath }            // hole 1..10
export const HOLES = 10;
export const KEY_OF = "C";
/** A 10-hole diatonic in C, Richter tuning, as MIDI numbers (C4 = 60). */
export const BLOW: readonly number[];   // [60, 64, 67, 72, 76, 79, 84, 88, 91, 96]
export const DRAW: readonly number[];   // [62, 67, 71, 74, 77, 81, 83, 86, 89, 93]
export function midiOf(n: HarpNote): number;
export function noteFor(midi: number): HarpNote | null;   // the hole and breath that play this pitch (prefer blow when both: hole 2 draw = hole 3 blow G4 -> 3 blow)
export const midiToHz: (m: number) => number;              // 440 * 2^((m - 69) / 12)
export const noteName: (m: number) => string;              // "C4", "F#5"
/** The keyboard: blow on the number row, draw on the QWERTY row, holes 1..10 left to right. */
export const BLOW_KEYS: readonly string[];  // ["1","2","3","4","5","6","7","8","9","0"]
export const DRAW_KEYS: readonly string[];  // ["q","w","e","r","t","y","u","i","o","p"]
export function keyNote(key: string): HarpNote | null;    // lowercase key -> note
export type SongList = "country" | "pop";
export interface SongStep { midi: number; beats: number }       // midi 0 is a rest
export interface Song { id: string; title: string; list: SongList; credit: string; bpm: number; steps: readonly SongStep[]; user?: true }
export const SONGS: readonly Song[];                             // >= 10 per list, all playable after fitSong
export function parseSong(text: string, o: { title: string; list: SongList; bpm?: number }): Song | { error: string };
//   text: space separated tokens "C4/1 E4/0.5 G4/0.5 R/1" (note or R for rest, slash beats; beats default 1; # sharps; b flats)
export function fitSong(s: Song): { song: Song; shift: number } | null;  // transpose by semitones (-24..24) so every note is playable (noteFor non-null), preferring the shift closest to 0 and the middle holes 4..7; null when none
export interface LessonState { song: Song; at: number; hits: number; misses: number; results: ("hit" | "miss")[]; t: number; done: boolean }
export function startLesson(song: Song): LessonState;
/** A played note against the expected step (rests are skipped): right hole and breath = hit, else miss; wait mode
 *  (the default) holds the song until the right note is played, but a wrong note still counts as a miss once per step. */
export function playNote(s: LessonState, n: HarpNote, o?: { wait?: boolean }): LessonState;
export function timeout(s: LessonState): LessonState;            // timed mode: the expected note passed unplayed (miss, advance)
export function accuracy(s: LessonState): number;                // hits / playable notes of the song, 0..1, notes in order
export const MASTERY = 0.9;
export interface HarmonicaSave { v: 1; best: Record<string, number>; mastered: string[]; userSongs: Song[]; claimed: string[] }
export const HARMONICA_KEY = "lucid.kgw.harmonica.v1";
export const DEFAULT_HARMONICA: HarmonicaSave;
export function parseHarmonica(v: unknown): HarmonicaSave;       // tolerant, user songs re-validated, <= 40 user songs
export function recordRun(s: HarmonicaSave, songId: string, acc: number): { save: HarmonicaSave; firstMastery: boolean; best: boolean };
export interface SongReward { at: number; kind: "lure" | "rod"; design: LureDesign | RodDesign; count: number }  // at: songs mastered
export const SONG_REWARDS: readonly SongReward[];                // 3 mastered: "Campfire Blues Popper" x5; 6: "Troubadour Fly Rod"; 10: "Starlight Spoon" x5
export function dueRewards(s: HarmonicaSave): SongReward[];     // reached and not in claimed (ids)
export function claimReward(s: HarmonicaSave, designId: string): HarmonicaSave;
```
- Song data must be accurate melodies of public-domain tunes, each with a `credit` ("Traditional", "Stephen Foster,
  1848", "Beethoven, 1824"). Country and folk (at least 10): Oh! Susanna, Red River Valley, Home on the Range, Amazing
  Grace, Camptown Races, She'll Be Coming 'Round the Mountain, Clementine, Shenandoah, Wabash Cannonball (traditional
  form), Will the Circle Be Unbroken (1907 hymn), Turkey in the Straw, Down in the Valley, Buffalo Gals. Pop culture
  (at least 10): Ode to Joy, When the Saints Go Marching In, Twinkle Twinkle Little Star, Take Me Out to the Ball Game
  (1908), Jingle Bells (1857), Happy Birthday to You, Yankee Doodle, Auld Lang Syne, The Entertainer (main theme,
  Joplin 1902, simplified), Can-Can (Offenbach, simplified), Daisy Bell (1892), Row Row Row Your Boat, Pop Goes the
  Weasel. Keep each song 16 to 64 notes (a verse or chorus). Tests prove every shipped song fits.
- Reward design ids: `lure:song-campfire`, `rod:song-troubadour`, `lure:song-starlight`, built from the tackle types.

## 4. Audio (`kgw_harmonica_audio.ts`)

```ts
export function soundContext(): { ctx: AudioContext; out: GainNode } | null;   // added to kgw_sound.ts, its shared context and master gain
export interface HarpVoice { noteOn(n: HarpNote, o?: { velocity?: number }): void; noteOff(n: HarpNote): void; allOff(): void }
export function createHarpVoice(): HarpVoice;                    // a reed: two detuned pulse oscillators, a breath noise, a formant band-pass (blow brighter than draw), soft attack, vibrato that grows on held notes
export interface HarpPlayer { play(song: Song, o?: { onStep?(i: number, n: HarpNote | null, at: number): void; onEnd?(): void; swing?: number; tempo?: number }): void; stop(): void; playing(): boolean }
export function createHarpPlayer(voice: HarpVoice): HarpPlayer; // schedules ahead on the audio clock, the agent's style: a little vibrato and slide into long notes
export function scheduleOf(song: Song, bpm: number, swing?: number): { at: number; dur: number; midi: number }[];   // pure, tested
```
`fitSong` before playing; a note that cannot be played is skipped (counted, never thrown). Respect a page with no
AudioContext (no-ops).

## 5. The scene (`kgw_harmonica_mesh.ts`, `kgw_scene.ts`)

```ts
// kgw_harmonica_mesh.ts
export function harmonicaGeometry(tier: PerfTier): THREE.BufferGeometry;   // 10.2 cm x 2.6 cm x 2.8 cm, along +x, holes facing +z, centered; comb, two chrome cover plates with an engraved band, hole numbers 1..10 as tiny embossed marks; vertex colors; <= 1500 triangles
export function holeX(hole: number): number;                            // local x of a hole's center
```
`kgw_scene.ts` handle gains:
- `harmonica(on: boolean): void` (the avatar holds the harmonica at its mouth while seated by the fire; the harmonica is
  placed from the figure's head: the top of the figure's bounding box minus 12% of its height, 0.07 x the figure's
  height in front of the face along its yaw, so it fits every avatar type and size; hidden when off or not at the fire).
- `harpNote(n: HarpNote | null, breath01?: number): void` (the harmonica slides so the played hole is at the mouth,
  a breath pulse: a slight cheek and head motion and the figure's intensity; null rests).
- `faceCam(mode: "face" | "fire" | "orbit"): void`: "face" flies the camera to a close-up of the avatar's face and the
  harmonica (0.55 to 0.9 x the figure's height in front, slightly below eye level, looking at the mouth); "fire" back to
  the fire seat view; "orbit" a slow wide orbit around the fire while the agent plays (radius 6 m, height 2.5 m).
- Probe gains `harmonica: { on: boolean; cam: "face" | "fire" | "orbit" | null; hole: number | null }`.

## 6. The UI (`kgw_harmonica_ui.ts`)

```ts
export interface KgwHarmonicaDeps { stage: HTMLElement; save(): HarmonicaSave; setSave(s: HarmonicaSave): void; scene: { harpNote(n: HarpNote | null, breath01?: number): void; faceCam(m: "face" | "fire" | "orbit"): void }; onMastered(song: Song, acc: number, first: boolean): void; onClose(): void; motion: boolean }
export interface KgwHarmonica { open(): void; close(): void; isOpen(): boolean; escape(): boolean; probe(): KgwHarmonicaProbe }
export interface KgwHarmonicaProbe { open: boolean; mode: "listen" | "play" | "lesson" | null; song: string | null; playing: boolean; accuracy: number | null; step: number; total: number; result: number | null; zoomedAway: boolean }
export function createHarmonica(d: KgwHarmonicaDeps): KgwHarmonica;
```
- Bottom panel over the world (the face close-up stays visible above): tabs Listen, Play, Lessons.
- A harmonica facing the user drawn in SVG: 10 holes numbered 1 to 10 left to right, each with its blow key under it
  (1..0) and draw key (Q..P), the note names on hover; a hole lights when played (blue for blow, amber for draw).
- Sheet music (amended 2026-12-02): one treble staff floats under that harmonica, faded at both ends (`staffRow`):
  the agent's song with the sounding note glowing in its breath's color, a lesson's song with the expected note
  glowing, free play's last 32 notes with the held one glowing, else the selected song; the row slides to keep the
  glowing note near the middle (no float or slide under reduced motion); notes above C6 are drawn an octave down, 8va.
  Each note's name (C4, F#5) sits in a row between the harmonica and the staff, over its note, and glows with it. The
  harmonica, the names and the staff are one group centered top to bottom in the panel's right column (the lane of a
  timed lesson grows above it). Probe `staff { notes, at, glow }`.
- Listen: the two lists, a song row (title, credit), Play / Stop / Next / Shuffle, a Zoom away toggle (the camera
  orbits the fire while the agent plays, and the panel shrinks to a mini bar with the song title and Stop; Zoom in back
  to the face), Play all in a list. The agent's notes light the holes and drive `harpNote`.
- Play: free play with the keys or a click on a hole (blow on the top half, draw on the bottom); key held = note held.
- Lessons: pick a song, Wait mode (default) or Timed mode with a speed (0.5x, 0.75x, 1x); notes float down a lane to
  their hole (blow notes as up arrows, draw as down arrows, the key letter on each), the next three visible; live
  accuracy; Listen first plays the phrase. At the end a result card: accuracy, best, and when >= 90% "Mastered!" with
  `onMastered`. Add your own song: a text field in the notation of section 3, a title and a list.
- Keys are captured only while the panel is open (not while typing in a field); Esc stops playback, then closes.
- Reduced motion: notes step instead of gliding.

## 7. Points (`kgw_points.ts`)
`PointsEvent` gains `{ kind: "harmonica"; acc: number; first: boolean }`: 40 for a first mastery, 10 for a later run
at >= 90%, 0 below. `pointsFor` label "Mastered a song" / "Played a song well".

## 8. Integration (integrator)
The fire card gains "Play harmonica": the avatar holds it, `faceCam("face")`, the panel opens; closing returns to the
fire view. Mastery awards points (key `harp:<song>:<run>`), song rewards are claimed into the tackle with the reveal.
Real-UI proof `desktop/scripts/demo_p_worlds_kg12.mjs`.
