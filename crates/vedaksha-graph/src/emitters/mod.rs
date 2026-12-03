// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! Graph emitters that convert `ChartGraph` into various output formats.
//!
//! - **Neo4j Cypher** — CREATE/MERGE statements for Neo4j graph database
//! - **`SurrealDB`** — `SurrealQL` statements for `SurrealDB`
//! - **JSON-LD** — linked-data serialization with astronomical ontology
//! - **JSON** — plain JSON graph (canonical MCP format)
//! - **Embedding text** — structured natural-language output for RAG pipelines
//!
//! This module was the `vedaksha-emit` crate in v2.x; in v3.0.0 it folded
//! into `vedaksha-graph` behind the `emitters` feature.

pub mod cypher;
pub mod embedding_text;
pub mod json_graph;
pub mod jsonld;
pub mod surreal;

use crate::{ChartGraph, NodeType};

#[cfg(not(feature = "std"))]
use alloc::string::String;

/// Trait for emitting a `ChartGraph` to a specific output format.
pub trait GraphEmitter {
    /// The output type produced by this emitter.
    type Output;

    /// Emit the entire chart graph to the output format.
    ///
    /// # Errors
    ///
    /// Returns an error string if emission fails.
    fn emit(&self, graph: &ChartGraph) -> Result<Self::Output, String>;
}

/// Whether a node type is global: one record shared by every chart (a sign is
/// the same entity in all of them), as opposed to chart-scoped. A global node
/// is written idempotently by the database emitters, because loading a second
/// chart re-issues the same ids.
fn is_global_node(node_type: NodeType) -> bool {
    matches!(
        node_type,
        NodeType::Sign | NodeType::Nakshatra | NodeType::FixedStar
    )
}
