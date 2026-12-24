// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// What the old window gets in place of Electron's preload (window.lucid). The host puts this text in front of the
// page's own scripts, in the page's own document only, called with SETTINGS = { token, ticket, openAt, calls }.
// `ticket` goes with every message to the host, which takes no other. A function the app does not answer is left out,
// so the page falls back as it does in a browser.
(({ token, ticket, openAt, calls }) => {
  const post = (m) => window.ipc.postMessage(JSON.stringify({ ...m, ticket }));
  const waiting = new Map();
  let asked = 0;
  const ask = (name, arg) => new Promise((done) => { waiting.set(++asked, done); post({ call: asked, name, arg: arg ?? null }); });
  const tells = { open: () => {}, leave: () => ({}) };
  const heard = {
    answer: ([id, value]) => { waiting.get(id)?.(value); waiting.delete(id); },
    open: (place) => tells.open(place),
    // The page only says what would be lost: the user may still stay, so nothing ends here.
    leave: () => post({ leave: tells.leave() }),
    // On macOS the requests of a closed view stay for seconds and hold up the next one, so they end first.
    end: () => window.stop(),
  };
  /*TRIAL*/
  // What the app says: the answer to a call, another place to open, or that it is about to close the window.
  Object.defineProperty(window, "lucidWindow", { value: (m) => { for (const what of Object.keys(m)) heard[what]?.(m[what]); } });

  // Only this document may give a frame an address: it says so to the host first, and the host refuses the rest.
  const absolute = (url) => { try { return new URL(url, document.baseURI).href; } catch { return null; } };
  const src = Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype, "src");
  const announce = (url) => { const u = absolute(url); if (u) post({ frame: u }); };
  Object.defineProperty(HTMLIFrameElement.prototype, "src", { ...src, set(url) { announce(String(url)); src.set.call(this, url); } });
  const setAttribute = Element.prototype.setAttribute;
  HTMLIFrameElement.prototype.setAttribute = function (name, value) {
    if (String(name).toLowerCase() === "src") announce(String(value));
    return setAttribute.call(this, name, value);
  };

  // A web view asks for a download as if the window went there, so it is announced the same way.
  const saves = (a) => { if (a?.href && a.hasAttribute("download")) post({ download: a.href }); };
  document.addEventListener("click", (e) => saves(e.target?.closest?.("a[download]")), true);
  const click = HTMLElement.prototype.click;
  HTMLAnchorElement.prototype.click = function () { if (!this.isConnected) saves(this); return click.call(this); };

  const hex = () => [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");
  const register = window.fetch.bind(window);
  // F6 hands the keyboard to the app's bar above the page, whatever in the page has it.
  document.addEventListener("keydown", (e) => { if (e.key === "F6" && !e.ctrlKey && !e.altKey && !e.metaKey) { e.preventDefault(); post({ window: "bar" }); } }, true);
  const win = Object.freeze({ minimize: () => post({ window: "minimize" }), toggleMaximize: () => post({ window: "maximize" }), close: () => post({ window: "close" }) });
  Object.defineProperty(window, "lucid", { value: Object.freeze({
    isElectron: true,
    token: () => token,
    setZoom: (factor) => post({ zoom: Number(factor) }),
    // The page's "Relaunch" and "Restart now" buttons: the app asks about unsaved work, then starts again.
    relaunch: () => { post({ window: "relaunch" }); return Promise.resolve(); },
    ...Object.fromEntries(calls.map((name) => [name, (arg) => ask(name, arg)])),
    win,
    companion: Object.freeze({
      openAt,
      on: (what, tell) => { tells[what] = tell; },
      frameTicket: (address) => {
        const t = hex();
        void register("/api/frame-ticket", { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify({ ticket: t, address }) });
        return t;
      },
    }),
  }) });
})(SETTINGS);
