import { pathWithin } from "../../../../../desktop/path_guard.ts";

// Absolute roots only: a relative root (or a relative candidate under one) resolves against
// process.cwd(), which would put a machine-specific path into the fixture.
const CASES: [string, string][] = [
  ["/home/user", "/home/user"],
  ["/home/user", "/home/user/projects"],
  ["/home/user", "projects/app"],
  ["/home/user", ""],
  ["/home/user", "."],
  ["/home/user", "./a/./b/"],
  ["/home/user", "a/../b"],
  ["/home/user", "a/../../user/c"],
  ["/home/user", "../../etc/passwd"],
  ["/home/user", "/home/user/../secret"],
  ["/home/user", "/etc/passwd"],
  ["/home/user", "/home/user-evil"],
  ["/home/user", "/home/userx/a"],
  ["/home/user", ".."],
  ["/home/user", "//home//user//x//"],
  ["/home/user/", "x"],
  ["/home/user/.", "x"],
  ["/home/./user/../user", "x/y"],
  ["/home/user", "..."],
  ["/home/user", "...."],
  ["/home/user", "a\\..\\..\\b"],
  ["/home/user", "ünï/cödé"],
  ["/home/üser", "/home/üser/x"],
  ["/home/user", "a b/c d"],
  ["/", "/"],
  ["/", "/etc"],
  ["/", "etc"],
  ["/", ".."],
  ["//", "a"],
  ["/home/user", "~"],
  ["/home/user", "~/x"],
];

export function cases(): unknown {
  return CASES.map(([root, candidate]) => ({ fn: "pathWithin", input: { root, candidate }, output: pathWithin(root, candidate) }));
}
