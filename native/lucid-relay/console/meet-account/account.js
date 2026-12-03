// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

/* Lucid Meet password sign-in: one page for /meet/join (accept an invite: choose a username
 * and a password, or set a new password) and /meet/signin (sign in on the web and get a code
 * to paste into Lucid Meet). The invite token comes from the URL fragment (#t=...), which
 * browsers never send to a server. No inline script (the CSP allows only this file); every
 * value from the server is shown as text. */
"use strict";

(() => {
  const $ = (id) => document.getElementById(id);
  const SECTIONS = ["join", "join-done", "signin", "signin-done", "connect", "connect-done"];
  const USERNAME = /^[a-z0-9][a-z0-9._-]{2,31}$/;
  const DEVICES = { computer: "your computer", iphone: "your iPhone", android: "your Android phone" };

  function show(id, title) {
    $("loading").hidden = true;
    SECTIONS.forEach((s) => { $(s).hidden = s !== id; });
    if (title) {
      $("title").textContent = title;
      document.title = `${title} | Lucid Meet`;
    }
  }

  function strong(text) {
    const b = document.createElement("strong");
    b.textContent = text;
    return b;
  }

  // One message area (role alert): errors stay until the next action.
  function say(text) {
    const m = $("message");
    m.textContent = text || "";
    m.hidden = !text;
  }

  // A field the page refuses: marked invalid and tied to the message (which says why), with focus on it, until the
  // person changes it (WCAG 3.3.1). Returns the error for busy() to show.
  function refuse(input, text) {
    const ids = (input.getAttribute("aria-describedby") || "").split(" ").filter(Boolean);
    if (!ids.includes("message")) input.setAttribute("aria-describedby", ids.concat("message").join(" "));
    input.setAttribute("aria-invalid", "true");
    input.addEventListener("input", () => {
      input.removeAttribute("aria-invalid");
      const left = (input.getAttribute("aria-describedby") || "").split(" ").filter((x) => x && x !== "message");
      if (left.length) input.setAttribute("aria-describedby", left.join(" "));
      else input.removeAttribute("aria-describedby");
    }, { once: true });
    input.focus();
    return new Error(text);
  }

  async function post(path, body) {
    let resp;
    try {
      resp = await fetch(path, {
        method: "POST", headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body), credentials: "omit", cache: "no-store", redirect: "error",
      });
    } catch (e) {
      const err = new Error("The server cannot be reached. Check your internet connection and try again.");
      err.network = true;
      throw err;
    }
    let data = {};
    try { data = await resp.json(); } catch (e) { data = {}; }
    if (!resp.ok) {
      const err = new Error(data.error || `Something went wrong (the server answered ${resp.status}). Try again in a few minutes.`);
      err.status = resp.status;
      // IC-1 6.3, 6.4: the account signs in with the organization now
      err.useSso = data.use_sso === true;
      throw err;
    }
    return data;
  }

  // A submit button refuses clicks while its request runs.
  async function busy(button, fn) {
    if (button.disabled) return;
    button.disabled = true;
    button.setAttribute("aria-busy", "true");
    say("");
    try { await fn(); } catch (e) { say(e.message || "Something went wrong."); } finally {
      button.disabled = false;
      button.removeAttribute("aria-busy");
    }
  }

  function day(ts) {
    const d = typeof ts === "number" ? new Date(ts * 1000) : new Date(ts);
    return isNaN(d.getTime()) ? "" : d.toLocaleString();
  }

  // ---- accept an invite -------------------------------------------------------------------
  function joinToken() {
    // the fragment stays in the address bar so a reload still works; it is never sent
    return new URLSearchParams(location.hash.replace(/^#/, "")).get("t") || "";
  }

  // The rules the server checks too; here they only explain early.
  function passwordProblem(password, username, email) {
    if (password.length < 12) return "The password needs at least 12 characters.";
    if (password.length > 256) return "The password can have 256 characters at most.";
    const low = password.toLowerCase();
    const local = (email || "").split("@")[0].toLowerCase();
    for (const part of [username.toLowerCase(), local]) {
      if (part && (low === part || (part.length >= 3 && low.includes(part)))) {
        return "The password must not contain your username or your email address.";
      }
    }
    return "";
  }

  async function startJoin() {
    const token = joinToken();
    show("join", "Welcome to Lucid Meet");
    $("join-form").hidden = true;
    if (!token) {
      say("This link is incomplete. Open the link from your invitation email again, or ask your administrator for a new one.");
      return;
    }
    let info;
    try {
      info = await post("/meet/api/join/info", { token });
    } catch (e) {
      say(e.message);
      return;
    }
    const first = String(info.name || "").split(/\s+/)[0] || "there";
    const user = $("join-username");
    if (info.reset) {
      show("join", "Set a new password");
      $("join-who").textContent = `Hi ${first}. Choose a new password for your Lucid Meet account. Your username stays ${info.username_suggestion}.`;
      user.value = info.username_suggestion || "";
      user.readOnly = true;
      $("join-submit").textContent = "Save my new password";
    } else {
      $("join-who").textContent = `Hi ${first} (${info.email}). Choose the username and password you will sign in to Lucid Meet with.`;
      user.value = info.username_suggestion || "";
    }
    $("join-form").hidden = false;
    (info.reset ? $("join-password") : user).focus();

    $("join-show").addEventListener("change", () => {
      const type = $("join-show").checked ? "text" : "password";
      $("join-password").type = type;
      $("join-confirm").type = type;
    });
    $("join-form").addEventListener("submit", (ev) => {
      ev.preventDefault();
      busy($("join-submit"), async () => {
        const username = user.value.trim().toLowerCase();
        const password = $("join-password").value;
        if (!USERNAME.test(username)) {
          throw refuse(user, "Choose a username of 3 to 32 lower-case letters, digits, dots, dashes or underscores, starting with a letter or a digit.");
        }
        const problem = passwordProblem(password, username, info.email);
        if (problem) throw refuse($("join-password"), problem);
        if (password !== $("join-confirm").value) throw refuse($("join-confirm"), "The two passwords are not the same.");
        const out = await post("/meet/api/join", { token, username, password });
        $("join-password").value = "";
        $("join-confirm").value = "";
        joinDone(out, info.reset);
      });
    });
  }

  function joinDone(out, reset) {
    show("join-done", reset ? "Your new password is set" : "Your account is ready");
    $("done-lede").textContent = reset
      ? `Sign in to Lucid Meet as ${out.username} with your new password.`
      : `Welcome, ${String(out.name || "").split(/\s+/)[0] || out.username}. Here is how to set up Lucid Meet.`;
    $("done-org").textContent = out.org;
    $("done-username").textContent = out.username;
    $("done-open").href = `lucidmeet://signin?o=${encodeURIComponent(out.org)}&u=${encodeURIComponent(out.username)}`;
    $("title").focus();
  }

  // ---- sign in on the web -----------------------------------------------------------------
  function startSignin() {
    show("signin", "Sign in to Lucid Meet");
    // The phone this page is open on is the likely target; the person can still choose another.
    const ua = navigator.userAgent || "";
    const guess = /Android/i.test(ua) ? "android" : /iPhone|iPod/i.test(ua) ? "iphone" : "";
    const radio = guess && document.querySelector(`input[name="platform"][value="${guess}"]`);
    if (radio) radio.checked = true;
    $("signin-username").focus();
    // IC-1 4.6: during an open cutover the page links to the connect page
    post("/meet/api/connect/info", {}).then((info) => {
      const first = info && info.open && (info.providers || [])[0];
      if (!first) return;
      $("signin-connect-link").textContent = `Connect your ${first.label} account`;
      $("signin-connect").hidden = false;
    }).catch(() => {});
    $("signin-form").addEventListener("submit", (ev) => {
      ev.preventDefault();
      busy($("signin-submit"), async () => {
        const checked = document.querySelector('input[name="platform"]:checked');
        const platform = checked ? checked.value : "computer";
        try {
          const out = await post("/meet/api/signin", {
            username: $("signin-username").value.trim(),
            password: $("signin-password").value,
            platform, label: "",
          });
          signinDone(out, platform);
        } catch (e) {
          // IC-1 4.4, 6.4: the sentence replaces the form; this account signs in with the organization now
          if (e.useSso) $("signin-form").hidden = true;
          throw e;
        } finally {
          $("signin-password").value = "";
        }
      });
    });
    $("copy").addEventListener("click", async () => {
      const code = $("code");
      try {
        await navigator.clipboard.writeText(code.value);
        $("copy").textContent = "Copied";
        // The button's words change for the eye; the status line says it for a screen reader (WCAG 4.1.3).
        $("copied").textContent = "";
        $("copied").textContent = "The code is copied.";
        setTimeout(() => { $("copy").textContent = "Copy the code"; }, 2000);
      } catch (e) {
        code.focus();
        code.select();
        say("Copying did not work here. The code is selected: copy it with your keyboard or the menu.");
      }
    });
    $("again").addEventListener("click", () => {
      $("code").value = "";
      $("copied").textContent = "";
      say("");
      show("signin", "Sign in to Lucid Meet");
      $("signin-password").focus();
    });
  }

  function signinDone(out, platform) {
    show("signin-done", "Your code is ready");
    const device = DEVICES[platform] || "your device";
    $("code-lede").textContent = `Signed in as ${out.name}. This code sets up Lucid Meet on ${device}. It works once, on one device.`;
    $("code").value = out.code;
    $("code-device").textContent = device;
    const phone = platform === "iphone" || platform === "android";
    $("code-step").replaceChildren(...(phone
      ? ["Under ", strong("Or use an invite"), ", choose ", strong("Paste invite code"), "."]
      : ["Paste the code into the invite code box under ", strong("Or join with an invite code or file"), "."]));
    $("code-last").replaceChildren("Choose ", strong(phone ? "Join Lucid Meet" : "Join"), ".");
    $("code-approval").textContent = out.approval === "auto"
      ? "Lucid Meet then sets itself up. No one needs to approve it."
      : "An administrator then approves this device. Until then Lucid Meet shows \"Waiting for an administrator to approve this device\".";
    const until = day(out.expires);
    $("code-expires").textContent = until ? `Use the code before ${until}. Sign in again for another device.` : "";
    $("copy").textContent = "Copy the code";
    $("title").focus();
  }

  // ---- connect a password account to the organization's sign-in (IC-1 section 4.6) -------------
  // Email and provider, a non-extractable WebCrypto P-256 key, begin at the SSO service, top-level navigation to the
  // identity provider and back here (#req=...), then the current password for a proof from this console, submitted
  // to the SSO service with the key. The page enrolls no device. The password stays in memory for one call only;
  // the key and the request wait in this browser's IndexedDB across the trip to the identity provider.
  const enc = new TextEncoder();
  const TOO_LONG = "This connection took too long. Start again.";
  const SSO_DOWN = "Lucid cannot reach your organization's sign-in service. Try again in a few minutes.";
  const CONSOLE_DOWN = "Lucid cannot check your password right now. Try again in a few minutes.";
  const ADMIN_WAIT = "Connecting an administrator's account needs another administrator. It waits for their approval.";

  // lp(...): each field as a 4-byte big-endian length and its bytes (strings as UTF-8).
  function lp(...fields) {
    const parts = fields.map((f) => (f instanceof Uint8Array ? f : enc.encode(String(f))));
    const out = new Uint8Array(parts.reduce((n, p) => n + 4 + p.length, 0));
    const view = new DataView(out.buffer);
    let at = 0;
    for (const p of parts) {
      view.setUint32(at, p.length);
      out.set(p, at + 4);
      at += 4 + p.length;
    }
    return out;
  }

  function u64(n) {
    const b = new Uint8Array(8);
    new DataView(b.buffer).setBigUint64(0, BigInt(n));
    return b;
  }

  function b64(bytes) {
    let s = "";
    bytes.forEach((x) => { s += String.fromCharCode(x); });
    return btoa(s);
  }

  const b64url = (bytes) => b64(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  const sha256 = async (bytes) => new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  const nowSecs = () => Math.floor(Date.now() / 1000);
  const pause = (ms) => new Promise((r) => { setTimeout(r, ms); });

  // WebCrypto signs P-256 as r||s; the SSO service reads DER.
  function derSig(raw) {
    const int = (b) => {
      let i = 0;
      while (i < b.length - 1 && b[i] === 0) i += 1;
      const v = b[i] & 0x80 ? [0, ...b.slice(i)] : [...b.slice(i)];
      return [0x02, v.length, ...v];
    };
    const body = [...int(raw.slice(0, 32)), ...int(raw.slice(32))];
    return Uint8Array.from([0x30, body.length, ...body]);
  }

  async function signWith(key, bytes) {
    const raw = new Uint8Array(await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, bytes));
    return b64(derSig(raw));
  }

  function store(mode, fn) {
    return new Promise((resolve, reject) => {
      const open = indexedDB.open("lucid-meet-connect", 1);
      open.onupgradeneeded = () => open.result.createObjectStore("merge");
      open.onerror = () => reject(open.error);
      open.onsuccess = () => {
        const tx = open.result.transaction("merge", mode);
        const r = fn(tx.objectStore("merge"));
        tx.oncomplete = () => { open.result.close(); resolve(r.result); };
        tx.onerror = () => reject(tx.error);
      };
    });
  }
  const saveMerge = (m) => store("readwrite", (s) => s.put(m, "current"));
  const loadMerge = () => store("readonly", (s) => s.get("current"));
  const dropMerge = () => store("readwrite", (s) => s.delete("current")).catch(() => {});

  async function sso(base, path, init) {
    let resp;
    try {
      resp = await fetch(base + path, Object.assign({ credentials: "omit", cache: "no-store", redirect: "error" }, init || {}));
    } catch (e) {
      throw new Error(SSO_DOWN);
    }
    let data = {};
    try { data = await resp.json(); } catch (e) { data = {}; }
    if (!resp.ok) throw new Error(data.error || data.reason || SSO_DOWN);
    return data;
  }

  const ssoPost = (base, path, body) => sso(base, path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });

  async function mergeStatus(m) {
    const ts = nowSecs();
    const proof = await signWith(m.key, lp("lucid-meet-sso-status-v1", m.req, u64(ts)));
    return sso(m.sso, `/v1/sso/status?req=${encodeURIComponent(m.req)}&ts=${ts}&proof=${encodeURIComponent(proof)}`);
  }

  function connectDone(m) {
    dropMerge();
    show("connect-done", "Your account is connected");
    $("connect-done-lede").textContent = `Connected. Open Lucid Meet on each of your devices and choose Sign in with ${m.label}.`;
    $("title").focus();
  }

  // After the identity provider: the ticket, the password, the proof, the submit, then the state until it settles.
  async function finishConnect(m) {
    show("connect", `Connect your ${m.label} account`);
    const req = new URLSearchParams(location.hash.replace(/^#/, "")).get("req");
    history.replaceState(null, "", "/meet/connect");
    if (req !== m.req) {
      await dropMerge();
      say(TOO_LONG);
      return;
    }
    let st;
    try { st = await mergeStatus(m); } catch (e) { say(e.message); return; }
    if (st.state === "connected") return connectDone(m);
    if (st.state !== "needs_password" || !st.merge_ticket) {
      await dropMerge();
      say(st.reason || TOO_LONG);
      return;
    }
    $("connect-lede").textContent = `You signed in with ${m.name}. Enter your current Lucid password to connect ${m.email}.`;
    $("connect-email").value = m.email;
    $("connect-email").readOnly = true;
    $("connect-providers").hidden = true;
    $("connect-password-label").textContent = "Your current Lucid password";
    $("connect-form").hidden = false;
    $("connect-password").focus();
    $("connect-form").addEventListener("submit", (ev) => {
      ev.preventDefault();
      busy($("connect-submit"), async () => {
        let out;
        try {
          out = await post("/meet/api/merge/proof", { username: m.email, password: $("connect-password").value, ticket: st.merge_ticket });
        } catch (e) {
          throw new Error(e.network ? CONSOLE_DOWN : e.message);
        } finally {
          $("connect-password").value = "";
        }
        $("connect-form").hidden = true;
        $("connect-status").textContent = "Connecting your account...";
        const ts = nowSecs();
        const proof = await signWith(m.key, lp("lucid-meet-merge-submit-v1", m.req, out.password_proof_sha256, u64(ts)));
        let r = await ssoPost(m.sso, "/v1/sso/merge/password", { req: m.req, password_proof: out.password_proof, ts, proof });
        for (;;) {
          if (r.state === "connected" || r.state === "bound") return connectDone(m);
          if (r.state === "refused") {
            await dropMerge();
            $("connect-status").textContent = "";
            throw new Error(r.reason || TOO_LONG);
          }
          if (r.state === "waiting") $("connect-status").textContent = ADMIN_WAIT;
          await pause(r.state === "waiting" ? 5000 : 2000);
          r = await mergeStatus(m);
        }
      });
    });
  }

  async function startConnect() {
    show("connect", "Connect your account");
    $("connect-form").hidden = true;
    const saved = /(?:^|[#&])req=/.test(location.hash) ? await loadMerge().catch(() => null) : null;
    if (saved) return finishConnect(saved);
    let info;
    try { info = await post("/meet/api/connect/info", {}); } catch (e) { say(e.message); return; }
    const providers = (info && info.open && info.providers) || [];
    if (!providers.length) {
      say("This organization is not moving to a new sign-in right now.");
      return;
    }
    const label = providers[0].label;
    const names = [...new Set(providers.map((p) => p.name))].join(" or ");
    show("connect", `Connect your ${label} account`);
    $("connect-lede").textContent = `Sign in with ${names}, then enter your current Lucid password. Your Lucid address, chats and devices stay the same.`;
    $("connect-password").hidden = true;
    $("connect-password-label").hidden = true;
    const box = $("connect-providers");
    providers.forEach((p, i) => {
      const input = document.createElement("input");
      input.type = "radio";
      input.name = "provider";
      input.value = String(i);
      input.checked = i === 0;
      const row = document.createElement("label");
      row.className = "check";
      row.append(input, " ", providers.length > 1 && new Set(providers.map((x) => x.label)).size > 1 ? `${p.name} (${p.label})` : p.name);
      box.append(row);
    });
    $("connect-form").hidden = false;
    $("connect-email").focus();
    $("connect-cancel").addEventListener("click", () => { dropMerge(); location.assign("/meet/signin"); });
    $("connect-form").addEventListener("submit", (ev) => {
      ev.preventDefault();
      busy($("connect-submit"), async () => {
        const email = $("connect-email").value.trim().toLowerCase();
        if (!/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(email)) {
          $("connect-email").focus();
          throw new Error("Enter your Lucid address, the email you sign in to Lucid Meet with.");
        }
        const checked = document.querySelector('input[name="provider"]:checked');
        const p = providers[Number(checked ? checked.value : 0)];
        const pair = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, false, ["sign"]);
        const spki = new Uint8Array(await crypto.subtle.exportKey("spki", pair.publicKey));
        const holder = "key:" + b64url(await sha256(spki));
        const ts = nowSecs();
        const proof = await signWith(pair.privateKey, lp("lucid-meet-merge-begin-v1", holder, p.org, p.provider, email, u64(ts)));
        const out = await ssoPost(p.sso_url, "/v1/sso/begin", {
          purpose: "merge", org: p.org, provider: p.provider, principal: email, merge_key: b64url(spki),
          done_uri: "web:" + location.origin, ts, proof,
        });
        if (!/^https:\/\//.test(String(out.url || ""))) throw new Error(SSO_DOWN);
        await saveMerge({ key: pair.privateKey, req: out.req, sso: p.sso_url, org: p.org, provider: p.provider, name: p.name, label: p.label, email });
        // top-level navigation to the identity provider (form-action stays 'self')
        location.assign(out.url);
      });
    });
  }

  // ---- the organization's brand (contract TH-1 section 5) ---------------------------------
  // The standard Lucid theme shows until the brand answers, and stays on any failure; joining never waits for it.
  // Colors go through the CSSOM (allowed by style-src 'self'); every text from the server is set as text.
  const COLOR = /^#[0-9a-f]{6}$/;
  const LIGHT = "(prefers-color-scheme: light)";

  // `hex` moved `share` of the way toward white or black.
  function mix(hex, toward, share) {
    const n = parseInt(hex.slice(1), 16);
    const end = toward === "white" ? 255 : 0;
    return "#" + [n >> 16, (n >> 8) & 255, n & 255]
      .map((v) => Math.round(v + (end - v) * share).toString(16).padStart(2, "0")).join("");
  }

  function applyBrand(b) {
    if (!b || typeof b !== "object" || !COLOR.test(b.accent) || !COLOR.test(b.onAccent)) return;
    const root = document.documentElement;
    const forced = b.mode === "dark" || b.mode === "light";
    if (forced) root.dataset.mode = b.mode;
    const light = () => (forced ? b.mode === "light" : matchMedia(LIGHT).matches);
    const paint = () => {
      root.style.setProperty("--accent", b.accent);
      root.style.setProperty("--accent-2", mix(b.accent, light() ? "black" : "white", 0.15));
      root.style.setProperty("--on-accent", b.onAccent);
    };
    paint();
    if (!forced) matchMedia(LIGHT).addEventListener("change", paint);
    const name = typeof b.name === "string" ? b.name : "";
    if (name) $("topTitle").textContent = name;
    if (typeof b.logo === "string" && b.logo.startsWith("/meet/brand/logo?v=")) {
      // the pi mark stays until the logo has loaded, and for good if it does not
      const img = document.createElement("img");
      img.className = "mark";
      // The organization's name is the text right beside the logo, so the logo itself is not read twice (WCAG 1.1.1).
      img.alt = "";
      img.addEventListener("load", () => {
        img.id = "topMark";
        $("topMark").replaceWith(img);
      });
      img.src = b.logo;
    }
    if (typeof b.welcome === "string" && b.welcome) {
      $("joinLead").textContent = b.welcome;
      $("joinLead").hidden = false;
    }
    if (typeof b.support === "string" && /^(https:\/\/|mailto:)/.test(b.support)) {
      $("brandHelp").href = b.support;
      $("brandHelp").hidden = false;
    }
  }

  async function loadBrand() {
    try {
      const resp = await fetch("/meet/api/brand", { credentials: "omit", cache: "no-cache", redirect: "error" });
      if (!resp.ok) return;
      const data = await resp.json();
      applyBrand(data && data.brand);
    } catch (e) {
      // the standard theme stays
    }
  }

  document.addEventListener("DOMContentLoaded", () => {
    loadBrand();
    const path = location.pathname.replace(/\/+$/, "");
    if (path === "/meet/join") startJoin();
    else if (path === "/meet/connect") startConnect();
    else startSignin();
  });
})();
