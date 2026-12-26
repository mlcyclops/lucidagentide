// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/browser_snapshot.ts` (P-JEV.4, ADR-0379): the page-side scripts of the Jev browser
//! policy, a port of browser-use/jev-ultrafast `snapshot.js` (MIT), and the shape of what they return.
//!
//! The scripts are JavaScript the agent window evaluates in an isolated world, so the page's own scripts
//! cannot reach the element cache they keep. Node identities are integers minted there; the model picks an
//! offered index and never emits a selector, a coordinate or code. Values embedded in a script are JSON
//! literals with U+2028 and U+2029 escaped, so a page label cannot break out of one.

use std::borrow::Cow;
use std::fmt;

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::js::number;

/// The isolated-world id of the policy scripts.
pub const BROWSER_POLICY_WORLD: u32 = 1187;
/// Most candidates one snapshot keeps; the rest are counted in `omitted_actions` and cannot be chosen.
pub const MAX_ACTIONS: usize = 250;

// `250` in the script is `MAX_ACTIONS`.
macro_rules! snapshot_js {
    () => {
        r#"(() => {
  if (!document.body) return null;
  const cache = globalThis.__lucidJev ||= { ids: new WeakMap(), nodes: new Map(), next: 1 };
  const identity = (e) => {
    if (!cache.ids.has(e)) cache.ids.set(e, cache.next++);
    const id = cache.ids.get(e); cache.nodes.set(id, e); return id;
  };
  for (const [id, e] of cache.nodes) if (!e.isConnected) cache.nodes.delete(id);
  const safe = (e) => !['password', 'file', 'hidden'].includes(e.type);
  const visible = (e) => !e.closest('[aria-hidden="true"],[inert]') &&
    e.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
  const name = (e, seen = new Set()) => {
    if (!e || seen.has(e)) return '';
    seen.add(e);
    const referenced = (e.getAttribute('aria-labelledby') || '').split(/\s+/)
      .map((id) => name(document.getElementById(id), seen)).filter(Boolean).join(' ');
    return referenced || e.getAttribute('aria-label') ||
      [...(e.labels || [])].map((l) => name(l, seen)).filter(Boolean).join(' ') ||
      (['button', 'submit', 'reset'].includes(e.type) ? e.value : '') || e.getAttribute('alt') ||
      (e.tagName === 'INPUT' ? '' : [...e.childNodes].map((n) => n.nodeType === 3 ? n.textContent :
        n.nodeType === 1 && n.getAttribute('aria-hidden') !== 'true' ? name(n, seen) : '').join(' ').trim()) ||
      e.getAttribute('title') || e.getAttribute('placeholder') || '';
  };
  const roles = ['button', 'link', 'checkbox', 'radio', 'switch', 'tab', 'menuitem', 'menuitemradio',
    'option', 'gridcell', 'combobox', 'textbox', 'searchbox', 'spinbutton'];
  const selector = 'a[href],button,input,textarea,select,summary,[contenteditable="true"],' +
    roles.map((role) => '[role="' + role + '"]').join(',');
  const role = (e) => {
    const explicit = e.getAttribute('role');
    if (roles.includes(explicit)) return explicit;
    if (e.tagName === 'BUTTON' || e.tagName === 'SUMMARY') return 'button';
    if (e.tagName === 'A') return 'link';
    if (e.tagName === 'SELECT') return 'combobox';
    if (e.tagName === 'TEXTAREA' || e.isContentEditable) return 'textbox';
    if (e.tagName === 'INPUT') {
      if (['checkbox', 'radio'].includes(e.type)) return e.type;
      if (['button', 'submit', 'reset', 'image'].includes(e.type)) return 'button';
      if (e.type === 'search') return 'searchbox';
      if (e.type === 'number') return 'spinbutton';
      if (['text', 'email', 'url', 'tel'].includes(e.type)) return 'textbox';
    }
    return null;
  };
  cache.pageKey = () => [performance.timeOrigin, location.href, scrollX, scrollY, innerWidth, innerHeight,
    [...document.querySelectorAll('input,textarea,select')].filter(safe)
      .map((e) => [identity(e), e.value, e.checked, e.selectedIndex, e.disabled, e.readOnly])];
  cache.guard = (e) => {
    if (!e?.isConnected || !visible(e)) return null;
    const scope = e.closest('form,dialog,[role="dialog"],article,li,tr,[role="row"]') || e.parentElement;
    return [identity(e), role(e), name(e), e.value ?? null, e.checked ?? null, e.selectedIndex ?? null,
      e.readOnly ?? null, e.matches(':disabled'), e.getAttribute('aria-disabled'),
      e.getAttribute('aria-expanded'), e.getAttribute('aria-checked'), e.getAttribute('aria-selected'),
      e.getAttribute('href'), scope?.innerText?.slice(0, 6000) || ''];
  };
  const actions = [];
  for (const e of document.querySelectorAll(selector)) {
    if (!safe(e) || !visible(e) || e.matches(':disabled') || e.closest('[aria-disabled="true"]')) continue;
    const r = e.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2, rname = role(e);
    if (!rname || r.width <= 0 || r.height <= 0 || x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) continue;
    if (rname === 'gridcell' && e.querySelector('button,[role="button"]')) continue;
    const base = { node: identity(e), role: rname, label: name(e) || rname };
    for (const key of ['checked', 'selected', 'expanded']) {
      const value = e.getAttribute('aria-' + key);
      if (value !== null) base[key] = value;
    }
    if (['checkbox', 'radio'].includes(e.type)) base.checked = String(e.checked);
    if (e.tagName === 'SELECT') {
      for (const o of e.options) if (!o.selected && !o.disabled && !o.closest('optgroup[disabled]'))
        actions.push({ ...base, kind: 'select', value: o.value,
          current_value: [...e.selectedOptions].map((s) => s.label).join(', '), label: base.label + ' -> ' + o.label });
    } else {
      const editable = !e.readOnly && e.getAttribute('aria-readonly') !== 'true' &&
        (['textbox', 'searchbox', 'spinbutton'].includes(rname) ||
          (rname === 'combobox' && ['INPUT', 'TEXTAREA'].includes(e.tagName)));
      const value = 'value' in e ? String(e.value) :
        e.isContentEditable || rname === 'combobox' ? e.innerText.trim() : '';
      actions.push({ ...base, kind: editable ? 'fill' : 'click', value });
      if (editable) actions.push({ ...base, kind: 'click', value, label: 'Open ' + base.label });
    }
  }
  const words = [], walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const range = document.createRange(); let node, length = 0;
  while ((node = walker.nextNode()) && length < 6000) {
    const value = node.textContent.trim(), parent = node.parentElement;
    if (!value || !parent || parent.closest('script,style,noscript,template') || !visible(parent)) continue;
    range.selectNodeContents(node); const r = range.getBoundingClientRect();
    if (r.width > 0 && r.height > 0 && r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth) {
      words.push(value); length += value.length;
    }
  }
  const text = words.join('\n').slice(0, 6000), height = document.documentElement.scrollHeight;
  const page_key = cache.pageKey(), guards = {};
  for (const a of actions) if (!(a.node in guards)) guards[a.node] = cache.guard(cache.nodes.get(a.node));
  const marker = [performance.timeOrigin, location.href, scrollX, scrollY, innerWidth, innerHeight,
    document.title, text, actions, page_key[6]];
  const omitted_actions = Math.max(0, actions.length - 250);
  actions.splice(250);
  actions.forEach((a, i) => { a.id = 'e' + (i + 1); });
  if (scrollY + innerHeight < height - 2) actions.push({ id: 'scroll_down', kind: 'scroll', label: 'Scroll down', delta: 560 });
  if (scrollY > 0) actions.push({ id: 'scroll_up', kind: 'scroll', label: 'Scroll up', delta: -560 });
  actions.push({ id: 'wait', kind: 'wait', label: 'Wait for the page to update' });
  return { url: location.href, title: document.title, w: innerWidth, h: innerHeight, text,
    scroll: { y: scrollY, height }, actions, marker, page_key, guards, omitted_actions };
})()"#
    };
}

/// Atomic read of the visible controls, their names and values, the visible text and the freshness keys.
/// Evaluates to a [`BrowserPage`] without `fingerprint`, or null while navigating.
pub const SNAPSHOT_JS: &str = snapshot_js!();

/// Marker-only re-read: evaluates to the current semantic marker, or null while navigating.
pub const MARKER_JS: &str = concat!(
    "(() => { const state = ",
    snapshot_js!(),
    "; return state ? state.marker : null; })()"
);

const TARGET_JS_HEAD: &str = r#"((action) => {
    const e = globalThis.__lucidJev?.nodes.get(action.node);
    if (!e?.isConnected || e.matches(':disabled') || e.closest('[aria-disabled="true"],[inert]') ||
        !e.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return null;
    if (action.kind === 'fill' && (e.readOnly || e.getAttribute('aria-readonly') === 'true')) return null;
    const r = e.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2;
    if (!r.width || !r.height || x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) return null;
    if (!e.contains(document.elementFromPoint(x, y))) return null;
    if (action.kind === 'select') {
      if (e.tagName !== 'SELECT' || ![...e.options].some((o) => o.value === action.value &&
          !o.disabled && !o.closest('optgroup[disabled]'))) return null;
      e.value = action.value;
      e.dispatchEvent(new Event('input', { bubbles: true }));
      e.dispatchEvent(new Event('change', { bubbles: true }));
    }
    return { x, y };
  })("#;

const SETTLE_JS_HEAD: &str = r#"((action) => new Promise((resolve) => {
    const field = globalThis.__lucidJev?.nodes.get(action.node);
    const autocomplete = action.kind === 'fill' && field?.getAttribute('role') === 'combobox';
    let frames = 0, stopped = false;
    const finish = () => { stopped = true; resolve(); };
    setTimeout(finish, autocomplete ? 200 : 50);
    const ready = () => {
      if (stopped) return;
      const ids = (field?.getAttribute('aria-controls') || field?.getAttribute('aria-owns') || '')
        .split(/\s+/).filter(Boolean);
      const roots = ids.length ? ids.map((id) => document.getElementById(id)).filter(Boolean) : [document];
      const options = roots.flatMap((root) => [...root.querySelectorAll('[role="option"]')]);
      if (++frames >= 2 && (!autocomplete || options.some((e) => {
        const r = e.getBoundingClientRect();
        return r.width && r.height && r.bottom > 0 && r.top < innerHeight &&
          e.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
      }))) finish();
      else requestAnimationFrame(ready);
    };
    requestAnimationFrame(ready);
  }))("#;

/// What an action does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BrowserActionKind {
    /// Click the node.
    Click,
    /// Type into the node.
    Fill,
    /// Choose one of a select's options.
    Select,
    /// Scroll the window.
    Scroll,
    /// Let the page change.
    Wait,
}

impl BrowserActionKind {
    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::Fill => "fill",
            Self::Select => "select",
            Self::Scroll => "scroll",
            Self::Wait => "wait",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "click" => Self::Click,
            "fill" => Self::Fill,
            "select" => Self::Select,
            "scroll" => Self::Scroll,
            "wait" => Self::Wait,
            _ => return None,
        })
    }
}

/// One executable candidate of a snapshot. `Debug` prints no label or value.
#[derive(Clone, PartialEq, Serialize)]
pub struct BrowserAction {
    /// `e1`, `scroll_down`, `wait`, ...
    pub id: String,
    /// What it does.
    pub kind: BrowserActionKind,
    /// The control's name.
    pub label: String,
    /// The cache identity (click, fill and select only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<i64>,
    /// The control's role.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Click and fill: the field's current text; select: the option's value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Select only: the selected option labels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_value: Option<String>,
    /// `aria-checked`, or a checkbox's state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<String>,
    /// `aria-selected`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    /// `aria-expanded`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expanded: Option<String>,
    /// Scroll only: pixels, negative is up.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "delta")]
    pub delta: Option<f64>,
}

#[expect(
    clippy::ref_option,
    reason = "serde `serialize_with` passes a reference to the field"
)]
fn delta<S: serde::Serializer>(x: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    match x {
        Some(x) => number(x, serializer),
        None => serializer.serialize_none(),
    }
}

impl fmt::Debug for BrowserAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserAction")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("node", &self.node)
            .finish_non_exhaustive()
    }
}

/// An integer a JavaScript number holds exactly, TS `Number.isInteger`.
fn integer(v: &Value) -> Option<i64> {
    let n = v.as_f64()?;
    if n.fract() != 0.0 || n.abs() > 9_007_199_254_740_992.0 {
        return None;
    }
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a whole number no larger than 2^53 converts exactly"
    )]
    let n = n as i64;
    Some(n)
}

impl BrowserAction {
    /// Narrows a queued or snapshot action; anything off-shape is `None`.
    pub fn from_value(v: &Value) -> Option<Self> {
        let kind = v["kind"].as_str().and_then(BrowserActionKind::parse)?;
        let node = integer(&v["node"]);
        let delta = v["delta"].as_f64();
        let targets = matches!(
            kind,
            BrowserActionKind::Click | BrowserActionKind::Fill | BrowserActionKind::Select
        );
        let optional = [
            "role",
            "value",
            "current_value",
            "checked",
            "selected",
            "expanded",
        ];
        if (targets && node.is_none())
            || (kind == BrowserActionKind::Scroll && delta.is_none())
            || !optional
                .iter()
                .all(|k| v[*k].is_null() || v[*k].is_string())
        {
            return None;
        }
        let text = |k: &str| v[k].as_str().map(str::to_owned);
        Some(Self {
            id: v["id"].as_str()?.to_owned(),
            kind,
            label: v["label"].as_str()?.to_owned(),
            node,
            role: text("role"),
            value: text("value"),
            current_value: text("current_value"),
            checked: text("checked"),
            selected: text("selected"),
            expanded: text("expanded"),
            delta,
        })
    }

    /// The node of a click or a select: the two that are re-checked against that node alone.
    fn scoped_node(&self) -> Option<i64> {
        self.node.filter(|_| {
            matches!(
                self.kind,
                BrowserActionKind::Click | BrowserActionKind::Select
            )
        })
    }
}

/// Runtime narrowing of a queued action: the route and the executor both refuse anything else.
pub fn is_browser_action(v: &Value) -> bool {
    BrowserAction::from_value(v).is_some()
}

/// Where the page is scrolled to.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct BrowserScroll {
    /// Pixels from the top.
    #[serde(serialize_with = "number")]
    pub y: f64,
    /// The page's height.
    #[serde(serialize_with = "number")]
    pub height: f64,
}

/// One observation of the agent window. `marker`, `page_key` and `guards` are opaque JSON the freshness
/// checks compare; the policy never reads them. `Debug` prints no address, text or opaque value: field
/// values are in them.
#[derive(Clone, PartialEq, Serialize)]
pub struct BrowserPage {
    /// The address.
    pub url: String,
    /// The title.
    pub title: String,
    /// Viewport width.
    #[serde(serialize_with = "number")]
    pub w: f64,
    /// Viewport height.
    #[serde(serialize_with = "number")]
    pub h: f64,
    /// Visible text.
    pub text: String,
    /// Scroll position.
    pub scroll: BrowserScroll,
    /// The candidates.
    pub actions: Vec<BrowserAction>,
    /// The semantic marker.
    pub marker: Value,
    /// The page key.
    pub page_key: Value,
    /// Guard by node.
    pub guards: Map<String, Value>,
    /// Candidates past [`MAX_ACTIONS`].
    #[serde(serialize_with = "number")]
    pub omitted_actions: f64,
    /// SHA-256 hex over url, text, actions and scroll; a decision is only executable against it.
    pub fingerprint: String,
}

impl fmt::Debug for BrowserPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserPage")
            .field("text_len", &self.text.len())
            .field("actions", &self.actions.len())
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl BrowserPage {
    /// The executor's snapshot report as a page: the shape of [`is_browser_page_shape`], a fingerprint,
    /// and nothing but valid actions.
    pub fn from_value(v: &Value) -> Option<Self> {
        if !is_browser_page_shape(v) {
            return None;
        }
        Some(Self {
            url: v["url"].as_str()?.to_owned(),
            title: v["title"].as_str()?.to_owned(),
            w: v["w"].as_f64()?,
            h: v["h"].as_f64()?,
            text: v["text"].as_str()?.to_owned(),
            scroll: BrowserScroll {
                y: v["scroll"]["y"].as_f64()?,
                height: v["scroll"]["height"].as_f64()?,
            },
            actions: v["actions"]
                .as_array()?
                .iter()
                .map(BrowserAction::from_value)
                .collect::<Option<_>>()?,
            marker: v["marker"].clone(),
            page_key: v["page_key"].clone(),
            guards: v["guards"].as_object()?.clone(),
            omitted_actions: v["omitted_actions"].as_f64()?,
            fingerprint: v["fingerprint"].as_str()?.to_owned(),
        })
    }

    /// [`BrowserPage::from_value`] of JSON text. A snapshot cuts text by UTF-16 units, so half an emoji
    /// does not fail it.
    pub fn parse(json: &str) -> Option<Self> {
        Self::from_value(&lucid_base::json::parse(json).ok()?)
    }
}

/// Runtime narrowing of what the page returned; anything off-shape is "no snapshot".
pub fn is_browser_page_shape(v: &Value) -> bool {
    let is_object = |k: &str| v[k].is_object() || v[k].is_array();
    ["url", "title", "text"].iter().all(|k| v[*k].is_string())
        && v["actions"].is_array()
        && is_object("scroll")
        && v.get("marker").is_some()
        && v.get("page_key").is_some()
        && is_object("guards")
        && v["omitted_actions"].is_number()
}

/// What `act` must re-verify before touching the page: the page key and the target's guard for a click or
/// a select, the full marker for everything else. `Debug` prints which.
#[derive(Clone, Default, PartialEq, Serialize)]
pub struct BrowserFreshness {
    /// The semantic marker.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker: Option<Value>,
    /// The page key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_key: Option<Value>,
    /// The target's guard; null when none was recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guard: Option<Value>,
}

impl BrowserFreshness {
    /// The `fresh` of an `/api/browser/act` body: any object, as the TS route takes it. `"guard": null`
    /// stays apart from a missing guard. Fields the type does not name are dropped.
    pub fn from_value(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        Some(Self {
            marker: o.get("marker").cloned(),
            page_key: o.get("page_key").cloned(),
            guard: o.get("guard").cloned(),
        })
    }
}

impl fmt::Debug for BrowserFreshness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserFreshness")
            .field("scoped", &self.page_key.is_some())
            .finish_non_exhaustive()
    }
}

/// The freshness reference of a decision, taken from the page it was made against.
pub fn freshness_of(page: &BrowserPage, action: &BrowserAction) -> BrowserFreshness {
    match action.scoped_node() {
        Some(node) => BrowserFreshness {
            marker: None,
            page_key: Some(page.page_key.clone()),
            guard: Some(
                page.guards
                    .get(&node.to_string())
                    .cloned()
                    .unwrap_or_default(),
            ),
        },
        None => BrowserFreshness {
            marker: Some(page.marker.clone()),
            ..BrowserFreshness::default()
        },
    }
}

/// A value as a JavaScript literal. JSON is a JS subset except for U+2028 and U+2029.
fn literal(value: &Value) -> String {
    value
        .to_string()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// The probe `act` compares with the decision's [`BrowserFreshness`].
pub fn freshness_js(action: Option<&BrowserAction>) -> Cow<'static, str> {
    match action.and_then(BrowserAction::scoped_node) {
        Some(node) => Cow::Owned(format!(
            "(() => {{ const c = globalThis.__lucidJev; return c ? [c.pageKey(), c.guard(c.nodes.get({}))] : null; }})()",
            literal(&json!(node))
        )),
        None => Cow::Borrowed(MARKER_JS),
    }
}

/// Resolves the live target right before input: evaluates to `{ x, y }` when the node is still connected,
/// visible, enabled, in the viewport and not covered, else null. A select is changed here.
pub fn target_js(action: &BrowserAction) -> String {
    let arg = json!({ "node": action.node, "kind": action.kind, "value": action.value });
    format!("{TARGET_JS_HEAD}{})", literal(&arg))
}

/// Waits for useful state after an input: two frames or 50 ms, or visible autocomplete options (at most
/// 200 ms) after typing into a combobox.
pub fn settle_js(action: &BrowserAction) -> String {
    let arg = json!({ "node": action.node, "kind": action.kind });
    format!("{SETTLE_JS_HEAD}{})", literal(&arg))
}
