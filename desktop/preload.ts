// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/preload.ts - the native shell exposed to the renderer (contextIsolated).
//
// Chat, dashboards, and session config all flow over the dev server's HTTP API
// (which is backed by a real omp ACP session - see desktop/acp_backend.ts), so
// the only things the renderer needs from Electron are crisp text zoom
// (webFrame) and native window controls. In a plain browser, window.lucid is
// absent and the renderer falls back to CSS zoom.

import { contextBridge, ipcRenderer, webFrame, webUtils } from "electron";
import { marketBootConfig } from "./market_config.ts";

// ADR-0223 (completes P-KGMARKET, ADR-0206): expose the marketplace boot config to the renderer's main world so
// market_boot.ts (readMarketBootConfig → globalThis.__LUCID_MARKET__) can register the real Stripe/Firebase
// entitlement provider. Without this the storefront's "Get pack" only opens the product page. A plain browser
// build has no preload → __LUCID_MARKET__ stays unset → fail-closed "off" (storefront hint), unchanged.
contextBridge.exposeInMainWorld("__LUCID_MARKET__", marketBootConfig());

contextBridge.exposeInMainWorld("lucid", {
  isElectron: true,
  // P-SANDBOX.15 (ADR-0396): the per-launch UI token, from main over IPC (the served HTML no longer carries it).
  token: (): string => { try { return String(ipcRenderer.sendSync("lucid:token") ?? ""); } catch { return ""; } },
  setZoom: (factor: number) => { try { webFrame.setZoomFactor(factor); } catch { /* ignore */ } },
  pickFolder: (opts?: { title?: string; defaultPath?: string; buttonLabel?: string }): Promise<string | null> => ipcRenderer.invoke("lucid:pickFolder", opts ?? {}),
  // P-NETWL.1 (ADR-0106): native FILE picker (auth config / token / PEM / API-key upload).
  pickFile: (opts?: { title?: string; filters?: { name: string; extensions: string[] }[] }): Promise<string | null> => ipcRenderer.invoke("lucid:pickFile", opts ?? {}),
  // P-ATTACH.1 (ADR-0598): where a dropped or picked File lives on disk, for the attachment chip's tooltip and
  // the staged record. Display data only: the engine stages the bytes the renderer read, never this path.
  pathForFile: (file: File): string => { try { return webUtils.getPathForFile(file); } catch { return ""; } },
  // P-VAULT-UI.1 (ADR-0475): native SAVE dialog for text the renderer holds (the encrypted vault backup).
  saveTextFile: (opts: { title?: string; defaultName?: string; filters?: { name: string; extensions: string[] }[]; text: string }): Promise<string | { error: string } | null> => ipcRenderer.invoke("lucid:saveTextFile", opts),
  // P-ASKLUCID.9 (ADR-0600): copy an image Ask Lucid edited to a path the user picks. Main refuses any source
  // outside ~/.omp/ask-lucid/images. Path, null on cancel, or { error }.
  saveEditedImageAs: (path: string): Promise<string | { error: string } | null> => ipcRenderer.invoke("lucid:saveEditedImageAs", path),
  // P-NETWL.1 (ADR-0106): OS-encrypted credential vault (safeStorage). Store/list/delete only; a plaintext
  // secret never comes back to the renderer (decrypt is main-process-only).
  credStore: (input: { ref?: string; kind: string; secret: string; label?: string; host?: string }) => ipcRenderer.invoke("lucid:credStore", input),
  credStoreFile: (input: { kind: string; label?: string; expiresAt?: number; rotationIntervalDays?: number }) => ipcRenderer.invoke("lucid:credStoreFile", input),
  credRotate: (input: { ref: string; secret: string; expiresAt?: number }) => ipcRenderer.invoke("lucid:credRotate", input),
  credRotateFile: (input: { ref: string }) => ipcRenderer.invoke("lucid:credRotateFile", input),
  credList: () => ipcRenderer.invoke("lucid:credList"),
  credDelete: (ref: string) => ipcRenderer.invoke("lucid:credDelete", ref),
  credEncryptionAvailable: (): Promise<boolean> => ipcRenderer.invoke("lucid:credEncryptionAvailable"),
  // P-KGBIO.1 (ADR-0454): Windows Hello / Touch ID unlock of the knowledge graph. Main holds the key path;
  // the renderer only ever sees status and { ok, code, error }.
  kgDeviceStatus: () => ipcRenderer.invoke("lucid:kgDeviceStatus"),
  kgDeviceEnroll: (input: { passphrase: string; autoUnlock?: boolean; companion?: boolean }) => ipcRenderer.invoke("lucid:kgDeviceEnroll", input),
  kgDeviceUnlock: () => ipcRenderer.invoke("lucid:kgDeviceUnlock"),
  kgDeviceAuto: (on: boolean): Promise<boolean> => ipcRenderer.invoke("lucid:kgDeviceAuto", on),
  kgDeviceForget: (): Promise<boolean> => ipcRenderer.invoke("lucid:kgDeviceForget"),
  onKgDeviceUnlocked: (cb: (r: { ok: boolean; code?: string; error?: string; label?: string | null }) => void): void => { ipcRenderer.on("lucid:kgDeviceUnlocked", (_e, r) => cb(r)); },
  // P-PREVIEW.1 (ADR-0096): capture the preview region of the window → PNG data URL (main uses capturePage).
  capturePreview: (rect: { x: number; y: number; width: number; height: number }): Promise<string | null> => ipcRenderer.invoke("lucid:capturePreview", rect),
  // Open an external http(s) URL in the OS default browser (OAuth sign-in) — reliable path that doesn't
  // depend on the renderer's window.open reaching setWindowOpenHandler.
  openExternal: (url: string): Promise<boolean> => ipcRenderer.invoke("lucid:openExternal", url),
  // P-PREVIEW.MUTE1 (ADR-0861): the Preview panel's mute, for the frames the renderer cannot reach (plugin apps, sites).
  mutePreview: (on: boolean): Promise<void> => ipcRenderer.invoke("lucid:mutePreview", on),
  // P-RS-WINDOW.1 (ADR-0543): open (or bring forward) the Remote Spokes admin window at a freshly minted panel URL.
  openRemoteSpokesAdmin: (url: string): Promise<boolean> => ipcRenderer.invoke("lucid:openRemoteSpokesAdmin", url),
  revealPath: (path: string): Promise<boolean> => ipcRenderer.invoke("lucid:revealPath", path),
  // P-FSREVEAL.1 (ADR-0212): reveal a file highlighted in its parent folder (native file manager).
  showInFolder: (path: string): Promise<boolean> => ipcRenderer.invoke("lucid:showInFolder", path),
  // P-LOCAL.3 polish: restart the app so a freshly-spawned omp picks up new/changed local providers.
  relaunch: (): Promise<void> => ipcRenderer.invoke("lucid:relaunch"),
  // P-RECOVER.1 (ADR-0385): restart ONLY the engine when the window has lost it. Main refuses while the
  // engine answers its nonce health check ("engine-healthy") and allows one restart a minute ("rate-limited").
  // On ok:true the renderer reloads the window.
  restartEngine: (): Promise<{ ok: boolean; reason: string; incidentId?: string }> => ipcRenderer.invoke("lucid:engineRestart"),
  // P-VIZ.GPU1 (ADR-0651): read-only GPU facts for the quality tier (feature status, PCI ids, GL strings), or null.
  gpuInfo: (): Promise<unknown> => ipcRenderer.invoke("lucid:gpuInfo"),
  // P-KGMARKET.4 (ADR-0206): the OS forwards the lucid://auth?token=... deep link (after hosted marketplace
  // sign-in) to the main process, which relays it here for market_boot.handleAuthCallback.
  onAuthCallback: (cb: (url: string) => void): void => { ipcRenderer.on("lucid:authCallback", (_e, url: string) => cb(url)); },
  // P-ATTN.1 (ADR-0781): a "Needs you" OS notification was clicked; main focused the window, the renderer opens the lane.
  onAttentionOpen: (cb: (laneId: string) => void): void => { ipcRenderer.on("lucid:attentionOpen", (_e, laneId: unknown) => { if (typeof laneId === "string") cb(laneId); }); },
  // P-UPDATE.1 (ADR-0741): the in-app update card. Main sends each card state (null hides it) and short notices; the
  // card hands back the chosen index; About asks for a check now.
  onUpdateCard: (cb: (s: unknown) => void): void => { ipcRenderer.on("lucid:updateCard", (_e, s) => cb(s)); },
  onUpdateNotice: (cb: (text: string) => void): void => { ipcRenderer.on("lucid:updateNotice", (_e, t: string) => cb(t)); },
  updateChoice: (i: number): void => ipcRenderer.send("lucid:updateChoice", i),
  checkForUpdates: (): Promise<void> => ipcRenderer.invoke("lucid:checkForUpdates"),
  canCheckForUpdates: (): Promise<boolean> => ipcRenderer.invoke("lucid:canCheckForUpdates"),
  win: {
    minimize: () => ipcRenderer.send("lucid:win", "minimize"),
    toggleMaximize: () => ipcRenderer.send("lucid:win", "toggleMaximize"),
    close: () => ipcRenderer.send("lucid:win", "close"),
  },
});
