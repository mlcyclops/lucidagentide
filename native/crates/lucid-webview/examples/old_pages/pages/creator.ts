// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: Creator Studio's Design page alone, without app.ts.

import { creatorDesignHtml, mountDesignPane } from "../../../../../../desktop/renderer/design_pane.ts";
import { boot } from "./common.ts";

boot();
const app = document.getElementById("app")!;
app.innerHTML = `<aside class="settings creator-studio cst-wide" id="creatorStudio" style="position:fixed;inset:0;width:100%;max-width:none"><div class="set-body" id="studioBody"></div></aside>`;
const body = document.getElementById("studioBody")!;
body.innerHTML = creatorDesignHtml();
mountDesignPane(body);
