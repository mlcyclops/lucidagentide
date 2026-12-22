// Differential cases for browser_keys: imports the original TS and records inputs plus outputs.
import { parseKeyCombo, supportedKeyNames } from "../../../../desktop/browser_keys.ts";

// Inputs that hit Object.prototype keys ("constructor", "toString") are left out on purpose: the TS
// record lookups return inherited functions there (a TS bug, see MAPPING_browser_keys.md).
const INPUTS = [
  "", "   ", "\t\n", "Escape", "esc", "ENTER", "return", "pgdn", "pgup", "ArrowDown", "arrowleft", "  Tab  ",
  "a", "A", "7", "/", "\\", " ", "+", "++", "Control++", "Control+ +", "Control+", "+Control", "Control+a",
  "ctrl+a", "Cmd+c", "super+c", "win+x", "command+q", "option+f", "Shift+Control+t", "Control+Shift+t",
  "meta+alt+shift+control+k", "Control+ctrl+a", "Shift+Tab", "Control+Home", "F0", "F1", "f12", "F24", "F25",
  "F01", "f9", "F10", "hyper+a", "pgdown", "abc", "Control+".repeat(20) + "a", "x".repeat(60), "x".repeat(61),
  "\u{1F600}", "\u{1F600}".repeat(30), "\u{1F600}".repeat(31), "\u00e9", "e\u0301", "\u00fc+a", "Ctrl+\u00fc",
  "\u0001", "Control+\u0007", "Alt + Delete", "alt+del", "Insert", "ins", "spacebar", "Space", "backspace",
  "Delete", "home", "END", "PageUp", "Up", "down", "left", "RIGHT", "Control+Alt+Delete", "\uFEFFa", "a\u00a0",
  "\u2003Tab\u2003", "control+shift", "+++", "a+b", "Control+Shift+Alt+Meta+Cmd+F5", "\u0130", "SHIFT+\u0130",
];

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [{ fn: "supportedKeyNames", input: null, output: supportedKeyNames() }];
  for (const input of INPUTS) out.push({ fn: "parseKeyCombo", input, output: parseKeyCombo(input) });
  return out;
}
