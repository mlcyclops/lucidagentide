// Differential cases for headed_browser_reveal: imports the original TS and records inputs plus outputs.
// Only the pure helpers are ported; HeadedBrowserRevealer is Windows FFI.
import { HEADED_PROFILE_MARK, REVEAL_INTERVAL_MS, isHeadedOmpBrowser, windowsToReveal, type TopWindow } from "../../../../desktop/headed_browser_reveal.ts";

const PROFILE = "--user-data-dir=C:\\Users\\u\\.omp\\run\\daemons\\3ceb7907897e7b63\\omp.browser.headed.profile";
const LINES = [
  "", PROFILE, `chrome.exe ${PROFILE}`, `chrome.exe --type=renderer ${PROFILE}`, `--type=gpu ${PROFILE}`,
  `chrome.exe\t--type=gpu ${PROFILE}`, `chrome.exe --no-type=x ${PROFILE}`, `chrome.exe x--type=y ${PROFILE}`,
  `chrome.exe ${PROFILE} --type=`, "chrome.exe --user-data-dir=/x/omp.browser.headless.profile --headless=new",
  "\"C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe\" --restore-last-session",
  "OMP.BROWSER.HEADED.PROFILE", `/usr/bin/chromium --user-data-dir=/home/\u00fc/omp.browser.headed.profile`,
  `chrome.exe\n--type=utility ${PROFILE}`, `chrome.exe\u00a0--type=utility ${PROFILE}`, `chrome.exe --TYPE=gpu ${PROFILE}`,
];

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [{ fn: "constants", input: null, output: { HEADED_PROFILE_MARK, REVEAL_INTERVAL_MS } }];
  for (const line of LINES) out.push({ fn: "isHeadedOmpBrowser", input: line, output: isHeadedOmpBrowser(line) });
  const w = (hwnd: number, pid: number, visible: boolean, titled = true): TopWindow => ({ hwnd, pid, visible, titled });
  const sets: { windows: TopWindow[]; headed: number[]; shown: number[] }[] = [
    { windows: [], headed: [], shown: [] },
    { windows: [w(1, 7, false), w(2, 7, true), w(3, 7, false, false), w(4, 9, false)], headed: [7], shown: [] },
    { windows: [w(1, 7, false), w(2, 7, true), w(3, 7, false, false), w(4, 9, false)], headed: [7], shown: [1] },
    { windows: [w(1, 1, true), w(2, 2, false, false), w(3, 3, false)], headed: [], shown: [] },
    { windows: [w(5, 7, false), w(4, 7, false), w(3, 8, false)], headed: [7, 8], shown: [] },
    { windows: [w(5, 7, false), w(4, 7, false), w(3, 8, false)], headed: [7, 8], shown: [4, 99] },
    { windows: [w(1, 7, false), w(1, 7, false)], headed: [7], shown: [] },
    { windows: [w(0, 0, false)], headed: [0], shown: [] },
    { windows: [w(4294967296, 4000000000, false)], headed: [4000000000], shown: [] },
    { windows: [w(1, 7, true), w(2, 7, true)], headed: [7], shown: [] },
    { windows: [w(1, 7, false), w(2, 7, false)], headed: [7], shown: [1, 2] },
  ];
  for (const s of sets) {
    const asked: number[] = [];
    const output = windowsToReveal(s.windows, (pid) => { asked.push(pid); return s.headed.includes(pid); }, new Set(s.shown));
    out.push({ fn: "windowsToReveal", input: s, output: { hwnds: output, asked } });
  }
  return out;
}
