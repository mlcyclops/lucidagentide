#!/bin/bash
# Rebuilds WsD's fixtures from scratch (deterministic commits). Run before every capture of part D.
set -e
D=/home/alex/laparity-captures/WORKSPACE/fixtures/D
cd "$D"
rm -rf storefront storefront-scan storefront-wt empty-app field-notes served bigrepo
export GIT_AUTHOR_NAME="Dana Ortiz" GIT_AUTHOR_EMAIL="dana@example.invalid" GIT_COMMITTER_NAME="Dana Ortiz" GIT_COMMITTER_EMAIL="dana@example.invalid"
export GIT_AUTHOR_DATE="2026-01-10T09:00:00Z" GIT_COMMITTER_DATE="2026-01-10T09:00:00Z"
g() { git -c commit.gpgsign=false -c init.defaultBranch=main "$@"; }

mkstore() { # $1 dir
  mkdir -p "$1/src/cart" "$1/src/catalog" "$1/src/lib"
  cat > "$1/package.json" <<'EOF'
{
  "name": "storefront",
  "version": "1.4.0",
  "private": true,
  "scripts": { "dev": "next dev", "build": "next build", "test": "vitest run", "lint": "eslint ." },
  "dependencies": { "next": "15.1.0", "react": "19.0.0", "react-dom": "19.0.0" }
}
EOF
  printf '# storefront\n\nThe Acme web shop: catalog, cart and checkout pages.\n' > "$1/README.md"
  cat > "$1/src/lib/money.ts" <<'EOF'
export type Cents = number;
export const CURRENCY = "USD";
export function formatPrice(c: Cents): string { return `$${(c / 100).toFixed(2)}`; }
export function addTax(c: Cents, rate: number): Cents { return Math.round(c * (1 + rate)); }
EOF
  cat > "$1/src/catalog/product.ts" <<'EOF'
import { Cents, formatPrice } from "../lib/money";
export interface Product { sku: string; name: string; price: Cents }
export class Catalog {
  private items = new Map<string, Product>();
  add(p: Product): void { this.items.set(p.sku, p); }
  find(sku: string): Product | undefined { return this.items.get(sku); }
  label(sku: string): string { const p = this.find(sku); return p ? `${p.name} ${formatPrice(p.price)}` : "unknown"; }
}
EOF
  cat > "$1/src/cart/cart.ts" <<'EOF'
import { Catalog, Product } from "../catalog/product";
import { Cents, addTax } from "../lib/money";
export interface Line { product: Product; qty: number }
export class Cart {
  lines: Line[] = [];
  constructor(private catalog: Catalog) {}
  add(sku: string, qty = 1): void { const product = this.catalog.find(sku); if (product) this.lines.push({ product, qty }); }
  subtotal(): Cents { return this.lines.reduce((s, l) => s + l.product.price * l.qty, 0); }
  total(rate: number): Cents { return addTax(this.subtotal(), rate); }
}
EOF
  cat > "$1/src/cart/checkout.ts" <<'EOF'
import { Cart } from "./cart";
import { formatPrice } from "../lib/money";
export const TAX_RATE = 0.0825;
export function checkoutSummary(cart: Cart): string { return `Total ${formatPrice(cart.total(TAX_RATE))}`; }
EOF
}

# storefront: a code project whose push target is GitHub (repo chip, setup offer "Existing project detected")
mkstore storefront
( cd storefront && g init -q && g add -A && g commit -q -m "storefront 1.4.0" && g remote add origin https://github.com/acme-labs/storefront.git )
# storefront-wt: a linked worktree of storefront on a detached HEAD (repo details "worktree", "detached at")
( cd storefront && g worktree add -q --detach ../storefront-wt HEAD )
# storefront-scan: same project, for the accepted "Scan and set up .agents" walk
mkstore storefront-scan
( cd storefront-scan && g init -q && g add -A && g commit -q -m "storefront 1.4.0" && g remote add origin https://github.com/acme-labs/storefront.git )
# empty-app: an empty folder (purpose question)
mkdir -p empty-app
# field-notes: documents, no code (purpose question, Analyze documents first)
mkdir -p field-notes
printf '# Tide pool survey, March\n\nCounts of sea stars and anemones at three sites.\n' > field-notes/survey-march.md
printf 'Site,Sea stars,Anemones\nNorth cove,14,52\nSouth reef,9,77\nPoint,21,38\n' > field-notes/counts.csv
printf 'Interview notes with the harbor master, 2026-02-11.\n' > field-notes/interview.txt

# bigrepo: 650 TS modules (more than the 600-hub drawing cap)
mkdir -p bigrepo/src
for i in $(seq 1 650); do j=$(( (i % 40) + 1 )); printf 'import { f%d } from "./m%d";\nexport function f%d(): number { return %d + f%d(); }\n' $j $j $i $i $j > bigrepo/src/m$i.ts; done
printf '{ "name": "bigrepo", "private": true }\n' > bigrepo/package.json
# served/: bare repos for the local git http server (clone walks)
mkdir -p served
mkhello() {
  rm -rf /tmp/wsd-hello && mkdir -p /tmp/wsd-hello/src && cd /tmp/wsd-hello
  printf '{\n  "name": "hello-service",\n  "version": "0.3.0",\n  "scripts": { "start": "node src/index.js", "test": "node --test" },\n  "dependencies": { "express": "4.21.0" }\n}\n' > package.json
  printf "const express = require('express');\nconst app = express();\napp.get('/', (_req, res) => res.send('hello'));\napp.listen(3000);\n" > src/index.js
  printf '# hello-service\n\nA tiny Express service.\n' > README.md
  g init -q && g add -A && g commit -q -m "hello-service 0.3.0"
  cd "$D" && g clone -q --bare /tmp/wsd-hello served/hello-service.git && ( cd served/hello-service.git && g update-server-info )
  rm -rf /tmp/wsd-hello
}
mkhello
# served/storefront.git: the TS project over http, so a Settings clone lands it inside the engine's home (editable in the IDE)
g clone -q --bare storefront served/storefront.git && ( cd served/storefront.git && g update-server-info )
mkexport() {
  rm -rf /tmp/wsd-export && mkdir -p /tmp/wsd-export && cd /tmp/wsd-export
  node - <<'EOF'
const convs = [
  ["Garden planning", ["I live in Portland, Oregon and I grow tomatoes on my balcony.", "My favorite vegetable is the San Marzano tomato.", "I prefer organic fertilizer over synthetic."]],
  ["Learning Rust", ["I work as a backend engineer at a logistics startup.", "My favorite programming language is Rust.", "I am learning async Rust this month."]],
  ["Trip ideas", ["I am planning a trip to Lisbon in May.", "I prefer trains over flights when I travel in Europe."]],
];
const out = convs.map(([title, msgs], i) => {
  const t = 1767000000 + i * 1000, mapping = {};
  msgs.forEach((text, j) => {
    mapping[`u${i}-${j}`] = { id: `u${i}-${j}`, message: { author: { role: "user" }, create_time: t + j * 10, content: { content_type: "text", parts: [text] } } };
    mapping[`a${i}-${j}`] = { id: `a${i}-${j}`, message: { author: { role: "assistant" }, create_time: t + j * 10 + 5, content: { content_type: "text", parts: ["Noted, thanks for sharing."] } } };
  });
  return { title, create_time: t, mapping };
});
require("node:fs").writeFileSync("conversations.json", JSON.stringify(out, null, 1));
EOF
  g init -q && g add -A && g commit -q -m "ChatGPT export"
  cd "$D" && g clone -q --bare /tmp/wsd-export served/chat-export.git && ( cd served/chat-export.git && g update-server-info )
  rm -rf /tmp/wsd-export
}
mkexport
echo "fixtures D reset"
