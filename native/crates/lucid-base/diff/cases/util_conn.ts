// Differential cases for desktop/util_conn.ts. Both functions have a two-value domain, so the cases
// are exhaustive (2 each) rather than 10.
import { type CompletionPath, completionPath, needsChatYield } from "../../../../../desktop/util_conn.ts";

export function cases(): unknown {
  const paths: CompletionPath[] = ["dedicated", "shared-fallback"];
  return [
    ...[true, false].map((ready) => ({ fn: "completionPath", input: ready, output: completionPath(ready) })),
    ...paths.map((p) => ({ fn: "needsChatYield", input: p, output: needsChatYield(p) })),
  ];
}
