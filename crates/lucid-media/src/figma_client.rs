// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of desktop/figma_client.ts: pure Figma import core (URL to file key, top frames, board HTML).

use serde::{Deserialize, Serialize};

pub const FIGMA_API: &str = "https://api.figma.com/v1";
pub const MAX_FRAMES: usize = 24;

/// A node of the parsed `/v1/files/:key` document. Every field is optional, as in TS.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FigmaNode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub node_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<FigmaNode>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRef {
    pub id: String,
    pub name: String,
    pub page: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardFrame {
    pub name: String,
    pub page: String,
    #[serde(rename = "dataUrl")]
    pub data_url: String,
}

/// Extract the file key from a Figma URL or accept a bare key; None when implausible.
pub fn parse_figma_file_key(input: &str) -> Option<String> {
    let _ = input;
    todo!()
}

/// Top-level FRAME / COMPONENT / COMPONENT_SET / SECTION / INSTANCE nodes across pages, capped at `cap`.
pub fn collect_top_frames(document: Option<&FigmaNode>, cap: usize) -> Vec<FrameRef> {
    let _ = (document, cap);
    todo!()
}

/// The design-board HTML; only `data:image/*` URLs become an img src.
pub fn figma_board_html(file_name: &str, frames: &[BoardFrame]) -> String {
    let _ = (file_name, frames);
    todo!()
}
