import { APP_VERSION } from "../../../../../desktop/version.ts";

// version.ts exports one constant and no functions; the case list is that value.
export function cases(): unknown {
  return [{ fn: "APP_VERSION", input: null, output: APP_VERSION }];
}
