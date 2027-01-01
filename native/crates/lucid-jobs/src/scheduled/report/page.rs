// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The fixed text of `desktop/job_report.ts`, verbatim.

/// The one script of the page; the CSP allows it by hash.
pub(super) const THEME_JS: &str = r#"(function(){var r=document.documentElement,b=document.getElementById("theme"),k="lucid-report-theme",s=null;try{s=localStorage.getItem(k)}catch(e){}
function set(d){r.setAttribute("data-theme",d?"dark":"light");b.textContent=d?"Light mode":"Dark mode";b.setAttribute("aria-pressed",String(d));document.querySelectorAll("svg.sk").forEach(function(x){x.classList.toggle("sk-dark",d)})}
set(s==="dark");b.addEventListener("click",function(){var d=r.getAttribute("data-theme")!=="dark";set(d);try{localStorage.setItem(k,d?"dark":"light")}catch(e){}})})();"#;

/// The page's style sheet.
pub(super) const CSS: &str = r#":root{--bg:#f5f7fb;--surface:#fff;--surface2:#f0f3f9;--text:#111827;--muted:#4b5563;--border:#dfe4ee;--accent:#2563eb;--good:#047857;--warn:#92400e;--bad:#b42318;--shadow:0 1px 2px rgba(17,24,39,.06),0 8px 24px rgba(17,24,39,.08);--ha:#1d4ed8;--hb:#7c3aed;--alt:#f8fafd;--head:#eef2f8;--c0:#2563eb;--c1:#7c3aed;--c2:#059669;--c3:#d97706;--c4:#dc2626;--c5:#0891b2}
[data-theme=dark]{--bg:#0b1020;--surface:#131a2b;--surface2:#1a2337;--text:#eef1f7;--muted:#b3bccd;--border:#2b3650;--accent:#7aa7ff;--good:#4ade80;--warn:#fbbf24;--bad:#ff8f85;--shadow:0 1px 2px rgba(0,0,0,.4),0 8px 24px rgba(0,0,0,.35);--ha:#1e3a8a;--hb:#5b21b6;--alt:#161e31;--head:#1a2338;--c0:#7aa7ff;--c1:#b794f6;--c2:#34d399;--c3:#fbbf24;--c4:#f87171;--c5:#22d3ee}
*{box-sizing:border-box}html{scroll-behavior:smooth;scroll-padding-top:76px}
body{margin:0;background:var(--bg);color:var(--text);font:17px/1.6 "Segoe UI",-apple-system,BlinkMacSystemFont,Roboto,"Helvetica Neue",Arial,sans-serif;overflow-wrap:break-word}
a{color:var(--accent)}.wrap{max-width:1080px;margin:0 auto;padding:0 22px}.muted{color:var(--muted)}
.top{position:sticky;top:0;z-index:5;background:var(--surface);border-bottom:1px solid var(--border)}.top .wrap{display:flex;align-items:center;gap:20px;height:60px}
.brand{font-weight:800;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;min-width:0}.brand span{color:var(--accent)}
.top nav{margin-left:auto;display:flex;gap:20px;flex:none}.top nav a{color:var(--muted);font-size:15px;font-weight:600;text-decoration:none;white-space:nowrap}.top nav a:hover{color:var(--text)}
#theme{flex:none;font:inherit;font-size:15px;font-weight:700;color:var(--text);background:var(--surface2);border:1px solid var(--border);border-radius:10px;padding:8px 14px;cursor:pointer;white-space:nowrap}
.hero{background:linear-gradient(135deg,var(--ha),var(--hb));color:#fff;padding:44px 0 104px}.when{font-size:14px;font-weight:700;letter-spacing:.08em;text-transform:uppercase;opacity:.88;margin:0 0 10px}
h1{font-size:clamp(27px,4.2vw,42px);line-height:1.15;letter-spacing:-.02em;margin:0 0 12px}.hero .sum{font-size:18.5px;max-width:780px;margin:0;opacity:.95}
section{padding:26px 0 0}.lift{margin-top:-68px;padding:0}.card{background:var(--surface);border:1px solid var(--border);border-radius:20px;box-shadow:var(--shadow);padding:28px 30px}
.kick{font-size:13px;font-weight:800;letter-spacing:.08em;text-transform:uppercase;color:var(--accent);margin:0}h2{font-size:clamp(23px,3vw,30px);letter-spacing:-.01em;margin:2px 0 14px}h3{font-size:19px;margin:22px 0 10px}
.stats{display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px;margin:4px 0 18px}.stat{background:var(--surface2);border:1px solid var(--border);border-radius:14px;padding:14px 16px}.stat b{display:block;font-size:27px;line-height:1.2}.stat span{display:block;font-weight:600}.stat i{display:block;font-style:normal;font-size:14.5px;color:var(--muted)}
.asks{display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:16px}.ask{border:2px solid var(--border);border-left:6px solid var(--warn);border-radius:16px;padding:16px 18px;min-width:0}.ask.high{border-left-color:var(--bad)}.ask.low{border-left-color:var(--accent)}
.sev{font-size:12.5px;font-weight:800;letter-spacing:.07em;text-transform:uppercase;color:var(--warn);margin:0}.high .sev{color:var(--bad)}.low .sev{color:var(--accent)}.ask h3{margin:4px 0 6px}.ask p{margin:0 0 8px}
pre{margin:8px 0;padding:10px 12px;border-radius:10px;border:1px solid var(--border);background:var(--surface2);font:13.5px/1.55 Consolas,Menlo,monospace;white-space:pre-wrap;overflow-wrap:anywhere}code{font:.9em Consolas,Menlo,monospace;background:var(--surface2);border-radius:5px;padding:1px 5px}
.links{display:flex;flex-wrap:wrap;gap:4px 16px;margin:6px 0 0}.clear{border:1px solid var(--border);border-left:6px solid var(--good);border-radius:14px;padding:14px 18px;margin:0;font-weight:600}
.done{list-style:none;margin:0;padding:0}.done li{position:relative;padding:12px 0 12px 34px;border-top:1px solid var(--border)}.done li:first-child{border-top:0}.done li::before{content:"\2713";position:absolute;left:4px;top:12px;color:var(--good);font-weight:800}.done p{margin:2px 0 0;color:var(--muted)}
.scroll{overflow-x:auto;border:1px solid var(--border);border-radius:14px}table{width:100%;border-collapse:collapse;font-size:16px}th,td{text-align:left;vertical-align:top;padding:10px 14px;border-bottom:1px solid var(--border);min-width:110px}th{background:var(--head);font-size:14px;white-space:nowrap}tbody tr:nth-child(even){background:var(--alt)}tbody tr:last-child td{border-bottom:0}
.figs{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(420px,100%),1fr));gap:16px}.panel{margin:0;border:1px solid var(--border);border-radius:16px;padding:16px 18px;min-width:0}.panel figcaption{font-weight:700;margin-bottom:10px}.panel .muted{margin:0 0 10px}.sketch{margin-top:16px}.sketch:first-child{margin-top:0}
.bars{display:grid;grid-template-columns:minmax(0,34%) 1fr auto;gap:8px 12px;align-items:center;font-size:15px}.bl{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}.bt{height:16px;border-radius:8px;background:var(--surface2);overflow:hidden}.bt i{display:block;height:100%;min-width:3px;border-radius:8px;background:linear-gradient(90deg,var(--c0),var(--c1))}.bv{font-weight:700;white-space:nowrap}
.line{width:100%;height:auto}.line text{font-size:12px;fill:var(--muted)}.gl{stroke:var(--border)}.ln{fill:none;stroke:var(--c0);stroke-width:3;stroke-linejoin:round}.ar{fill:var(--c0);opacity:.12}.line circle{fill:var(--surface);stroke:var(--c0);stroke-width:2.5}
.donut{display:flex;flex-wrap:wrap;align-items:center;gap:22px}.donut svg{width:160px;flex:none}.donut circle{fill:none;stroke-width:24}.donut text{font-size:24px;font-weight:800;fill:var(--text)}.donut ul{list-style:none;margin:0;padding:0;flex:1 1 180px;min-width:0}.donut li{display:grid;grid-template-columns:12px minmax(0,1fr) auto;gap:10px;align-items:center;padding:4px 0}.donut li i{width:12px;height:12px;border-radius:4px}.donut li span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
circle.s0{stroke:var(--c0)}i.s0{background:var(--c0)}circle.s1{stroke:var(--c1)}i.s1{background:var(--c1)}circle.s2{stroke:var(--c2)}i.s2{background:var(--c2)}circle.s3{stroke:var(--c3)}i.s3{background:var(--c3)}circle.s4{stroke:var(--c4)}i.s4{background:var(--c4)}circle.s5{stroke:var(--c5)}i.s5{background:var(--c5)}
.draw{overflow-x:auto;border-radius:12px}.draw svg{display:block;width:100%;height:auto;max-height:560px;min-width:560px}
.facts{display:grid;grid-template-columns:repeat(auto-fit,minmax(220px,1fr));gap:12px;margin:0}.facts div{min-width:0}.facts dt{font-size:13px;font-weight:700;letter-spacing:.05em;text-transform:uppercase;color:var(--muted)}.facts dd{margin:0;overflow-wrap:anywhere}
details{margin-top:18px}summary{cursor:pointer;font-weight:700}footer{padding:30px 0 44px;color:var(--muted);font-size:14.5px;text-align:center}
@media(max-width:760px){.top nav{display:none}#theme{margin-left:auto}.card{padding:20px 18px}}@media print{.top{display:none}.card{box-shadow:none}}"#;

/// What is appended to a job's prompt when it asks for a report.
pub(super) const INSTRUCTIONS: &str = r#"

---
This is a scheduled, unattended run and the user wants a report of it. Do the work first. Then end your final message with exactly ONE fenced code block whose language is lucid-report, holding one JSON object. LUCID turns it into an HTML page and opens it, so do not write a report file yourself for this. Shape (leave out what does not apply):

```lucid-report
{
  "headline": "The verdict in one sentence",
  "summary": "Two or three plain sentences: what happened and what it means",
  "stats": [{ "label": "Fixes merged", "value": "3", "note": "all low risk" }],
  "attention": [{ "title": "Decision or problem waiting on the user", "detail": "why, and the options", "severity": "high|medium|low", "action": "exact command to run or sentence to say", "links": [{ "label": "PR 12", "url": "https://..." }] }],
  "done": [{ "title": "What you did", "detail": "how it was checked", "links": [] }],
  "tables": [{ "title": "Results", "columns": ["Item", "Status"], "rows": [["a", "ok"]] }],
  "charts": [{ "title": "Alerts by week", "type": "bar|line|donut", "unit": "", "data": [{ "label": "Dec 1", "value": 4 }] }],
  "diagrams": [{ "heading": "How it fits together", "description": "one sentence", "spec": { "nodes": [{ "id": "a", "title": "Queue", "subtitle": "what it does", "shape": "rect|ellipse|diamond|database|note", "color": "blue|purple|emerald|cyan|amber|rose|carbon" }], "edges": [{ "from": "a", "to": "b", "label": "sends" }] } }],
  "next": ["What should happen next"]
}
```

Rules: report only what this run did or observed. Use a table for lists of like things, a chart only for real numbers, and a diagram (the lucid-sketch spec, 4 to 12 nodes) only when a flow or structure explains the result better than words. Put anything the user must decide or fix under "attention"; leave it empty when nothing is waiting. Never include secrets, tokens or passwords."#;
