// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! `SurrealDB` `SurrealQL` emitter.
//!
//! Emits `CREATE` for chart-scoped nodes, `UPSERT` for global nodes (Sign,
//! Nakshatra, `FixedStar`) and `RELATE` statements for edges.
//!
//! Global nodes have fixed record IDs shared by every chart, so a second
//! chart's script re-issues them. `CREATE` of an existing record is an error in
//! `SurrealDB`; `UPSERT` writes the same record again, which is what makes
//! loading several charts into one database work. Chart-scoped IDs embed the
//! chart hash, so a repeat there is a real conflict and stays a `CREATE`.
//!
//! Each node lives in a table named for its type (`planet`, `sign`, ...), and
//! `RELATE` must name the same tables, so an edge endpoint has to be a node of
//! the graph. An edge that references a node the graph does not contain is an
//! error: there is no table to put the endpoint in.

use super::{GraphEmitter, is_global_node};
use std::collections::HashMap;

use crate::{ChartGraph, Edge, EdgeProperties, EdgeType, Node, NodeId, NodeProperties, NodeType};

#[cfg(not(feature = "std"))]
use alloc::string::String;
#[cfg(not(feature = "std"))]
use alloc::{format, vec::Vec};

/// Emits `ChartGraph` as `SurrealDB` `SurrealQL` statements.
pub struct SurrealEmitter;

impl GraphEmitter for SurrealEmitter {
    type Output = String;

    fn emit(&self, graph: &ChartGraph) -> Result<String, String> {
        let mut statements: Vec<String> = Vec::new();

        // The first node with a given id decides its table.
        let mut types: HashMap<&str, NodeType> = HashMap::new();
        for node in &graph.nodes {
            types.entry(node.id.0.as_str()).or_insert(node.node_type);
            statements.push(emit_node_surreal(node));
        }

        for edge in &graph.edges {
            statements.push(emit_edge_surreal(edge, &types)?);
        }

        Ok(statements.join("\n"))
    }
}

fn emit_node_surreal(node: &Node) -> String {
    let table = node_type_table(node.node_type);
    // SurrealDB record ID: table:⟨id⟩ — sanitize the node ID for use as record ID
    let record_id = sanitize_surreal_id(&node.id.to_string());
    let props = node_properties_surreal(&node.properties);
    let verb = if is_global_node(node.node_type) {
        "UPSERT"
    } else {
        "CREATE"
    };
    if props.is_empty() {
        format!("{verb} {table}:{record_id};")
    } else {
        format!("{verb} {table}:{record_id} SET {props};")
    }
}

/// The record an edge endpoint refers to, in the table its node was created in.
fn endpoint_record(id: &NodeId, types: &HashMap<&str, NodeType>) -> Result<String, String> {
    let node_type = types.get(id.0.as_str()).ok_or_else(|| {
        format!(
            "edge references node {id} that is not in the graph; SurrealDB \
             records live in per-type tables, so its table cannot be chosen"
        )
    })?;
    Ok(format!(
        "{}:{}",
        node_type_table(*node_type),
        sanitize_surreal_id(&id.to_string())
    ))
}

fn emit_edge_surreal(edge: &Edge, types: &HashMap<&str, NodeType>) -> Result<String, String> {
    let rel_table = edge_type_table(edge.edge_type);
    let from = endpoint_record(&edge.from, types)?;
    let to = endpoint_record(&edge.to, types)?;
    let props = edge_properties_surreal(&edge.properties);

    // RELATE source->relation->target
    let relate = format!("RELATE {from}->{rel_table}->{to}");
    Ok(if props.is_empty() {
        format!("{relate};")
    } else {
        format!("{relate} SET {props};")
    })
}

fn node_type_table(t: NodeType) -> &'static str {
    match t {
        NodeType::Chart => "chart",
        NodeType::Planet => "planet",
        NodeType::Sign => "sign",
        NodeType::House => "house",
        NodeType::Nakshatra => "nakshatra",
        NodeType::Pada => "pada",
        NodeType::Pattern => "pattern",
        NodeType::DashaPeriod => "dasha_period",
        NodeType::FixedStar => "fixed_star",
    }
}

fn edge_type_table(t: EdgeType) -> &'static str {
    match t {
        EdgeType::PlacedIn => "placed_in",
        EdgeType::Occupies => "occupies",
        EdgeType::Aspects => "aspects",
        EdgeType::Rules => "rules",
        EdgeType::Disposits => "disposits",
        EdgeType::CuspOf => "cusp_of",
        EdgeType::BelongsTo => "belongs_to",
        EdgeType::PartOfPattern => "part_of_pattern",
        EdgeType::InNakshatra => "in_nakshatra",
        EdgeType::ConjunctStar => "conjunct_star",
        EdgeType::DashaLord => "dasha_lord",
        EdgeType::ContainsPeriod => "contains_period",
    }
}

/// Sanitize a node ID string for use as a `SurrealDB` record ID.
///
/// `SurrealDB` spells a complex ID `⟨...⟩`, and the one character that cannot
/// appear inside is the closing bracket. Through v7.1.1 this function replaced
/// nothing at all despite its name and its doc comment — an id containing `⟩`
/// closed the record ID early and the rest of it became statement text.
/// `emit_graph` accepts a caller-supplied `ChartGraph`, and [`NodeId`] is a
/// newtype over `String`, so ids are not all ours.
///
/// A backslash is dropped too: wherever the parser reads it as an escape, an
/// id ending in `\` would escape the closing bracket added here and leave the
/// record ID open. Node ids never need a backslash, so dropping it is safe
/// whichever way the parser reads one.
///
/// [`NodeId`]: crate::ids::NodeId
fn sanitize_surreal_id(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .filter(|c| *c != '⟨' && *c != '⟩' && *c != '\\' && (*c as u32) >= 0x20)
        .collect();
    format!("⟨{cleaned}⟩")
}

#[allow(clippy::too_many_lines)]
fn node_properties_surreal(props: &NodeProperties) -> String {
    match props {
        NodeProperties::Chart {
            julian_day,
            latitude,
            longitude,
            classification,
        } => {
            let cls = format!("{classification:?}");
            format!(
                "julian_day = {julian_day}, latitude = {latitude}, longitude = {longitude}, classification = '{cls}'"
            )
        }
        NodeProperties::Planet {
            name,
            longitude,
            latitude,
            distance,
            speed,
            retrograde,
            sign_index,
            house,
        } => {
            let name = escape_surreal_string(name);
            format!(
                "name = '{name}', longitude = {longitude}, latitude = {latitude}, distance = {distance}, speed = {speed}, retrograde = {retrograde}, sign_index = {sign_index}, house = {house}"
            )
        }
        NodeProperties::Sign {
            name,
            index,
            element,
            modality,
        } => {
            let name = escape_surreal_string(name);
            let element = escape_surreal_string(element);
            let modality = escape_surreal_string(modality);
            format!(
                "name = '{name}', index = {index}, element = '{element}', modality = '{modality}'"
            )
        }
        NodeProperties::House {
            number,
            cusp_longitude,
            system,
        } => {
            let system = escape_surreal_string(system);
            format!("number = {number}, cusp_longitude = {cusp_longitude}, system = '{system}'")
        }
        NodeProperties::Nakshatra {
            name,
            index,
            lord,
            deity,
        } => {
            let name = escape_surreal_string(name);
            let lord = escape_surreal_string(lord);
            let deity = escape_surreal_string(deity);
            format!("name = '{name}', index = {index}, lord = '{lord}', deity = '{deity}'")
        }
        NodeProperties::Pada {
            nakshatra_index,
            pada_number,
            start_longitude,
        } => {
            format!(
                "nakshatra_index = {nakshatra_index}, pada_number = {pada_number}, start_longitude = {start_longitude}"
            )
        }
        NodeProperties::Pattern {
            pattern_type,
            description,
        } => {
            let pt = escape_surreal_string(pattern_type);
            let desc = escape_surreal_string(description);
            format!("pattern_type = '{pt}', description = '{desc}'")
        }
        NodeProperties::DashaPeriod {
            lord,
            level,
            start_jd,
            end_jd,
            duration_days,
        } => {
            let lord = escape_surreal_string(lord);
            format!(
                "lord = '{lord}', level = {level}, start_jd = {start_jd}, end_jd = {end_jd}, duration_days = {duration_days}"
            )
        }
        NodeProperties::FixedStar {
            name,
            longitude,
            latitude,
            magnitude,
        } => {
            let name = escape_surreal_string(name);
            format!(
                "name = '{name}', longitude = {longitude}, latitude = {latitude}, magnitude = {magnitude}"
            )
        }
    }
}

fn edge_properties_surreal(props: &EdgeProperties) -> String {
    match props {
        EdgeProperties::None => String::new(),
        EdgeProperties::Aspect {
            aspect_type,
            orb,
            applying,
            strength,
        } => {
            let at = escape_surreal_string(aspect_type);
            format!(
                "aspect_type = '{at}', orb = {orb}, applying = {applying}, strength = {strength}"
            )
        }
        EdgeProperties::StarConjunction { orb } => {
            format!("orb = {orb}")
        }
    }
}

fn escape_surreal_string(s: &str) -> String {
    // Backslash FIRST: escaping the quote introduces backslashes, so doing it
    // the other way round would double-escape them. Through v7.1.1 the
    // backslash was not escaped at all, which meant an input `\r` reached the
    // query as a carriage return and a trailing `\` escaped the closing quote
    // and ran off the end of the literal. `emit_graph` accepts a caller-supplied
    // ChartGraph, so these strings are not all ours.
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Other C0 controls have no literal spelling either; drop them
            // rather than emit a raw byte into a statement.
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        classification::DataClassification,
        ids::NodeId,
        ontology::{Edge, EdgeProperties, Node, NodeProperties},
    };

    fn make_test_graph() -> ChartGraph {
        let chart_id = NodeId::chart_scoped("test", "chart", "root");
        let mut g = ChartGraph::new(chart_id, DataClassification::Anonymous);

        g.add_node(Node {
            id: NodeId::chart_scoped("test", "planet", "mars"),
            node_type: NodeType::Planet,
            properties: NodeProperties::Planet {
                name: "Mars".to_string(),
                longitude: 280.5,
                latitude: 1.2,
                distance: 1.52,
                speed: -0.23,
                retrograde: true,
                sign_index: 9,
                house: 10,
            },
        });

        g.add_node(Node {
            id: NodeId::global("sign", "capricorn"),
            node_type: NodeType::Sign,
            properties: NodeProperties::Sign {
                name: "Capricorn".to_string(),
                index: 9,
                element: "Earth".to_string(),
                modality: "Cardinal".to_string(),
            },
        });

        g.add_node(Node {
            id: NodeId::chart_scoped("test", "planet", "jupiter"),
            node_type: NodeType::Planet,
            properties: NodeProperties::Planet {
                name: "Jupiter".to_string(),
                longitude: 100.0,
                latitude: 0.0,
                distance: 5.2,
                speed: 0.1,
                retrograde: false,
                sign_index: 3,
                house: 4,
            },
        });

        g.add_edge(Edge {
            edge_type: EdgeType::PlacedIn,
            from: NodeId::chart_scoped("test", "planet", "mars"),
            to: NodeId::global("sign", "capricorn"),
            properties: EdgeProperties::None,
        });

        g.add_edge(Edge {
            edge_type: EdgeType::Aspects,
            from: NodeId::chart_scoped("test", "planet", "mars"),
            to: NodeId::chart_scoped("test", "planet", "jupiter"),
            properties: EdgeProperties::Aspect {
                aspect_type: "Trine".to_string(),
                orb: 2.3,
                applying: false,
                strength: 0.7,
            },
        });

        g
    }

    #[test]
    fn node_creates_with_correct_type() {
        let graph = make_test_graph();
        let output = SurrealEmitter.emit(&graph).expect("emit");
        // Planet node
        assert!(
            output.contains("CREATE planet:"),
            "should create planet record"
        );
        // Sign node is global, so it is upserted rather than created.
        assert!(
            output.contains("UPSERT sign:"),
            "should upsert sign record: {output}"
        );
    }

    /// Internal audit finding: global nodes (Sign, Nakshatra, FixedStar) have
    /// fixed record ids shared by every chart, and a plain CREATE of an existing
    /// record is an error, so loading a second chart into the same database
    /// failed on all twelve signs. Global nodes must be idempotent, chart-scoped
    /// nodes must stay strict.
    #[test]
    fn global_nodes_are_idempotent_and_chart_scoped_nodes_are_not() {
        let mut g = make_test_graph();
        g.add_node(Node {
            id: NodeId::global("nakshatra", "ashwini"),
            node_type: NodeType::Nakshatra,
            properties: NodeProperties::Nakshatra {
                name: "Ashwini".to_string(),
                index: 0,
                lord: "Ketu".to_string(),
                deity: "Ashwini Kumaras".to_string(),
            },
        });
        g.add_node(Node {
            id: NodeId::global("fixed_star", "spica"),
            node_type: NodeType::FixedStar,
            properties: NodeProperties::FixedStar {
                name: "Spica".to_string(),
                longitude: 203.8,
                latitude: -2.0,
                magnitude: 1.0,
            },
        });
        let output = SurrealEmitter.emit(&g).expect("emit");
        for table in ["sign", "nakshatra", "fixed_star"] {
            assert!(
                output.contains(&format!("UPSERT {table}:")),
                "{table} is global and must be idempotent: {output}"
            );
            assert!(
                !output.contains(&format!("CREATE {table}:")),
                "{table} is global and must not use plain CREATE: {output}"
            );
        }
        assert!(output.contains("CREATE planet:"), "{output}");
        assert!(!output.contains("UPSERT planet:"), "{output}");
    }

    /// With the typed tables there is no way to name an edge endpoint that is
    /// not a node of the graph, so that is refused rather than guessed.
    #[test]
    fn an_edge_to_a_node_not_in_the_graph_is_refused() {
        let mut g = make_test_graph();
        g.add_edge(Edge {
            edge_type: EdgeType::PlacedIn,
            from: NodeId::chart_scoped("test", "planet", "mars"),
            to: NodeId::global("sign", "nowhere"),
            properties: EdgeProperties::None,
        });
        let err = SurrealEmitter.emit(&g).expect_err("dangling edge");
        assert!(err.contains("sign:nowhere"), "{err}");
    }

    #[test]
    fn relate_syntax_is_correct() {
        let graph = make_test_graph();
        let output = SurrealEmitter.emit(&graph).expect("emit");
        // Internal audit finding: edges used to RELATE between records in a
        // `node` table that no statement creates. They must name the typed
        // tables the nodes were created in.
        assert!(
            output.contains(
                "RELATE planet:⟨chart:test:planet:mars⟩->placed_in->sign:⟨sign:capricorn⟩"
            ),
            "edges should RELATE between the typed tables: {output}"
        );
        assert!(
            output.contains(
                "RELATE planet:⟨chart:test:planet:mars⟩->aspects->planet:⟨chart:test:planet:jupiter⟩"
            ),
            "edges should RELATE between the typed tables: {output}"
        );
        assert!(
            !output.contains("node:"),
            "no record may live in an untyped `node` table: {output}"
        );
        assert!(
            output.contains("->placed_in->"),
            "should use placed_in relation table"
        );
        assert!(
            output.contains("->aspects->"),
            "should use aspects relation table"
        );
    }

    #[test]
    fn properties_included_in_surreal_output() {
        let graph = make_test_graph();
        let output = SurrealEmitter.emit(&graph).expect("emit");
        assert!(
            output.contains("longitude = 280.5"),
            "should include longitude"
        );
        assert!(
            output.contains("retrograde = true"),
            "should include retrograde"
        );
        assert!(
            output.contains("aspect_type = 'Trine'"),
            "should include aspect_type"
        );
        assert!(output.contains("orb = 2.3"), "should include orb value");
    }

    /// Same reasoning as the Cypher emitter's: caller-supplied strings reach
    /// here, and escaping only the quote is not enough once backslashes exist.
    #[test]
    fn escaping_survives_backslashes_quotes_and_newlines() {
        assert_eq!(escape_surreal_string("Ma\\"), "Ma\\\\");
        assert_eq!(escape_surreal_string("Ma'rs"), "Ma\\'rs");
        assert_eq!(escape_surreal_string("Ma\nrs"), "Ma\\nrs");
    }

    /// The record ID is wrapped in `⟨...⟩`, and the closing bracket is the one
    /// character that cannot appear inside. `sanitize_surreal_id` replaced
    /// nothing at all through v7.1.1.
    #[test]
    fn a_record_id_cannot_close_its_own_brackets() {
        let out = sanitize_surreal_id("chart:x⟩; DELETE planet; --");
        assert_eq!(out.matches('⟩').count(), 1, "{out}");
        assert!(out.ends_with('⟩'), "{out}");
        assert_eq!(out.matches('⟨').count(), 1, "{out}");
        // The benign case is untouched apart from the wrapper.
        assert_eq!(sanitize_surreal_id("sign:aries"), "⟨sign:aries⟩");
        // A trailing backslash would escape the closing bracket.
        assert_eq!(sanitize_surreal_id("chart:x\\"), "⟨chart:x⟩");
    }
}
