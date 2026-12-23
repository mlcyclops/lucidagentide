// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden values for isChinaModel (desktop/renderer/model_families.ts), ported in
// native/crates/lucid-ui/src/areas/settings/cards/sovereignty.rs.
//   bun native/fixtures/lucid-ui/settings/providers/gen.ts

import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { isChinaModel } from "../../../../../desktop/renderer/model_families.ts";

const here = dirname(new URL(import.meta.url).pathname);
const values = [
  "deepseek/deepseek-chat", "openrouter/DeepSeek-R1", "moonshot/kimi-k2", "minimax/abab", "zai/glm-4.6", "zai/GLM4",
  "glm", "glm_x", "glmx", "zai/glm.5", "foo-glm-air", "xglm-4", "zhipu/x", "qwen-portal/qwen3", "ernie-4", "hunyuan",
  "doubao-pro", "01-ai/yi-large", "yi-34b", "x/yi-", "kyi-34b", "stepfun/step-2", "x/step-1v", "x/step-r1", "step-1",
  "x/step-x", "my-step-1", "x/step-2", "glms", "a-glm4", "x/footstep-1", "anthropic/claude-sonnet-4", "openai/gpt-5", "google/gemini-3", "",
];
const body = `&[\n${values.map((v) => `    (${JSON.stringify(v)}, ${isChinaModel(v)}),`).join("\n")}\n]\n`;
writeFileSync(join(here, "china.golden"), body);
