// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/release_notes.ts - P-WHATSNEW.1 (ADR-0686): the bundled What's new manifest.
//
// One entry per released APP_VERSION, newest first, shipped inside the renderer so it works offline and
// air-gapped (no fetch). Each highlight carries a bundled image (a path under desktop/renderer/, served as
// is) and an optional Learn more link to lucid-agents.com or docs.lucid-agents.com, the same pages and
// pictures the website and the docs show. A release with nothing to show the user (a hotfix, a rebuild)
// carries `quiet: true` and no highlights: the popup is skipped and the seen version simply moves on.
// release_notes.test.ts fails a version bump that adds neither an entry nor a quiet marker, and any
// highlight whose image is not in the bundle.

import { DOCS_BASE_URL } from "./docs_links.ts";
import { isNewerVersion } from "./plugin_catalog.ts";

/** The public docs site (ADR-0660), from the one place its URL lives (docs_links.ts, P-DOCS.2), without the trailing
 *  slash so page paths read `${DOCS_BASE}/agents/`. */
export const DOCS_BASE = DOCS_BASE_URL.replace(/\/$/, "");
/** The product website, the same link About shows. */
export const SITE_URL = "https://lucid-agents.com/";

export type HighlightKind = "feature" | "world";

export interface Highlight {
  /** Stable id, unique within its release (DOM hooks, tests). */
  id: string;
  title: string;
  body: string;
  /** Bundled image, relative to desktop/renderer/ (for example `assets/whatsnew/agents-rail.webp`). */
  image: string;
  /** Alt text for the image: what the picture shows. */
  alt: string;
  /** Optional page on lucid-agents.com or docs.lucid-agents.com. */
  learnMore?: string;
  kind: HighlightKind;
}

export interface ReleaseNotes {
  version: string;
  /** Release date, YYYY-MM-DD. */
  date: string;
  title: string;
  highlights: Highlight[];
  /** Nothing to show for this release: the popup is skipped and the version is recorded as seen. */
  quiet?: true;
}

/** Newest first. Add the new APP_VERSION's entry (or a quiet marker) in the same change as the bump. */
export const RELEASE_NOTES: readonly ReleaseNotes[] = [
  {
    version: "2.8.7",
    date: "2027-01-02",
    title: "See every agent, and what it costs",
    highlights: [
      {
        id: "agents-panel",
        kind: "feature",
        title: "All your agents in one panel",
        body: "Show the agents on the right rail and press its expand button. Every agent is there with what it is doing and its subagents. Click one to read its task and follow its steps. Dock the panel, float it, or keep it open beside Ask Lucid.",
        image: "assets/whatsnew/agents-panel.webp",
        alt: "The Agents panel: an agent waiting on its subagents, and one subagent open with its model, its tools and its latest steps.",
      },
      {
        id: "agent-board",
        kind: "feature",
        title: "Agents tell each other what they take on",
        body: "The panel's Board is where agents say what they work on, so two of them do not edit the same file. Read along, and write to one agent or to all of them.",
        image: "assets/whatsnew/agent-board.webp",
        alt: "The Board in the Agents panel: two agents share out the work, and the user writes to one of them.",
      },
    ],
  },
  {
    version: "2.8.6",
    date: "2027-01-02",
    title: "One-line approvals and collapsed thinking",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.8.5",
    date: "2027-01-01",
    title: "Full auto never asks about the browser",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.8.4",
    date: "2026-12-29",
    title: "Browser approvals and a smaller Main window",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.8.3",
    date: "2026-12-29",
    title: "More room to work side by side",
    highlights: [
      {
        id: "compact-main",
        kind: "feature",
        title: "A composer that fits a split screen",
        body: "Snap LUCID beside another window. The main composer uses less side padding, and the Sessions and Inspector buttons slide the rails out when you need them. Widen the window to get your docked layout back.",
        image: "assets/whatsnew/compact-main.webp",
        alt: "Two narrow LUCID windows, with the full-width composer on the left and the Sessions drawer open on the right.",
      },
    ],
  },
  {
    version: "2.8.2",
    date: "2026-12-29",
    title: "Play media from chat and keep Fleet cards in their columns",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.8.2-beta.6",
    date: "2026-12-28",
    title: "Claude 5.6, signed native add-ons for Smart App Control, full auto, policy fixes (beta)",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.8.2-beta.5",
    date: "2026-12-25",
    title: "Scheduled runs with a model, history and report, plugin apps in the browser, Fleet fixes (beta)",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.8.2-beta.4",
    date: "2026-12-21",
    title: "Theme picks win over holiday themes, easier document attach, sandboxed fleet lanes (beta)",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.8.2-beta.3",
    date: "2026-12-21",
    title: "GPT-6.3 Astra, spawn and git hardening, Windows beta build (beta)",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.8.2-beta.2",
    date: "2026-12-21",
    title: "Two subscription accounts, Fleet promote, title bar search (beta)",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.8.2-beta.1",
    date: "2026-12-10",
    title: "Google AI Ultra plan sign-in (beta)",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.8.1",
    date: "2026-12-04",
    title: "The 2.7.2 betas, now stable",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.7.2-beta.7",
    date: "2026-12-03",
    title: "Thirty state worlds, a Sasquatch and day mode",
    highlights: [
      {
        id: "state-worlds",
        kind: "world",
        title: "Thirty new state worlds",
        body: "New York to Arkansas: thirty U.S. state Lucid Agent Worlds are on sale in Plugins, each with its own cast, storm, commit celebration and playable mini game. Their figures are also avatars in your Knowledge World.",
        image: "assets/plugins/world-louisiana-poster.webp",
        alt: "The Louisiana world in Visualize: a grand marshal and agents on parade stages among cypress trees and lily pads under a blue sky.",
      },
      {
        id: "sasquatch",
        kind: "feature",
        title: "A Sasquatch in the woods",
        body: "Look for footprints, peeks between the trees and a drink at the shore. Arrows never hurt it, and shooting at it costs you. Land a Leviathan-class monster and it joins you at the campfire to share the meal.",
        image: "assets/kgw-tour/sq-fire.webp",
        alt: "The Sasquatch sits on a log bench by the campfire, grinning with large blue eyes.",
      },
      {
        id: "day-roast",
        kind: "feature",
        title: "Day mode and slow roasting",
        body: "View, Time of day turns the Knowledge World to a sunny afternoon (or follows your clock). The spit now keeps roasting while you walk or play the harmonica, with its progress shown over the fire.",
        image: "assets/kgw-tour/day.webp",
        alt: "The Knowledge World by day: the cabin, the banyan grove and the lake under a blue sky.",
      },
      {
        id: "kgw-tour",
        kind: "feature",
        title: "A picture tour",
        body: "The Tour button in the Knowledge World shows what you can do there, starting with the ultimate catches, and marks what is new since you last looked.",
        image: "assets/kgw-tour/catches.webp",
        alt: "A collage of the four Leviathan-class monsters: Old Bonesnap, the Loch Ness Monster, a Goliath grouper and a tiger shark.",
      },
      {
        id: "buddy-off",
        kind: "feature",
        title: "Floating Agents off in one click",
        body: "The red x on a floating Agent now turns them all off, and they stay off. Undo or Settings turns them back on.",
        image: "assets/whatsnew/v272b7-buddy-off.webp",
        alt: "A toast reading Floating Agents are off, with Undo and Settings buttons.",
      },
    ],
  },
  {
    version: "2.7.2-beta.6",
    date: "2026-12-03",
    title: "Security fixes from code scanning",
    highlights: [],
    quiet: true,
  },
  {
    version: "2.7.2-beta.5",
    date: "2026-12-03",
    title: "Google AI Pro sign-in, hand-drawn diagrams and calmer toasts",
    highlights: [
      {
        id: "antigravity",
        kind: "feature",
        title: "Google AI Pro sign-in",
        body: "A personal Google AI Pro or Ultra plan now signs in on the Antigravity card, through Google's official Antigravity CLI, with no Cloud project. Read the account-risk notice, tick I accept the risk, finish in your browser and paste the code.",
        image: "assets/whatsnew/v272b5-antigravity.webp",
        alt: "The Antigravity card in the Provider Hub: the account-risk notice, an unticked I accept the risk box and Continue to Google sign-in.",
      },
      {
        id: "lucid-sketch",
        kind: "feature",
        title: "Hand-drawn diagrams",
        body: "Ask LUCID to draw how a repo works, a data flow or a user journey. The built-in LUCID Sketch skill draws it offline as an animated, hand-drawn page that opens in Preview, with light and dark, zoom, SVG and Excalidraw exports.",
        image: "assets/whatsnew/v272b5-sketch.webp",
        alt: "A LUCID Sketch diagram of a fleet: Add Agent fans out to three lanes in a Running in parallel zone, through the security gate to Approvals and the Fleet orbit.",
      },
      {
        id: "toasts",
        kind: "feature",
        title: "Toasts that stack and fade",
        body: "Notifications now stack neatly and fan out when you point at them. They fade away instead of sliding, and if you hover one while it fades, it stays until you close it.",
        image: "assets/whatsnew/v272b5-toasts.webp",
        alt: "Three warning toasts fanned out in a column with even gaps, each with an icon tile and a draining progress line.",
      },
      {
        id: "picker-fit",
        kind: "feature",
        title: "Mode and Thinking fit",
        body: "The model picker fits its Model, Mode and Thinking sections on any window, and scrolls when the window is short, so nothing is cut off.",
        image: "assets/whatsnew/v272b5-picker.webp",
        alt: "The model picker showing the model list, Add or manage providers, the Agent, Ask and Plan modes and the Thinking level.",
      },
    ],
  },
  {
    version: "2.7.2-beta.4",
    date: "2026-12-03",
    title: "Gemini 4 models and your own Chrome, safely",
    highlights: [
      {
        id: "gemini-4",
        kind: "feature",
        title: "Gemini 4 Neon, Carbon and Hydrogen",
        body: "Google's Gemini 4 family is in the model picker with prices, a 1M context and cards. With a Gemini key, LUCID opens on Neon. Gemini now signs in with a key or through Google Cloud; the old Gemini CLI sign-in is gone.",
        image: "assets/whatsnew/v272b4-gemini4.webp",
        alt: "The model picker filtered to Gemini 4: Argon, Neon, Carbon and Hydrogen, with Neon's card showing its price and 1M context.",
      },
      {
        id: "chrome-relay",
        kind: "feature",
        title: "Let the agent use your Chrome",
        body: "Settings, Connectors, Chrome browser relay installs a per-user Chrome host on a port the system picks, and shows the extension id your admin allows. Chats started from Chrome's side panel pass the same security gate as LUCID.",
        image: "assets/whatsnew/v272b4-relay.webp",
        alt: "The Chrome browser relay card: registered and gated, the extension id with Copy, Repair, and the Intune help line.",
      },
      {
        id: "amazon-ergo",
        kind: "feature",
        title: "Try Amazon Ergo 1.0",
        body: "Local Providers has an Amazon Ergo 1.0 preset: add it as its own provider on OpenRouter with your OpenRouter key, with its 1M context and reasoning set for you.",
        image: "assets/whatsnew/v272b4-ergo.webp",
        alt: "The Add a local provider form with the Amazon Ergo 1.0 preset chip and its note about OpenRouter.",
      },
    ],
  },
  {
    version: "2.7.2-beta.3",
    date: "2026-12-02",
    title: "The Knowledge World: your knowledge graph as a place to explore",
    highlights: [
      {
        id: "knowledge-world",
        kind: "feature",
        title: "Walk your knowledge graph",
        body: "World in the Knowledge panel opens your graph as a grove around Lucid's cabin. Show labels in the View menu names the trees and the leaves near you; click any leaf to see how far it is trusted and what it connects to.",
        image: "assets/whatsnew/v272b3-knowledge-world.webp",
        alt: "The Knowledge World's glowing grove with leaf names on screen and the Security gate leaf's card open.",
      },
      {
        id: "world-asks",
        kind: "feature",
        title: "Answer asks in the world",
        body: "Approval asks from Main and your fleet lanes reach you in the Knowledge World with a preview and a countdown. Allow once, for the session or always, or deny; an ask nobody answers is denied.",
        image: "assets/whatsnew/v272b3-asks.webp",
        alt: "Three approval asks stacked in the Knowledge World, each with its command, Allow once, Always allow and Deny.",
      },
      {
        id: "world-curate",
        kind: "feature",
        title: "Curate while you play",
        body: "Draft ideas at the crafting table, bring in ChatGPT, Claude, Gemini or Grok history at the workbench, and let Lucid groom your graph while a lure cools. Nothing is written until you accept, and facts about you stay unchecked.",
        image: "assets/whatsnew/v272b3-curate.webp",
        alt: "What Lucid found: two facts about you, both unchecked, with Not now and Add the chosen ones.",
      },
      {
        id: "world-camp",
        kind: "world",
        title: "Camp life by the fire",
        body: "Fishing stays easy, with an optional Advanced mode. Keep a catch, roast it on the spit and eat it; some meals hide a find. Bow hunting waits behind the cabin, and the harmonica has lessons.",
        image: "assets/whatsnew/v272b3-camp.webp",
        alt: "Lucid eating a perfectly roasted fish by the fire, with the Campfire cooking panel reading Perfect.",
      },
      {
        id: "world-avatars",
        kind: "world",
        title: "Walk as any avatar",
        body: "Mini Lucid, or any figure from your installed Agent Worlds, walks, runs and sits in the Knowledge World. Click somewhere and it runs there, with a camera that follows.",
        image: "assets/whatsnew/v272b3-avatars.webp",
        alt: "Santa from the Christmas world on the cabin porch, with the avatar menu listing the installed worlds' casts.",
      },
    ],
  },
  {
    version: "2.7.2-beta.2",
    date: "2026-11-28",
    title: "Reports that match your week, a one-click relay and smoother Agent Worlds",
    highlights: [
      {
        id: "reports-period",
        kind: "feature",
        title: "Engineering Reports that match your week",
        body: "Pick the repos and the last 7, 14 or 30 days: the report leads with their real commits and merged pull requests, lists what shipped, and opens big enough to read.",
        image: "assets/whatsnew/v272b2-reports.webp",
        alt: "An Engineering Report for acme-platform opening with 9 commits and an Activity in the last 7 days section.",
      },
      {
        id: "lucid-relay",
        kind: "feature",
        title: "Share through the LUCID relay in one click",
        body: "Session Share's Use the LUCID relay is now the big button up front. It is TechLead 187 LLC's relay on Google Cloud, and LUCID labels it that way, never as self-hosted.",
        image: "assets/whatsnew/v272b2-relay.webp",
        alt: "Session Share's relay setup with the large, glowing Use the LUCID relay button.",
      },
      {
        id: "plugins-premium",
        kind: "feature",
        title: "Plugins opens on Premium",
        body: "The Plugins drawer always lands on Premium. Lucid Agent Worlds show two rows with Show all for the rest, so the LUCID apps are right below them.",
        image: "assets/whatsnew/v272b2-plugins.webp",
        alt: "The Plugins drawer on Premium: the last row of worlds, a Show all 40 worlds bar and the Civilian apps below it.",
      },
      {
        id: "always-animate",
        kind: "world",
        title: "Agent Worlds can always animate",
        body: "If your system asks apps to reduce motion, View then Motion then Always animate brings Agent Worlds back to life. Your view, motion and world choices now stay put across restarts.",
        image: "assets/whatsnew/v272b2-motion.webp",
        alt: "The Agent Worlds View menu with Motion set to Follow system and the Always animate option beside it.",
        learnMore: `${DOCS_BASE}/worlds/open-agent-worlds/`,
      },
    ],
  },
  {
    version: "2.7.2-beta.1",
    date: "2026-11-25",
    title: "Eleven new worlds, and Agent Worlds that keep up with your whole fleet",
    highlights: [
      {
        id: "every-lane",
        kind: "feature",
        title: "Your whole fleet, drawn",
        body: "Every running Fleet lane is drawn and counted again, even after a New session or a restart, and 3D no longer flashes black while your agents work.",
        image: "assets/whatsnew/v272-every-lane.webp",
        alt: "Agent Worlds in 3D with eight agents in glass cubes and token streams flowing between them.",
        learnMore: `${DOCS_BASE}/worlds/open-agent-worlds/`,
      },
      {
        id: "lane-panel",
        kind: "feature",
        title: "Agent panels, Fleet style",
        body: "Click an agent in Agent Worlds to watch its thinking and tool calls stream in, paste images as chips, stage the next prompt while it works, and drag the panel bigger.",
        image: "assets/whatsnew/v272-lane-panel.webp",
        alt: "An agent's panel in Agent Worlds with its prompt, its controls, the Mini game rows and the prompt box.",
      },
      {
        id: "session-history",
        kind: "feature",
        title: "Take your history with you",
        body: "Export a project's sessions to one plain-text file and import it into another LUCID Agent IDE, offline. Every session is scanned on the way out and on the way in.",
        image: "assets/whatsnew/v272-session-history.webp",
        alt: "The Export session history dialog with the project's sessions selected and an optional marking field.",
      },
      {
        id: "worlds-service",
        kind: "world",
        title: "Eight new service worlds",
        body: "Field Exercise, Flight Deck, Flight Line, Boot Camp, Sea Rescue, Orbital Ops, Cyber Ops and Special Operations, each with its own throwables, storm and options.",
        image: "assets/whatsnew/v272-worlds-service.webp",
        alt: "Eight world previews: a field camp, a carrier deck, a flight line, a boot camp, a sea rescue, an orbit, a cyber room and a night operation.",
        learnMore: `${DOCS_BASE}/worlds/get-worlds/`,
      },
      {
        id: "worlds-states",
        kind: "world",
        title: "Florida, Texas and California",
        body: "Three state worlds join the store: Florida Man's Space Coast and Everglades, Texas ranch country with a Supercell, and California's Golden State set. Find all eleven in Plugins.",
        image: "assets/whatsnew/v272-worlds-states.webp",
        alt: "Previews of the Florida, Texas and California worlds side by side.",
        learnMore: `${DOCS_BASE}/worlds/get-worlds/`,
      },
      {
        id: "builtin-options",
        kind: "world",
        title: "Built-in worlds, your way",
        body: "The built-in worlds get options: Nebula, Night sky, Sunset, Aurora, Studio, Deep space or a solid backdrop, plus stars, accent colors, lighting, name tags and a floor grid.",
        image: "assets/whatsnew/v272-builtin-options.webp",
        alt: "The Anime world on a sunset backdrop with the View menu open on Anime options.",
      },
      {
        id: "tray-reactions",
        kind: "world",
        title: "Four new reactions on the tray",
        body: "The arrow at the left of the tray folds out Celebrate, Wave, Coffee break and Dance. Every agent joins in, then gets back to work.",
        image: "assets/whatsnew/v272-tray-reactions.webp",
        alt: "Agents in 3D mid-celebration, with the tray's reactions group folded out.",
      },
      {
        id: "mini-games",
        kind: "world",
        title: "Mini games, leveled up",
        body: "Target tap and Memory cards gain levels, power-ups and combos, and Agent runner is new: dodge bugs and firewalls down a build pipeline.",
        image: "assets/whatsnew/v272-mini-games.webp",
        alt: "Agent runner's robot on a three-lane pipeline next to Target tap and Memory cards.",
      },
      {
        id: "purchases",
        kind: "world",
        title: "Purchases stay unlocked",
        body: "Sign in once: your worlds stay unlocked through restarts and updates, even offline. When a world you own gets a new version, Update it right from the Worlds menu.",
        image: "assets/plugins/bundle-patron-poster.webp",
        alt: "The Patron bundle card art.",
      },
    ],
  },
  {
    version: "2.7.1",
    date: "2026-11-24",
    title: "Agents you can see, schedule and keep light",
    highlights: [
      {
        id: "agents-rail",
        kind: "feature",
        title: "Your Agents on the right rail",
        body: "Each folder you work in is a small Lucid in a glass brick. It lights up while an agent works there, so you see who is busy without opening anything.",
        image: "assets/whatsnew/agents-rail.webp",
        alt: "The right rail on its Agents view: a column of glass bricks, one per folder, with the working one lit.",
        learnMore: `${DOCS_BASE}/agents/`,
      },
      {
        id: "activate-agent",
        kind: "feature",
        title: "Activate an Agent",
        body: "Click an Agent to put it to work: take over the main composer, start a Fleet session, or open an Agent World session in its folder.",
        image: "assets/whatsnew/agents-activate-menu.webp",
        alt: "An Agent's module with the Activate choices open.",
        learnMore: `${DOCS_BASE}/agents/activate-an-agent/`,
      },
      {
        id: "schedule-agent",
        kind: "feature",
        title: "Schedule this Agent",
        body: "Run an Agent once, daily, on weekdays, on chosen days or monthly, at a time you pick, with a goal in plain words.",
        image: "assets/whatsnew/agents-schedule-form.webp",
        alt: "The Schedule this Agent form: how often, the time of day and the goal.",
        learnMore: `${DOCS_BASE}/agents/schedule-an-agent/`,
      },
      {
        id: "floating-agents",
        kind: "feature",
        title: "Floating Agents with ideas",
        body: "A small Agent floats over each message box and suggests next steps after a turn, ready to run in parallel or to ask Lucid about. A red x hides it for the session.",
        image: "assets/whatsnew/agents-buddy-ideas.webp",
        alt: "A floating Agent's ideas: suggested next steps with Run in parallel and Ask Lucid buttons.",
        learnMore: `${DOCS_BASE}/agents/floating-agents/`,
      },
      {
        id: "world-packs-first",
        kind: "world",
        title: "World Packs lead the store",
        body: "World Packs now come first in the Premium store, and worlds you bought restore themselves after an upgrade.",
        image: "assets/plugins/world-christmas-poster.webp",
        alt: "The Christmas Agent World poster.",
        learnMore: `${DOCS_BASE}/worlds/get-worlds/`,
      },
      {
        id: "worlds-every-lane",
        kind: "world",
        title: "Agent Worlds keep up with your Fleet",
        body: "Visualize and the rail stay accurate when four or more agents run at once, and an Agent can open straight into an Agent World session.",
        image: "assets/plugins/world-football-poster.webp",
        alt: "The Football Agent World poster.",
        learnMore: `${DOCS_BASE}/worlds/open-agent-worlds/`,
      },
    ],
  },
];

/** What About > What's new shows: the newest release up to `current` that has highlights (a quiet hotfix
 *  replays the release it fixed). Empty only when the manifest has nothing to show. Pure. */
export function latestNotes(current: string, manifest: readonly ReleaseNotes[] = RELEASE_NOTES): ReleaseNotes[] {
  const shown = manifest.filter((n) => !n.quiet && n.highlights.length > 0 && !isNewerVersion(n.version, current));
  const newest = shown.reduce<ReleaseNotes | undefined>((best, n) => (!best || isNewerVersion(n.version, best.version) ? n : best), undefined);
  return newest ? [newest] : [];
}

/** The releases to show a user who last saw `seen` and now runs `current`: every non-quiet entry newer than
 *  `seen` and not newer than `current`, newest first. With no `seen` (an install from before this feature)
 *  only the current release is shown, never the whole history. Pure. */
export function notesSince(seen: string | null, current: string, manifest: readonly ReleaseNotes[] = RELEASE_NOTES): ReleaseNotes[] {
  return manifest
    .filter((n) => !n.quiet && n.highlights.length > 0 && !isNewerVersion(n.version, current)
      && (seen ? isNewerVersion(n.version, seen) : n.version === current))
    .sort((a, b) => (isNewerVersion(a.version, b.version) ? -1 : isNewerVersion(b.version, a.version) ? 1 : 0));
}
