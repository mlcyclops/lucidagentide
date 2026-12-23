// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: the Trainer in the frame app.ts gives it (same sandbox attribute; it reads the token of its parent).

import { mountFrame } from "./frame.ts";

mountFrame({ sandbox: "allow-scripts allow-same-origin", allow: "autoplay", title: "Lucid Trainer", src: "/trainer.html" });
