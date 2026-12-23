// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: one bundled guide in the frame the Preview panel uses (same sandbox attribute, so an opaque origin).

import { PREVIEW_ALLOW, PREVIEW_SANDBOX } from "../../../../../../desktop/preview_resolve.ts";
import { mountFrame } from "./frame.ts";

mountFrame({ sandbox: PREVIEW_SANDBOX, allow: PREVIEW_ALLOW, title: "Guide", src: "/old-pages/guide-frame.html" });
