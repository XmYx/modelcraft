//! What a material graph keeps for the node editor and nothing else: a node's header colour and
//! collapsed state, notes on the canvas and the points wires pass through. None of it changes
//! what the graph makes ([`Graph::same_output`]); all of it is bounded and put in range when a
//! graph is loaded ([`Graph::sanitize`]).

use serde::{Deserialize, Serialize};

use crate::{Graph, GraphError, NodeId, clamp_pos};

/// How many swatch colours a node or note may take (1 to this; 0 is none).
pub const SWATCHES: u8 = 8;
/// Most notes on one graph's canvas.
pub const MAX_NOTES: usize = 64;
/// Most characters in a note's text, and in its title.
pub const MAX_NOTE_TEXT: usize = 2000;
pub const MAX_NOTE_TITLE: usize = 64;
/// Smallest and largest note, in canvas units.
pub const NOTE_SIZE: ([f32; 2], [f32; 2]) = ([80.0, 40.0], [1200.0, 1200.0]);
/// Most reroute points on one wire.
pub const MAX_REROUTE_POINTS: usize = 16;

pub(crate) fn is_zero(v: &u8) -> bool {
    *v == 0
}

/// A text box on the canvas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    /// 0 for none, 1 to [`SWATCHES`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub colour: u8,
    /// Its top left, in canvas units.
    pub pos: [f32; 2],
    #[serde(default = "default_note_size")]
    pub size: [f32; 2],
}

fn default_note_size() -> [f32; 2] {
    [220.0, 120.0]
}

impl Note {
    /// The note held to the limits: short title and text, a swatch in range, a place and a size
    /// that are numbers in range.
    pub fn sanitized(mut self) -> Note {
        self.title = self.title.chars().take(MAX_NOTE_TITLE).collect();
        self.text = self.text.chars().take(MAX_NOTE_TEXT).collect();
        self.colour = self.colour.min(SWATCHES);
        self.pos = clamp_pos(self.pos).unwrap_or([0.0, 0.0]);
        let size = if self.size.iter().all(|v| v.is_finite()) { self.size } else { default_note_size() };
        self.size = [size[0].clamp(NOTE_SIZE.0[0], NOTE_SIZE.1[0]), size[1].clamp(NOTE_SIZE.0[1], NOTE_SIZE.1[1])];
        self
    }
}

/// The points the wire into input `input` of `to` passes through, in order from its source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reroute {
    pub to: NodeId,
    pub input: usize,
    pub points: Vec<[f32; 2]>,
}

impl Graph {
    /// Give a node a header colour (0 for none) and collapse or open it.
    pub fn set_look(&mut self, id: NodeId, colour: Option<u8>, collapsed: Option<bool>) -> Result<(), GraphError> {
        let n = self.nodes.iter_mut().find(|n| n.id == id).ok_or(GraphError::NoNode(id))?;
        if let Some(c) = colour {
            n.colour = c.min(SWATCHES);
        }
        if let Some(c) = collapsed {
            n.collapsed = c;
        }
        Ok(())
    }

    /// Mute a node (it passes its first input through) or turn it back on. This changes what the
    /// graph makes; the surface node cannot be muted.
    pub fn set_mute(&mut self, id: NodeId, muted: bool) -> Result<(), GraphError> {
        let n = self.nodes.iter_mut().find(|n| n.id == id).ok_or(GraphError::NoNode(id))?;
        if muted && matches!(n.kind, crate::NodeKind::Surface { .. }) {
            return Err(GraphError::Invalid("the surface node cannot be muted".into()));
        }
        n.muted = muted;
        Ok(())
    }

    /// Add a note, or replace the one with the same id. Returns its id (a new one for `id` 0).
    pub fn set_note(&mut self, mut note: Note) -> Result<u32, GraphError> {
        if let Some(old) = self.notes.iter_mut().find(|n| n.id == note.id && note.id != 0) {
            *old = note.sanitized();
            return Ok(old.id);
        }
        if self.notes.len() >= MAX_NOTES {
            return Err(GraphError::Invalid(format!("a graph holds at most {MAX_NOTES} notes")));
        }
        note.id = self.notes.iter().map(|n| n.id).max().map_or(1, |m| m.saturating_add(1));
        let id = note.id;
        self.notes.push(note.sanitized());
        Ok(id)
    }

    pub fn remove_note(&mut self, id: u32) -> Result<(), GraphError> {
        let before = self.notes.len();
        self.notes.retain(|n| n.id != id);
        if self.notes.len() == before { Err(GraphError::Invalid(format!("no note {id}"))) } else { Ok(()) }
    }

    /// The reroute points of the wire into `input` of `to` (empty for none).
    pub fn reroute(&self, to: NodeId, input: usize) -> &[[f32; 2]] {
        self.reroutes.iter().find(|r| r.to == to && r.input == input).map_or(&[], |r| r.points.as_slice())
    }

    /// Set the points the wire into `input` of `to` passes through; empty takes them away. The
    /// input must be linked.
    pub fn set_reroute(&mut self, to: NodeId, input: usize, points: Vec<[f32; 2]>) -> Result<(), GraphError> {
        let linked = self.get(to).and_then(|n| n.inputs.get(input).copied().flatten()).is_some();
        if !linked {
            return Err(GraphError::NoInput(to, input));
        }
        if points.len() > MAX_REROUTE_POINTS {
            return Err(GraphError::Invalid(format!("a wire passes through at most {MAX_REROUTE_POINTS} points")));
        }
        self.reroutes.retain(|r| !(r.to == to && r.input == input));
        let points: Vec<[f32; 2]> = points.into_iter().filter_map(clamp_pos).collect();
        if !points.is_empty() {
            self.reroutes.push(Reroute { to, input, points });
        }
        Ok(())
    }

    /// Notes and reroutes held to the limits: at most [`MAX_NOTES`] notes with unique ids, and
    /// reroutes only on inputs that are linked, one entry each, at most [`MAX_REROUTE_POINTS`]
    /// points in range.
    pub(crate) fn tidy_layout(&mut self) {
        self.notes.truncate(MAX_NOTES);
        let mut seen = std::collections::HashSet::new();
        self.notes = std::mem::take(&mut self.notes).into_iter().filter(|n| n.id != 0 && seen.insert(n.id)).map(Note::sanitized).collect();
        let all = std::mem::take(&mut self.reroutes);
        let linked = |to: NodeId, input: usize| self.get(to).and_then(|n| n.inputs.get(input).copied().flatten()).is_some();
        let mut kept: Vec<Reroute> = Vec::new();
        for mut r in all {
            if !linked(r.to, r.input) || kept.iter().any(|k| k.to == r.to && k.input == r.input) {
                continue;
            }
            r.points.truncate(MAX_REROUTE_POINTS);
            r.points = r.points.into_iter().filter_map(clamp_pos).collect();
            if !r.points.is_empty() {
                kept.push(r);
            }
        }
        self.reroutes = kept;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NodeKind;

    fn graph() -> (Graph, NodeId, NodeId) {
        let mut g = Graph::with_surface();
        let surface = g.surface().map_or(0, |n| n.id);
        let v = g.add(NodeKind::Value { value: 0.3 }).unwrap();
        g.link(surface, 2, Some(v)).unwrap();
        (g, surface, v)
    }

    #[test]
    fn layout_never_changes_what_the_graph_makes() {
        let (mut g, surface, v) = graph();
        let before = g.clone();
        g.set_look(v, Some(3), Some(true)).unwrap();
        g.set_note(Note { id: 0, title: "Why".into(), text: "Rough on the left".into(), colour: 2, pos: [10.0, 10.0], size: [200.0, 100.0] }).unwrap();
        g.set_reroute(surface, 2, vec![[50.0, 80.0]]).unwrap();
        assert!(g.same_output(&before));
        assert_eq!(g.get(v).unwrap().colour, 3);
        assert!(g.get(v).unwrap().collapsed);
        assert_eq!(g.reroute(surface, 2), &[[50.0, 80.0]]);
        // A colour past the swatches is held to the last.
        g.set_look(v, Some(200), None).unwrap();
        assert_eq!(g.get(v).unwrap().colour, SWATCHES);
    }

    #[test]
    fn notes_are_capped_in_number_and_length() {
        let mut g = Graph::with_surface();
        let long = "x".repeat(MAX_NOTE_TEXT + 500);
        let id = g.set_note(Note { id: 0, title: "t".repeat(300), text: long, colour: 99, pos: [f32::NAN, 1.0], size: [1.0, 1e9] }).unwrap();
        let n = g.notes.iter().find(|n| n.id == id).unwrap();
        assert_eq!(n.text.chars().count(), MAX_NOTE_TEXT);
        assert_eq!(n.title.chars().count(), MAX_NOTE_TITLE);
        assert_eq!(n.colour, SWATCHES);
        assert_eq!(n.pos, [0.0, 0.0]);
        assert_eq!(n.size, [NOTE_SIZE.0[0], NOTE_SIZE.1[1]]);
        for _ in 1..MAX_NOTES {
            g.set_note(Note { id: 0, title: String::new(), text: String::new(), colour: 0, pos: [0.0, 0.0], size: [100.0, 60.0] }).unwrap();
        }
        assert_eq!(g.notes.len(), MAX_NOTES);
        assert!(
            g.set_note(Note { id: 0, title: String::new(), text: String::new(), colour: 0, pos: [0.0, 0.0], size: [100.0, 60.0] }).is_err(),
            "the 65th is refused"
        );
        // Editing one in place is not adding one.
        let mut first = g.notes[0].clone();
        first.text = "changed".into();
        assert_eq!(g.set_note(first).unwrap(), id);
        g.remove_note(id).unwrap();
        assert_eq!(g.notes.len(), MAX_NOTES - 1);
    }

    #[test]
    fn reroutes_follow_their_wire_and_are_bounded() {
        let (mut g, surface, v) = graph();
        assert!(g.set_reroute(surface, 0, vec![[1.0, 1.0]]).is_err(), "an unlinked input has no wire");
        assert!(g.set_reroute(surface, 2, vec![[0.0, 0.0]; MAX_REROUTE_POINTS + 1]).is_err());
        g.set_reroute(surface, 2, vec![[1.0, 1.0], [f32::NAN, 0.0], [2.0, 2.0]]).unwrap();
        assert_eq!(g.reroute(surface, 2).len(), 2, "a point that is not a number is dropped");
        // Unlinking, relinking elsewhere or removing the source takes the points away.
        g.link(surface, 2, None).unwrap();
        assert!(g.reroute(surface, 2).is_empty());
        g.link(surface, 2, Some(v)).unwrap();
        g.set_reroute(surface, 2, vec![[1.0, 1.0]]).unwrap();
        g.remove(v).unwrap();
        assert!(g.reroutes.is_empty());
    }

    #[test]
    fn a_graph_saved_before_layout_fields_loads_and_hostile_layout_is_tidied() {
        // A graph with no layout is written without the new fields, as files before them were,
        // and such a file loads with their defaults.
        let old = serde_json::to_string(&Graph::with_surface()).unwrap();
        assert!(!old.contains("notes") && !old.contains("reroutes") && !old.contains("\"colour\"") && !old.contains("collapsed"), "{old}");
        let g: Graph = serde_json::from_str(&old).unwrap();
        assert!(g.notes.is_empty() && g.reroutes.is_empty());
        assert!(g.nodes.iter().all(|n| n.colour == 0 && !n.collapsed));
        // A file with a reroute on an unlinked input, duplicate note ids and too many notes.
        let mut bad = serde_json::to_value(Graph::with_surface()).unwrap();
        let note = serde_json::json!({"id": 7, "title": "a", "text": "b", "pos": [0.0, 0.0]});
        bad["notes"] = serde_json::Value::Array(vec![note; MAX_NOTES + 10]);
        bad["reroutes"] = serde_json::json!([{"to": 0, "input": 0, "points": [[1.0, 1.0]]}]);
        let g: Graph = serde_json::from_value(bad).unwrap();
        assert_eq!(g.notes.len(), 1, "one note per id");
        assert!(g.reroutes.is_empty(), "no wire, no points");
    }
}

#[cfg(test)]
mod mute_tests {
    use crate::{Graph, NodeKind};

    #[test]
    fn a_muted_node_passes_its_first_input_through() {
        let mut g = Graph::with_surface();
        let surface = g.surface().map_or(0, |n| n.id);
        let v = g.add(NodeKind::Value { value: 0.2 }).unwrap();
        let m = g.add(NodeKind::Math { op: crate::MathOp::Add }).unwrap();
        g.link(m, 0, Some(v)).unwrap();
        g.link(surface, 2, Some(m)).unwrap();
        let images = crate::NoImages;
        let on = g.evaluate(m, 1, &images).unwrap();
        let before = g.clone();
        g.set_mute(m, true).unwrap();
        assert!(!g.same_output(&before), "muting changes what the graph makes");
        let off = g.evaluate(m, 1, &images).unwrap();
        let v_alone = g.evaluate(v, 1, &images).unwrap();
        assert_ne!(on.rgb, off.rgb);
        assert_eq!(off.rgb, v_alone.rgb, "the muted add hands its first input on");
        // Nothing linked into it: mid grey.
        g.link(m, 0, None).unwrap();
        let grey = g.evaluate(m, 1, &images).unwrap();
        assert!(grey.rgb.iter().all(|p| *p == [0.5; 3]), "{grey:?}");
        // The surface cannot be muted; turning a node back on restores the output.
        assert!(g.set_mute(surface, true).is_err());
        g.link(m, 0, Some(v)).unwrap();
        g.set_mute(m, false).unwrap();
        assert!(g.same_output(&before));
    }

    #[test]
    fn a_graph_saved_before_mute_loads_unmuted() {
        let mut g = Graph::with_surface();
        g.add(NodeKind::Value { value: 0.3 }).unwrap();
        let text = serde_json::to_string(&g).unwrap();
        assert!(!text.contains("muted"), "{text}");
        let back: Graph = serde_json::from_str(&text).unwrap();
        assert!(back.nodes.iter().all(|n| !n.muted));
    }
}
