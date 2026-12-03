// Copyright © 2026 ArthIQ Labs LLC. All rights reserved.
// Vedaksha — Vision from Vedas
// SPDX-License-Identifier: BUSL-1.1
// Contact: info@arthiq.net | https://vedaksha.net

//! JSON-LD emitter.
//!
//! Emits a JSON-LD document with `@context` (vedaksha ontology namespace)
//! and `@graph` array containing all nodes with `@type` and `@id`.

use super::GraphEmitter;
use crate::{ChartGraph, EdgeProperties, EdgeType, Node, NodeProperties, NodeType};

#[cfg(not(feature = "std"))]
use alloc::string::String;

/// Emits `ChartGraph` as a JSON-LD document.
pub struct JsonLdEmitter;

const ONTOLOGY_BASE: &str = "https://vedaksha.net/ontology/";

impl GraphEmitter for JsonLdEmitter {
    type Output = String;

    fn emit(&self, graph: &ChartGraph) -> Result<String, String> {
        let context = build_context();
        let graph_array = build_graph_array(graph);

        let doc = serde_json::json!({
            "@context": context,
            "@graph": graph_array,
        });

        serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())
    }
}

fn build_context() -> serde_json::Value {
    serde_json::json!({
        // Property keys (`name`, `longitude`, `from`, `to`, `orb`, ...) are not
        // listed as terms. Without `@vocab` a JSON-LD processor drops any key
        // that is neither a term nor an IRI, so they would vanish on expansion;
        // with it each expands to `ONTOLOGY_BASE` + key, the same namespace the
        // class and relation terms below resolve into.
        "@vocab": ONTOLOGY_BASE,
        "vedaksha": ONTOLOGY_BASE,
        "xsd": "http://www.w3.org/2001/XMLSchema#",
        "Chart": "vedaksha:Chart",
        "Planet": "vedaksha:Planet",
        "Sign": "vedaksha:Sign",
        "House": "vedaksha:House",
        "Nakshatra": "vedaksha:Nakshatra",
        "Pada": "vedaksha:Pada",
        "Pattern": "vedaksha:Pattern",
        "DashaPeriod": "vedaksha:DashaPeriod",
        "FixedStar": "vedaksha:FixedStar",
        "PlacedIn": "vedaksha:PlacedIn",
        "Occupies": "vedaksha:Occupies",
        "Aspects": "vedaksha:Aspects",
        "Rules": "vedaksha:Rules",
        "Disposits": "vedaksha:Disposits",
        "CuspOf": "vedaksha:CuspOf",
        "BelongsTo": "vedaksha:BelongsTo",
        "PartOfPattern": "vedaksha:PartOfPattern",
        "InNakshatra": "vedaksha:InNakshatra",
        "ConjunctStar": "vedaksha:ConjunctStar",
        "DashaLord": "vedaksha:DashaLord",
        "ContainsPeriod": "vedaksha:ContainsPeriod",
    })
}

fn build_graph_array(graph: &ChartGraph) -> serde_json::Value {
    let mut items: Vec<serde_json::Value> = Vec::new();

    // Nodes
    for node in &graph.nodes {
        items.push(node_to_jsonld(node));
    }

    // Edges as reified triples
    for edge in &graph.edges {
        let edge_type = edge_type_term(edge.edge_type);
        let mut obj = serde_json::json!({
            "@type": edge_type,
            "from": { "@id": edge.from.to_string() },
            "to": { "@id": edge.to.to_string() },
        });

        match &edge.properties {
            EdgeProperties::None => {}
            EdgeProperties::Aspect {
                aspect_type,
                orb,
                applying,
                strength,
            } => {
                obj["aspectType"] = serde_json::Value::String(aspect_type.clone());
                obj["orb"] = serde_json::json!(orb);
                obj["applying"] = serde_json::json!(applying);
                obj["strength"] = serde_json::json!(strength);
            }
            EdgeProperties::StarConjunction { orb } => {
                obj["orb"] = serde_json::json!(orb);
            }
        }

        items.push(obj);
    }

    serde_json::Value::Array(items)
}

#[allow(clippy::too_many_lines)]
fn node_to_jsonld(node: &Node) -> serde_json::Value {
    let type_term = node_type_term(node.node_type);
    let id = node.id.to_string();

    let mut obj = serde_json::json!({
        "@type": type_term,
        "@id": id,
    });

    // Merge in type-specific properties
    match &node.properties {
        NodeProperties::Chart {
            julian_day,
            latitude,
            longitude,
            classification,
        } => {
            obj["julianDay"] = serde_json::json!(julian_day);
            obj["latitude"] = serde_json::json!(latitude);
            obj["longitude"] = serde_json::json!(longitude);
            obj["classification"] = serde_json::Value::String(format!("{classification:?}"));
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
            obj["name"] = serde_json::Value::String(name.clone());
            obj["longitude"] = serde_json::json!(longitude);
            obj["latitude"] = serde_json::json!(latitude);
            obj["distance"] = serde_json::json!(distance);
            obj["speed"] = serde_json::json!(speed);
            obj["retrograde"] = serde_json::json!(retrograde);
            obj["signIndex"] = serde_json::json!(sign_index);
            obj["house"] = serde_json::json!(house);
        }
        NodeProperties::Sign {
            name,
            index,
            element,
            modality,
        } => {
            obj["name"] = serde_json::Value::String(name.clone());
            obj["index"] = serde_json::json!(index);
            obj["element"] = serde_json::Value::String(element.clone());
            obj["modality"] = serde_json::Value::String(modality.clone());
        }
        NodeProperties::House {
            number,
            cusp_longitude,
            system,
        } => {
            obj["number"] = serde_json::json!(number);
            obj["cuspLongitude"] = serde_json::json!(cusp_longitude);
            obj["system"] = serde_json::Value::String(system.clone());
        }
        NodeProperties::Nakshatra {
            name,
            index,
            lord,
            deity,
        } => {
            obj["name"] = serde_json::Value::String(name.clone());
            obj["index"] = serde_json::json!(index);
            obj["lord"] = serde_json::Value::String(lord.clone());
            obj["deity"] = serde_json::Value::String(deity.clone());
        }
        NodeProperties::Pada {
            nakshatra_index,
            pada_number,
            start_longitude,
        } => {
            obj["nakshatraIndex"] = serde_json::json!(nakshatra_index);
            obj["padaNumber"] = serde_json::json!(pada_number);
            obj["startLongitude"] = serde_json::json!(start_longitude);
        }
        NodeProperties::Pattern {
            pattern_type,
            description,
        } => {
            obj["patternType"] = serde_json::Value::String(pattern_type.clone());
            obj["description"] = serde_json::Value::String(description.clone());
        }
        NodeProperties::DashaPeriod {
            lord,
            level,
            start_jd,
            end_jd,
            duration_days,
        } => {
            obj["lord"] = serde_json::Value::String(lord.clone());
            obj["level"] = serde_json::json!(level);
            obj["startJd"] = serde_json::json!(start_jd);
            obj["endJd"] = serde_json::json!(end_jd);
            obj["durationDays"] = serde_json::json!(duration_days);
        }
        NodeProperties::FixedStar {
            name,
            longitude,
            latitude,
            magnitude,
        } => {
            obj["name"] = serde_json::Value::String(name.clone());
            obj["longitude"] = serde_json::json!(longitude);
            obj["latitude"] = serde_json::json!(latitude);
            obj["magnitude"] = serde_json::json!(magnitude);
        }
    }

    obj
}

fn node_type_term(t: NodeType) -> &'static str {
    match t {
        NodeType::Chart => "Chart",
        NodeType::Planet => "Planet",
        NodeType::Sign => "Sign",
        NodeType::House => "House",
        NodeType::Nakshatra => "Nakshatra",
        NodeType::Pada => "Pada",
        NodeType::Pattern => "Pattern",
        NodeType::DashaPeriod => "DashaPeriod",
        NodeType::FixedStar => "FixedStar",
    }
}

fn edge_type_term(t: EdgeType) -> &'static str {
    match t {
        EdgeType::PlacedIn => "PlacedIn",
        EdgeType::Occupies => "Occupies",
        EdgeType::Aspects => "Aspects",
        EdgeType::Rules => "Rules",
        EdgeType::Disposits => "Disposits",
        EdgeType::CuspOf => "CuspOf",
        EdgeType::BelongsTo => "BelongsTo",
        EdgeType::PartOfPattern => "PartOfPattern",
        EdgeType::InNakshatra => "InNakshatra",
        EdgeType::ConjunctStar => "ConjunctStar",
        EdgeType::DashaLord => "DashaLord",
        EdgeType::ContainsPeriod => "ContainsPeriod",
    }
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

        g.add_edge(Edge {
            edge_type: EdgeType::PlacedIn,
            from: NodeId::chart_scoped("test", "planet", "mars"),
            to: NodeId::global("sign", "capricorn"),
            properties: EdgeProperties::None,
        });

        g
    }

    #[test]
    fn output_has_context() {
        let graph = make_test_graph();
        let output = JsonLdEmitter.emit(&graph).expect("emit");
        let parsed: serde_json::Value = serde_json::from_str(&output).expect("valid JSON");
        assert!(
            parsed["@context"].is_object(),
            "should have @context object"
        );
        assert_eq!(
            parsed["@context"]["vedaksha"],
            serde_json::Value::String(ONTOLOGY_BASE.to_string()),
            "context should include vedaksha namespace"
        );
    }

    #[test]
    fn output_has_graph_array() {
        let graph = make_test_graph();
        let output = JsonLdEmitter.emit(&graph).expect("emit");
        let parsed: serde_json::Value = serde_json::from_str(&output).expect("valid JSON");
        assert!(parsed["@graph"].is_array(), "should have @graph array");
        // 2 nodes + 1 edge
        assert_eq!(
            parsed["@graph"].as_array().unwrap().len(),
            3,
            "graph array should contain 2 nodes + 1 edge"
        );
    }

    #[test]
    fn nodes_have_type_and_id() {
        let graph = make_test_graph();
        let output = JsonLdEmitter.emit(&graph).expect("emit");
        let parsed: serde_json::Value = serde_json::from_str(&output).expect("valid JSON");
        let graph_arr = parsed["@graph"].as_array().unwrap();

        // Find the planet node
        let planet = graph_arr
            .iter()
            .find(|item| item["@type"] == "Planet")
            .expect("should find Planet node");

        assert!(planet["@id"].is_string(), "Planet node should have @id");
        assert!(
            planet["@id"].as_str().unwrap().contains("mars"),
            "Planet @id should reference mars"
        );
        assert_eq!(
            planet["@type"], "Planet",
            "Planet node should have @type = Planet"
        );

        // Verify the sign node
        let sign = graph_arr
            .iter()
            .find(|item| item["@type"] == "Sign")
            .expect("should find Sign node");

        assert!(sign["@id"].is_string(), "Sign node should have @id");
        assert_eq!(sign["@type"], "Sign", "Sign node should have @type = Sign");
    }

    /// Internal audit finding: the context defined the class and relation
    /// terms but no `@vocab`, and a JSON-LD processor drops every key that is
    /// neither a term nor an IRI. The property keys (`name`, `longitude`, `from`,
    /// `to`, `orb`, ...) therefore vanished on expansion, leaving typed ids.
    ///
    /// Without a processor in the build, this checks the rule the processor
    /// applies: every key the emitter writes, for every node and edge property
    /// variant, must be a term the context defines or fall under an `@vocab`
    /// rooted at the ontology base.
    #[test]
    fn every_key_the_emitter_writes_survives_expansion() {
        let mut g = make_test_graph();
        let mut add = |type_name: &str, node_type: NodeType, properties: NodeProperties| {
            g.add_node(Node {
                id: NodeId::global("x", type_name),
                node_type,
                properties,
            });
        };
        add(
            "chart",
            NodeType::Chart,
            NodeProperties::Chart {
                julian_day: 2_451_545.0,
                latitude: 28.6,
                longitude: 77.2,
                classification: DataClassification::Anonymous,
            },
        );
        add(
            "house",
            NodeType::House,
            NodeProperties::House {
                number: 1,
                cusp_longitude: 10.0,
                system: "WholeSign".to_string(),
            },
        );
        add(
            "nakshatra",
            NodeType::Nakshatra,
            NodeProperties::Nakshatra {
                name: "Ashwini".to_string(),
                index: 0,
                lord: "Ketu".to_string(),
                deity: "Ashwini Kumaras".to_string(),
            },
        );
        add(
            "pada",
            NodeType::Pada,
            NodeProperties::Pada {
                nakshatra_index: 0,
                pada_number: 1,
                start_longitude: 0.0,
            },
        );
        add(
            "pattern",
            NodeType::Pattern,
            NodeProperties::Pattern {
                pattern_type: "GrandTrine".to_string(),
                description: "d".to_string(),
            },
        );
        add(
            "dasha",
            NodeType::DashaPeriod,
            NodeProperties::DashaPeriod {
                lord: "Moon".to_string(),
                level: 1,
                start_jd: 1.0,
                end_jd: 2.0,
                duration_days: 1.0,
            },
        );
        add(
            "star",
            NodeType::FixedStar,
            NodeProperties::FixedStar {
                name: "Spica".to_string(),
                longitude: 203.8,
                latitude: -2.0,
                magnitude: 1.0,
            },
        );
        g.add_edge(Edge {
            edge_type: EdgeType::Aspects,
            from: NodeId::global("x", "chart"),
            to: NodeId::global("x", "house"),
            properties: EdgeProperties::Aspect {
                aspect_type: "Trine".to_string(),
                orb: 1.0,
                applying: true,
                strength: 0.5,
            },
        });
        g.add_edge(Edge {
            edge_type: EdgeType::ConjunctStar,
            from: NodeId::global("x", "chart"),
            to: NodeId::global("x", "star"),
            properties: EdgeProperties::StarConjunction { orb: 0.5 },
        });

        let output = JsonLdEmitter.emit(&g).expect("emit");
        let parsed: serde_json::Value = serde_json::from_str(&output).expect("valid JSON");
        let context = parsed["@context"].as_object().expect("context object");
        let vocab = context.get("@vocab").and_then(serde_json::Value::as_str);

        let mut keys = std::collections::BTreeSet::new();
        for item in parsed["@graph"].as_array().expect("graph array") {
            for key in item.as_object().expect("object").keys() {
                if !key.starts_with('@') {
                    keys.insert(key.clone());
                }
            }
        }
        // Guard the probe: the keys this test is about must actually be in play.
        for expected in [
            "name",
            "longitude",
            "from",
            "to",
            "orb",
            "aspectType",
            "julianDay",
        ] {
            assert!(
                keys.contains(expected),
                "probe never saw {expected}: {keys:?}"
            );
        }
        for key in &keys {
            assert!(
                context.contains_key(key) || vocab == Some(ONTOLOGY_BASE),
                "key {key:?} is neither a defined term nor covered by an @vocab rooted at \
                 {ONTOLOGY_BASE}, so a JSON-LD processor would drop it"
            );
        }
    }
}
