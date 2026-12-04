//! kittest tests of the node-graph editor on a small host graph: the tree (roles, names,
//! states), keyboard linking and unlinking, moving and removing nodes, the node browser, the
//! limits, and undo through the host.

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::node_editor::{Edit, Entry, GraphSource, GroupInfo, Limits, Link, NodeEditor, NodeInfo, Part};

/// A host graph: nodes with one output and two inputs, and links that may not loop.
#[derive(Clone, Debug, Default, PartialEq)]
struct Toy {
    nodes: Vec<(u64, String, Option<[f32; 2]>)>,
    links: Vec<Link>,
    next: u64,
    /// Copied nodes (title, place) and the links among them by index.
    clip: Option<(Vec<(String, Option<[f32; 2]>)>, Vec<(usize, usize, usize, usize)>)>,
    groups: Vec<GroupInfo>,
}

impl Toy {
    fn add(&mut self, title: &str) -> u64 {
        let id = self.next;
        self.next += 1;
        self.nodes.push((id, title.to_string(), None));
        id
    }

    fn reaches(&self, from: u64, to: u64) -> bool {
        let mut stack = vec![from];
        let mut seen = std::collections::HashSet::new();
        while let Some(n) = stack.pop() {
            if n == to {
                return true;
            }
            if seen.insert(n) {
                stack.extend(self.links.iter().filter(|l| l.to == n).map(|l| l.from));
            }
        }
        false
    }

    fn apply(&mut self, e: &Edit) {
        match e {
            Edit::Add { kind, pos } => {
                let id = self.add(kind);
                if let Some(n) = self.nodes.iter_mut().find(|n| n.0 == id) {
                    n.2 = Some(*pos);
                }
            }
            Edit::AddLinked { kind, pos, from, into } => {
                let id = self.add(kind);
                if let Some(n) = self.nodes.iter_mut().find(|n| n.0 == id) {
                    n.2 = Some(*pos);
                }
                if let Some((f, o)) = from {
                    self.apply(&Edit::Link(Link { from: *f, output: *o, to: id, input: 0 }));
                }
                if let Some((t, i)) = into {
                    self.apply(&Edit::Link(Link { from: id, output: 0, to: *t, input: *i }));
                }
            }
            Edit::Remove(id) => {
                self.nodes.retain(|n| n.0 != *id);
                self.links.retain(|l| l.from != *id && l.to != *id);
            }
            Edit::Link(l) => {
                self.links.retain(|x| !(x.to == l.to && x.input == l.input));
                self.links.push(*l);
            }
            Edit::Unlink { to, input } => self.links.retain(|x| !(x.to == *to && x.input == *input)),
            Edit::Move { node, pos } => {
                if let Some(n) = self.nodes.iter_mut().find(|n| n.0 == *node) {
                    n.2 = Some(*pos);
                }
            }
            Edit::Group(ids) => {
                for g in &mut self.groups {
                    g.nodes.retain(|n| !ids.contains(n));
                }
                self.groups.retain(|g| !g.nodes.is_empty());
                let id = self.groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
                self.groups.push(GroupInfo { id, title: format!("Group {id}"), nodes: ids.clone(), collapsed: false });
            }
            Edit::Ungroup(id) => self.groups.retain(|g| g.id != *id),
            Edit::Collapse { group, collapsed } => self.groups.iter_mut().filter(|g| g.id == *group).for_each(|g| g.collapsed = *collapsed),
            Edit::RenameGroup { group, title } => self.groups.iter_mut().filter(|g| g.id == *group).for_each(|g| g.title = title.clone()),
            Edit::Copy(ids) => self.clip = Some(self.copy(ids)),
            Edit::Look { .. } | Edit::Note(_) | Edit::RemoveNote(_) | Edit::Reroute { .. } | Edit::Mute { .. } => {}
            Edit::Paste { pos } => {
                if let Some(c) = self.clip.clone() {
                    self.paste(&c, Some(*pos));
                }
            }
            Edit::Duplicate(ids) => {
                let c = self.copy(ids);
                self.paste(&c, None);
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn copy(&self, ids: &[u64]) -> (Vec<(String, Option<[f32; 2]>)>, Vec<(usize, usize, usize, usize)>) {
        let kept: Vec<&(u64, String, Option<[f32; 2]>)> = self.nodes.iter().filter(|n| ids.contains(&n.0)).collect();
        let at = |id: u64| kept.iter().position(|n| n.0 == id);
        let links = self.links.iter().filter_map(|l| Some((at(l.from)?, l.output, at(l.to)?, l.input))).collect();
        (kept.iter().map(|n| (n.1.clone(), n.2)).collect(), links)
    }

    #[allow(clippy::type_complexity)]
    fn paste(&mut self, c: &(Vec<(String, Option<[f32; 2]>)>, Vec<(usize, usize, usize, usize)>), at: Option<[f32; 2]>) {
        let ids: Vec<u64> =
            c.0.iter()
                .map(|(t, p)| {
                    let id = self.add(&format!("{t} copy"));
                    if let Some(n) = self.nodes.iter_mut().find(|n| n.0 == id) {
                        n.2 = at.or(p.map(|p| [p[0] + 40.0, p[1] + 40.0]));
                    }
                    id
                })
                .collect();
        for (f, o, t, i) in &c.1 {
            self.links.push(Link { from: ids[*f], output: *o, to: ids[*t], input: *i });
        }
    }
}

impl GraphSource for Toy {
    fn nodes(&self) -> Vec<NodeInfo> {
        self.nodes
            .iter()
            .map(|(id, title, pos)| NodeInfo {
                id: *id,
                title: title.clone(),
                kind: "Toy".into(),
                inputs: vec!["Left".into(), "Right".into()],
                outputs: vec!["Out".into()],
                pos: *pos,
                ..Default::default()
            })
            .collect()
    }

    fn links(&self) -> Vec<Link> {
        self.links.clone()
    }

    fn can_link(&self, l: &Link) -> bool {
        l.from != l.to && !self.reaches(l.from, l.to)
    }

    fn can_paste(&self) -> bool {
        self.clip.is_some()
    }

    fn groups(&self) -> Vec<GroupInfo> {
        self.groups.clone()
    }

    fn catalog(&self) -> Vec<Entry> {
        [("Wave", "Sources"), ("Noise", "Sources"), ("Clamp", "Maths"), ("Remap", "Maths")]
            .iter()
            .map(|(t, c)| Entry { id: t.to_string(), title: t.to_string(), category: c.to_string() })
            .collect()
    }
}

struct State {
    graph: Toy,
    editor: NodeEditor,
    limits: Limits,
    /// Whole graphs before each edit, as a host's undo keeps them.
    undo: Vec<Toy>,
}

fn harness(graph: Toy) -> Harness<'static, State> {
    let state = State { graph, editor: NodeEditor::default(), limits: Limits::default(), undo: Vec::new() };
    Harness::builder().with_context_setup(crate::framework::install_headless).with_size(egui::vec2(900.0, 600.0)).build_ui_state(
        |ui, s: &mut State| {
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z))
                && let Some(g) = s.undo.pop()
            {
                s.graph = g;
            }
            // The edits of one frame are one action: one undo step.
            let edits = s.editor.show(ui, "toy", &s.graph, s.limits);
            if edits.iter().any(|e| !matches!(e, Edit::Copy(_))) {
                s.undo.push(s.graph.clone());
            }
            for e in edits {
                s.graph.apply(&e);
            }
        },
        state,
    )
}

fn two() -> Toy {
    let mut g = Toy::default();
    g.add("Alpha");
    g.add("Beta");
    g
}

fn focus(h: &mut Harness<'static, State>, part: Part) {
    h.state_mut().editor.focus(part);
    h.run();
    h.run();
}

fn focused_label(h: &Harness<'static, State>) -> String {
    h.query_all(egui_kittest::kittest::by()).find(|n| n.is_focused()).and_then(|n| n.accesskit_node().label()).unwrap_or_default()
}

fn press(h: &mut Harness<'static, State>, k: Key) {
    h.key_press(k);
    h.run();
    h.run();
}

#[test]
fn nodes_and_ports_are_in_the_tree_with_roles_names_and_state() {
    let mut h = harness(two());
    h.run();
    h.get_by_role_and_label(Role::Canvas, "Node graph, 2 nodes and 0 links");
    h.get_by_role_and_label(Role::Group, "Alpha, Toy node");
    h.get_by_role_and_label(Role::Button, "Left input of Beta, not linked");
    h.get_by_role_and_label(Role::Button, "Out output of Alpha, 0 links");
    // Tab walks from a node into its ports.
    focus(&mut h, Part::Node(0));
    assert_eq!(focused_label(&h), "Alpha, Toy node");
    press(&mut h, Key::Tab);
    assert_eq!(focused_label(&h), "Left input of Alpha, not linked");
    // Enter on a node selects it, and the tree says so.
    focus(&mut h, Part::Node(0));
    press(&mut h, Key::Enter);
    assert!(h.get_by_role_and_label(Role::Group, "Alpha, Toy node").accesskit_node().is_selected() == Some(true));
    assert_eq!(h.state().editor.announcement, "Alpha selected");
}

#[test]
fn a_link_is_made_and_removed_from_the_keyboard_and_undone() {
    let mut h = harness(two());
    h.run();
    // Enter on Alpha's output starts a link; Enter on Beta's Right input ends it.
    focus(&mut h, Part::Output(0, 0));
    press(&mut h, Key::Enter);
    assert_eq!(h.state().editor.pending, Some((0, 0)));
    assert!(h.get_by_role_and_label(Role::Button, "Out output of Alpha, 0 links").accesskit_node().is_selected() == Some(true), "the start of the link shows");
    assert!(h.state().editor.announcement.starts_with("Linking from Out of Alpha"));
    focus(&mut h, Part::Input(1, 1));
    press(&mut h, Key::Enter);
    assert_eq!(h.state().graph.links, vec![Link { from: 0, output: 0, to: 1, input: 1 }]);
    assert_eq!(h.state().editor.pending, None);
    h.get_by_role_and_label(Role::Button, "Right input of Beta, linked from Alpha");
    assert_eq!(h.state().editor.announcement, "Right of Beta linked from Alpha");
    // A link back the other way would loop: refused, and said so.
    focus(&mut h, Part::Output(1, 0));
    press(&mut h, Key::Enter);
    focus(&mut h, Part::Input(0, 0));
    press(&mut h, Key::Enter);
    assert_eq!(h.state().graph.links.len(), 1);
    assert!(h.state().editor.announcement.starts_with("Not linked"), "{}", h.state().editor.announcement);
    // Delete on the linked input removes the link; undo brings it back.
    focus(&mut h, Part::Input(1, 1));
    press(&mut h, Key::Delete);
    assert!(h.state().graph.links.is_empty());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().graph.links.len(), 1, "undo restores the link");
}

#[test]
fn esc_cancels_a_link_being_made_and_keeps_the_focus() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Output(0, 0));
    press(&mut h, Key::Enter);
    press(&mut h, Key::Escape);
    assert_eq!(h.state().editor.pending, None);
    assert_eq!(h.state().editor.announcement, "Link cancelled");
    assert_eq!(focused_label(&h), "Out output of Alpha, 0 links");
    assert!(h.state().graph.links.is_empty());
}

#[test]
fn nodes_move_and_go_from_the_keyboard() {
    let mut h = harness(two());
    h.run();
    let before = crate::node_editor::layout(&h.state().graph.nodes(), &[])[&1];
    focus(&mut h, Part::Node(1));
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::ArrowDown);
    let pos = h.state().graph.nodes.iter().find(|n| n.0 == 1).and_then(|n| n.2).unwrap();
    assert_eq!(pos, [before[0] + crate::node_editor::NUDGE, before[1] + crate::node_editor::NUDGE]);
    assert_eq!(h.state().undo.len(), 2, "each move is a step");
    assert_eq!(focused_label(&h), "Beta, Toy node", "arrows move the node, not the focus");
    press(&mut h, Key::Delete);
    assert_eq!(h.state().graph.nodes.len(), 1);
    assert_eq!(h.state().editor.announcement, "Beta removed");
    assert!(focused_label(&h).starts_with("Node graph"), "the focus goes back to the canvas");
}

#[test]
fn the_canvas_pans_and_zooms_from_the_keyboard() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Canvas);
    press(&mut h, Key::ArrowRight);
    assert!(h.state().editor.pan.x > 0.0);
    press(&mut h, Key::Plus);
    assert!(h.state().editor.zoom > 1.0);
    press(&mut h, Key::Num0);
    assert_eq!((h.state().editor.pan, h.state().editor.zoom), (egui::Vec2::ZERO, 1.0));
    assert!(h.state().undo.is_empty(), "the view is not an edit");
    assert!(focused_label(&h).starts_with("Node graph"));
}

#[test]
fn the_node_browser_searches_chooses_with_arrows_and_adds_with_enter() {
    let mut h = harness(two());
    h.run();
    focus(&mut h, Part::Canvas);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    assert!(h.state().editor.wants_escape());
    assert_eq!(focused_label(&h), "Search nodes");
    h.get_by_role_and_label(Role::ListBoxOption, "Wave, Sources");
    // Searching by category leaves Clamp and Remap; Down picks the second.
    h.event(egui::Event::Text("math".into()));
    h.run();
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "Wave, Sources").is_none());
    press(&mut h, Key::ArrowDown);
    assert!(h.get_by_role_and_label(Role::ListBoxOption, "Remap, Maths").accesskit_node().is_selected() == Some(true));
    assert_eq!(h.state().editor.announcement, "Remap, Maths");
    press(&mut h, Key::Enter);
    assert_eq!(h.state().graph.nodes.last().map(|n| n.1.clone()), Some("Remap".into()));
    assert!(!h.state().editor.wants_escape());
    assert!(focused_label(&h).starts_with("Node graph"));
    // Esc closes the browser without adding anything.
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    press(&mut h, Key::Escape);
    assert!(!h.state().editor.wants_escape());
    assert_eq!(h.state().graph.nodes.len(), 3);
}

#[test]
fn limits_are_checked_before_an_edit_is_made() {
    let mut h = harness(two());
    h.state_mut().limits = Limits { max_nodes: 2, max_links: 1 };
    h.run();
    focus(&mut h, Part::Canvas);
    h.key_press_modifiers(Modifiers::SHIFT, Key::A);
    h.run();
    h.run();
    press(&mut h, Key::Enter);
    assert_eq!(h.state().graph.nodes.len(), 2, "no third node");
    assert_eq!(h.state().editor.announcement, "Not added: a graph holds at most 2 nodes");
    // One link is allowed; a second new link is not, but replacing the first one is.
    for (from, to, input) in [(0, 1, 0), (0, 1, 1), (0, 1, 0)] {
        focus(&mut h, Part::Output(from, 0));
        press(&mut h, Key::Enter);
        focus(&mut h, Part::Input(to, input));
        press(&mut h, Key::Enter);
    }
    assert_eq!(h.state().graph.links, vec![Link { from: 0, output: 0, to: 1, input: 0 }]);
    assert_eq!(h.state().undo.len(), 2, "the first link, then the replacement; the second new link was refused");
}

#[test]
fn the_layout_places_nodes_in_columns_and_survives_a_loop() {
    use crate::node_editor::layout;
    let mut g = Toy::default();
    for t in ["A", "B", "C"] {
        g.add(t);
    }
    g.links = vec![Link { from: 0, output: 0, to: 1, input: 0 }, Link { from: 1, output: 0, to: 2, input: 0 }];
    let p = layout(&g.nodes(), &g.links());
    assert!(p[&0][0] < p[&1][0] && p[&1][0] < p[&2][0], "{p:?}");
    // A loop from a host that let one through still finishes.
    g.links.push(Link { from: 2, output: 0, to: 0, input: 1 });
    assert_eq!(layout(&g.nodes(), &g.links()).len(), 3);
}

fn three() -> Toy {
    let mut g = two();
    g.add("Gamma");
    g.links.push(Link { from: 0, output: 0, to: 1, input: 0 });
    g
}

fn chord(h: &mut Harness<'static, State>, m: Modifiers, k: Key) {
    h.key_press_modifiers(m, k);
    h.run();
    h.run();
}

#[test]
fn shift_enter_builds_a_selection_that_delete_removes_as_one_step() {
    let mut h = harness(three());
    h.run();
    focus(&mut h, Part::Node(0));
    press(&mut h, Key::Enter);
    focus(&mut h, Part::Node(2));
    chord(&mut h, Modifiers::SHIFT, Key::Enter);
    assert_eq!(h.state().editor.chosen(), vec![2, 0]);
    assert!(h.state().editor.announcement.contains("2 selected"), "{}", h.state().editor.announcement);
    assert!(h.get_by_role_and_label(Role::Group, "Alpha, Toy node").accesskit_node().is_selected() == Some(true));
    assert!(h.get_by_role_and_label(Role::Group, "Gamma, Toy node").accesskit_node().is_selected() == Some(true));
    // Shift+Enter again takes a node out.
    chord(&mut h, Modifiers::SHIFT, Key::Enter);
    assert_eq!(h.state().editor.chosen(), vec![0]);
    chord(&mut h, Modifiers::SHIFT, Key::Enter);
    // Delete on a selected node removes the whole selection, as one undo step.
    press(&mut h, Key::Delete);
    let titles: Vec<String> = h.state().graph.nodes.iter().map(|n| n.1.clone()).collect();
    assert_eq!(titles, vec!["Beta"]);
    assert_eq!(h.state().editor.announcement, "2 nodes removed");
    assert_eq!(h.state().undo.len(), 1, "one step");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().graph.nodes.len(), 3, "undo brings both back");
}

#[test]
fn ctrl_a_selects_every_node_and_the_arrows_move_them_together() {
    let mut h = harness(three());
    h.run();
    focus(&mut h, Part::Canvas);
    chord(&mut h, Modifiers::COMMAND, Key::A);
    assert_eq!(h.state().editor.chosen().len(), 3);
    assert_eq!(h.state().editor.announcement, "3 nodes selected");
    let before: Vec<[f32; 2]> = {
        let g = &h.state().graph;
        let placed = crate::node_editor::layout(&g.nodes(), &g.links());
        g.nodes.iter().map(|n| placed[&n.0]).collect()
    };
    focus(&mut h, Part::Node(1));
    press(&mut h, Key::ArrowRight);
    let after: Vec<[f32; 2]> = h.state().graph.nodes.iter().map(|n| n.2.unwrap()).collect();
    for (b, a) in before.iter().zip(&after) {
        assert_eq!(*a, [b[0] + crate::node_editor::NUDGE, b[1]], "every selected node moved");
    }
    assert_eq!(h.state().undo.len(), 1, "one step");
}

#[test]
fn copy_and_paste_keep_the_links_among_the_copies_and_duplicate_does_both() {
    let mut h = harness(three());
    h.run();
    focus(&mut h, Part::Node(0));
    press(&mut h, Key::Enter);
    focus(&mut h, Part::Node(1));
    chord(&mut h, Modifiers::SHIFT, Key::Enter);
    chord(&mut h, Modifiers::COMMAND, Key::C);
    assert_eq!(h.state().editor.announcement, "2 nodes copied");
    assert_eq!(h.state().graph.nodes.len(), 3, "copying changes nothing");
    assert!(h.state().undo.is_empty(), "and is no undo step");
    focus(&mut h, Part::Canvas);
    chord(&mut h, Modifiers::COMMAND, Key::V);
    let g = &h.state().graph;
    assert_eq!(g.nodes.len(), 5);
    let copies: Vec<u64> = g.nodes.iter().filter(|n| n.1.ends_with("copy")).map(|n| n.0).collect();
    assert_eq!(copies.len(), 2);
    assert!(g.links.iter().any(|l| l.from == copies[0] && l.to == copies[1]), "the link between the copies came along");
    // Ctrl+D duplicates the focused node (not in the selection) on its own.
    focus(&mut h, Part::Node(2));
    chord(&mut h, Modifiers::COMMAND, Key::D);
    assert!(h.state().graph.nodes.iter().any(|n| n.1 == "Gamma copy"));
    assert_eq!(h.state().editor.announcement, "1 nodes duplicated");
    // Cut copies and removes.
    focus(&mut h, Part::Node(2));
    chord(&mut h, Modifiers::COMMAND, Key::X);
    assert!(!h.state().graph.nodes.iter().any(|n| n.1 == "Gamma"));
    focus(&mut h, Part::Canvas);
    chord(&mut h, Modifiers::COMMAND, Key::V);
    assert!(h.state().graph.nodes.iter().filter(|n| n.1 == "Gamma copy").count() == 2, "the cut node pastes back");
}

#[test]
fn shift_f10_opens_the_node_menu_whose_entries_run_from_the_keyboard() {
    let mut h = harness(three());
    h.run();
    focus(&mut h, Part::Node(2));
    chord(&mut h, Modifiers::SHIFT, Key::F10);
    h.get_by_role_and_label(Role::Menu, "Node editor menu");
    assert_eq!(focused_label(&h), "Copy", "the first entry has the focus");
    h.get_by_role_and_label(Role::MenuItem, "Copy");
    for name in ["Cut", "Duplicate", "Delete", "Select All"] {
        h.get_by_role_and_label(Role::MenuItem, name);
    }
    assert!(h.query_by_role_and_label(Role::MenuItem, "Paste").is_none(), "nothing copied yet: no dead Paste entry");
    // Esc closes the menu and gives the focus back to the node.
    press(&mut h, Key::Escape);
    assert!(h.query_by_role(Role::Menu).is_none());
    assert_eq!(focused_label(&h), "Gamma, Toy node");
    // The Menu key opens it too; Down twice reaches Duplicate, Enter runs it.
    press(&mut h, Key::Menu);
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowDown);
    assert_eq!(focused_label(&h), "Duplicate");
    press(&mut h, Key::Enter);
    assert!(h.query_by_role(Role::Menu).is_none(), "running an entry closes the menu");
    assert!(h.state().graph.nodes.iter().any(|n| n.1 == "Gamma copy"));
}

#[test]
fn the_canvas_and_port_menus_hold_only_what_applies() {
    let mut h = harness(three());
    h.run();
    focus(&mut h, Part::Canvas);
    chord(&mut h, Modifiers::SHIFT, Key::F10);
    for name in ["Add Node…", "Select All", "Reset View"] {
        h.get_by_role_and_label(Role::MenuItem, name);
    }
    assert!(h.query_by_role_and_label(Role::MenuItem, "Paste").is_none());
    press(&mut h, Key::Escape);
    // A linked input offers Remove Link, which works.
    focus(&mut h, Part::Input(1, 0));
    chord(&mut h, Modifiers::SHIFT, Key::F10);
    assert_eq!(focused_label(&h), "Remove Link");
    press(&mut h, Key::Enter);
    assert!(h.state().graph.links.is_empty());
    // An input with no link has nothing to offer, and says so instead of an empty menu.
    focus(&mut h, Part::Input(1, 0));
    chord(&mut h, Modifiers::SHIFT, Key::F10);
    assert!(h.query_by_role(Role::Menu).is_none());
    assert_eq!(h.state().editor.announcement, "No actions here");
    // An output offers to start a link.
    focus(&mut h, Part::Output(0, 0));
    chord(&mut h, Modifiers::SHIFT, Key::F10);
    assert_eq!(focused_label(&h), "Start Link");
    press(&mut h, Key::Enter);
    assert_eq!(h.state().editor.pending, Some((0, 0)));
}

#[test]
fn a_right_click_opens_the_menu_and_a_click_elsewhere_closes_it() {
    let mut h = harness(three());
    h.run();
    let node = h.get_by_role_and_label(Role::Group, "Beta, Toy node").rect().center();
    h.event(egui::Event::PointerMoved(node));
    h.event(egui::Event::PointerButton { pos: node, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: node, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    h.run();
    h.run();
    h.get_by_role_and_label(Role::MenuItem, "Delete");
    assert_eq!(h.state().editor.selected, Some(1), "the node right-clicked is selected");
    let far = egui::pos2(880.0, 580.0);
    h.event(egui::Event::PointerMoved(far));
    h.event(egui::Event::PointerButton { pos: far, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: far, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run();
    h.run();
    assert!(h.query_by_role(Role::Menu).is_none());
}

#[test]
fn commands_from_outside_the_editor_run_like_their_shortcuts() {
    let mut h = harness(three());
    h.run();
    focus(&mut h, Part::Node(2));
    press(&mut h, Key::Enter);
    h.state_mut().editor.command(crate::node_editor::NodeCommand::Duplicate);
    h.run();
    h.run();
    assert!(h.state().graph.nodes.iter().any(|n| n.1 == "Gamma copy"), "the selected node was duplicated");
    // Frame All brings every node into view, far-away ones included.
    h.state_mut().editor.pan = egui::vec2(5000.0, 5000.0);
    h.state_mut().editor.command(crate::node_editor::NodeCommand::FrameAll);
    h.run();
    h.run();
    let canvas = h.get_by_role(Role::Canvas).rect();
    for n in ["Alpha, Toy node", "Beta, Toy node", "Gamma, Toy node"] {
        assert!(canvas.contains(h.get_by_role_and_label(Role::Group, n).rect().center()), "{n} is in view");
    }
    assert_eq!(h.state().editor.announcement, "Every node in view");
    h.state_mut().editor.command(crate::node_editor::NodeCommand::AddNode);
    h.run();
    h.run();
    assert!(h.state().editor.wants_escape(), "Add Node opened the browser");
}

/// Alpha and Beta selected and grouped by Ctrl+G.
fn grouped() -> Harness<'static, State> {
    let mut h = harness(three());
    h.run();
    focus(&mut h, Part::Node(0));
    press(&mut h, Key::Enter);
    focus(&mut h, Part::Node(1));
    chord(&mut h, Modifiers::SHIFT, Key::Enter);
    chord(&mut h, Modifiers::COMMAND, Key::G);
    h
}

#[test]
fn ctrl_g_groups_the_selection_and_enter_on_the_group_collapses_it() {
    let mut h = grouped();
    assert_eq!(h.state().graph.groups.len(), 1);
    assert_eq!(h.state().graph.groups[0].nodes, vec![1, 0]);
    assert_eq!(h.state().editor.announcement, "2 nodes grouped");
    h.get_by_role_and_label(Role::Group, "Group 1, group of 2 nodes, open");
    focus(&mut h, Part::Group(1));
    press(&mut h, Key::Enter);
    assert!(h.state().graph.groups[0].collapsed);
    h.get_by_role_and_label(Role::Group, "Group 1, group of 2 nodes, collapsed");
    assert!(h.query_by_role_and_label(Role::Group, "Alpha, Toy node").is_none(), "a collapsed group hides its members");
    h.get_by_role_and_label(Role::Group, "Gamma, Toy node");
    assert_eq!(h.state().undo.len(), 2, "grouping and collapsing are one step each");
    press(&mut h, Key::Enter);
    h.get_by_role_and_label(Role::Group, "Alpha, Toy node");
    // The arrows move every member together.
    let before: Vec<Option<[f32; 2]>> = h.state().graph.nodes.iter().map(|n| n.2).collect();
    focus(&mut h, Part::Group(1));
    press(&mut h, Key::ArrowDown);
    let after: Vec<Option<[f32; 2]>> = h.state().graph.nodes.iter().map(|n| n.2).collect();
    assert!(after[0].is_some() && after[1].is_some() && after[2] == before[2], "Alpha and Beta moved, Gamma stayed");
}

#[test]
fn the_group_menu_renames_selects_and_ungroups_from_the_keyboard() {
    let mut h = grouped();
    focus(&mut h, Part::Group(1));
    chord(&mut h, Modifiers::SHIFT, Key::F10);
    assert_eq!(focused_label(&h), "Collapse Group");
    for name in ["Select Members", "Rename Group…", "Ungroup"] {
        h.get_by_role_and_label(Role::MenuItem, name);
    }
    press(&mut h, Key::Escape);
    // F2 on the group types a new title; Enter keeps it.
    focus(&mut h, Part::Group(1));
    press(&mut h, Key::F2);
    assert!(h.get_by_role_and_label(Role::TextInput, "Group title").accesskit_node().is_focused());
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(egui::Event::Text("Inputs".into()));
    h.run();
    press(&mut h, Key::Enter);
    assert_eq!(h.state().graph.groups[0].title, "Inputs");
    h.get_by_role_and_label(Role::Group, "Inputs, group of 2 nodes, open");
    // Ctrl+Shift+G on a member takes the group apart; the nodes stay.
    focus(&mut h, Part::Node(0));
    chord(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::G);
    assert!(h.state().graph.groups.is_empty());
    assert_eq!(h.state().graph.nodes.len(), 3);
    // A command from outside groups too.
    h.state_mut().editor.command(crate::node_editor::NodeCommand::Group);
    h.run();
    h.run();
    assert_eq!(h.state().graph.groups.len(), 1);
}

// ---------------------------------------------------------------- UI pass: wires as things

/// Alpha's Out feeds Beta's Left.
const AB: Link = Link { from: 0, output: 0, to: 1, input: 0 };

fn drag(h: &mut Harness<'static, State>, from: egui::Pos2, to: egui::Pos2) {
    h.event(egui::Event::PointerMoved(from));
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run();
    for k in 1..=10 {
        h.event(egui::Event::PointerMoved(from.lerp(to, k as f32 / 10.0)));
        h.run();
    }
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run();
    h.run();
}

#[test]
fn a_wire_is_in_the_tree_after_the_ports_and_delete_removes_it() {
    let mut h = harness(three());
    h.run();
    let name = "Link from Alpha, Out to Beta, Left";
    h.get_by_role_and_label(Role::Button, name);
    // Tab from the last port reaches the wire, which takes the selection.
    focus(&mut h, Part::Output(2, 0));
    press(&mut h, Key::Tab);
    assert_eq!(focused_label(&h), name);
    assert_eq!(h.state().editor.wire, Some(AB));
    assert_eq!(h.get_by_role_and_label(Role::Button, name).accesskit_node().is_selected(), Some(true));
    let undo = h.state().undo.len();
    press(&mut h, Key::Delete);
    assert!(h.state().graph.links.is_empty());
    assert_eq!(h.state().undo.len(), undo + 1, "one step");
    assert_eq!(h.state().editor.announcement, format!("{name} removed"));
    assert!(focused_label(&h).starts_with("Node graph"), "the focus goes back to the canvas");
}

#[test]
fn a_click_near_a_wire_selects_it_and_its_menu_inserts_a_node_in_one_step() {
    let mut h = harness(three());
    h.run();
    // The wire's tree node sits on its middle: a click there picks the wire.
    let mid = h.get_by_role_and_label(Role::Button, "Link from Alpha, Out to Beta, Left").rect().center();
    let near = mid + egui::vec2(0.0, 3.0);
    h.event(egui::Event::PointerMoved(near));
    h.event(egui::Event::PointerButton { pos: near, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: near, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run();
    h.run();
    assert_eq!(h.state().editor.wire, Some(AB));
    assert_eq!(h.state().editor.selected, None, "a wire, not a node");
    // Its menu from the keyboard: Remove Link, Insert Node…, Frame Selection.
    press(&mut h, Key::Menu);
    assert_eq!(focused_label(&h), "Remove Link");
    h.get_by_role_and_label(Role::MenuItem, "Frame Selection");
    press(&mut h, Key::ArrowDown);
    assert_eq!(focused_label(&h), "Insert Node…");
    press(&mut h, Key::Enter);
    h.get_by_label("Add a node on the link");
    h.event(egui::Event::Text("clamp".into()));
    h.run();
    let undo = h.state().undo.len();
    press(&mut h, Key::Enter);
    let g = &h.state().graph;
    let clamp = g.nodes.iter().find(|n| n.1 == "Clamp").map(|n| n.0).expect("added");
    assert!(g.links.contains(&Link { from: 0, output: 0, to: clamp, input: 0 }), "{:?}", g.links);
    assert!(g.links.contains(&Link { from: clamp, output: 0, to: 1, input: 0 }), "{:?}", g.links);
    assert!(!g.links.contains(&AB), "the wire now runs through the new node");
    assert_eq!(h.state().undo.len(), undo + 1, "one step");
}

#[test]
fn shift_a_on_a_link_being_made_adds_a_node_that_takes_it() {
    let mut h = harness(three());
    h.run();
    focus(&mut h, Part::Output(2, 0));
    press(&mut h, Key::Enter);
    assert_eq!(h.state().editor.pending, Some((2, 0)));
    chord(&mut h, Modifiers::SHIFT, Key::A);
    h.get_by_label("Add a node to the wire");
    assert_eq!(h.state().editor.pending, None, "the browser holds the wire now");
    h.event(egui::Event::Text("noise".into()));
    h.run();
    press(&mut h, Key::Enter);
    let g = &h.state().graph;
    let noise = g.nodes.iter().find(|n| n.1 == "Noise").map(|n| n.0).expect("added");
    assert!(g.links.contains(&Link { from: 2, output: 0, to: noise, input: 0 }));
    // Its place is to the right of Gamma.
    let gamma = crate::node_editor::layout(&g.nodes(), &g.links())[&2];
    let at = g.nodes.iter().find(|n| n.0 == noise).and_then(|n| n.2).unwrap();
    assert!(at[0] > gamma[0], "{at:?} right of {gamma:?}");
}

#[test]
fn a_wire_dropped_on_empty_canvas_opens_the_browser_and_esc_drops_it() {
    let mut h = harness(three());
    h.run();
    let port = h.get_by_role_and_label(Role::Button, "Out output of Gamma, 0 links").rect().center();
    let canvas = h.get_by_role(Role::Canvas).rect();
    let empty = egui::pos2(canvas.max.x - 60.0, canvas.max.y - 60.0);
    drag(&mut h, port, empty);
    h.get_by_label("Add a node to the wire");
    assert!(h.state().editor.wants_escape());
    press(&mut h, Key::Escape);
    assert!(!h.state().editor.wants_escape());
    assert_eq!(h.state().editor.announcement, "Wire dropped");
    assert_eq!(h.state().graph.links.len(), 1, "nothing was linked");
    assert_eq!(h.state().graph.nodes.len(), 3, "nothing was added");
}

#[test]
fn an_alt_drag_across_wires_cuts_them_in_one_step() {
    let mut g = three();
    g.links.push(Link { from: 2, output: 0, to: 1, input: 1 });
    let mut h = harness(g);
    h.run();
    // Both wires end on Beta's left edge: a line just before it crosses both.
    let beta = h.get_by_role_and_label(Role::Group, "Beta, Toy node").rect();
    let x = beta.min.x - 12.0;
    let canvas = h.get_by_role(Role::Canvas).rect();
    let undo = h.state().undo.len();
    h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
    drag(&mut h, egui::pos2(x, canvas.min.y + 4.0), egui::pos2(x, canvas.max.y - 4.0));
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run();
    assert!(h.state().graph.links.is_empty(), "{:?}", h.state().graph.links);
    assert_eq!(h.state().undo.len(), undo + 1, "one step");
    assert_eq!(h.state().editor.announcement, "2 links cut");
    assert_eq!(h.state().editor.pan, egui::Vec2::ZERO, "the cut did not pan");
}

#[test]
fn a_node_let_go_on_a_wire_goes_in_between() {
    let mut h = harness(three());
    h.run();
    let mid = h.get_by_role_and_label(Role::Button, "Link from Alpha, Out to Beta, Left").rect().center();
    let gamma = h.get_by_role_and_label(Role::Group, "Gamma, Toy node").rect();
    // Grab Gamma by its title and let go with its body over the wire's middle.
    let grab = gamma.left_top() + egui::vec2(60.0, 8.0);
    drag(&mut h, grab, mid - egui::vec2(0.0, 20.0) + (grab - gamma.center()));
    let g = &h.state().graph;
    assert!(g.links.contains(&Link { from: 0, output: 0, to: 2, input: 0 }), "{:?}", g.links);
    assert!(g.links.contains(&Link { from: 2, output: 0, to: 1, input: 0 }), "{:?}", g.links);
    assert_eq!(h.state().editor.announcement, "Gamma put on the link");
}

#[test]
fn f_frames_the_selection_only() {
    let mut g = three();
    g.nodes[2].2 = Some([3000.0, 2000.0]);
    let mut h = harness(g);
    h.run();
    focus(&mut h, Part::Node(2));
    press(&mut h, Key::Enter);
    press(&mut h, Key::F);
    let canvas = h.get_by_role(Role::Canvas).rect();
    assert!(canvas.contains(h.get_by_role_and_label(Role::Group, "Gamma, Toy node").rect().center()), "Gamma is in view");
    assert!(!canvas.contains(h.get_by_role_and_label(Role::Group, "Alpha, Toy node").rect().center()), "Alpha is not framed");
    assert_eq!(h.state().editor.announcement, "1 selected nodes in view");
    // With nothing selected there is nothing to frame.
    focus(&mut h, Part::Canvas);
    h.state_mut().editor.selected = None;
    press(&mut h, Key::F);
    assert_eq!(h.state().editor.announcement, "Nothing selected to frame");
}

#[test]
fn shift_a_puts_the_new_node_at_the_pointer() {
    let mut h = harness(two());
    h.run();
    let canvas = h.get_by_role(Role::Canvas).rect();
    let at = canvas.center() + egui::vec2(120.0, 80.0);
    focus(&mut h, Part::Canvas);
    h.event(egui::Event::PointerMoved(at));
    h.run();
    chord(&mut h, Modifiers::SHIFT, Key::A);
    press(&mut h, Key::Enter);
    let added = h.state().graph.nodes.iter().find(|n| n.0 == 2).and_then(|n| n.2).expect("added with a place");
    // No pan or zoom yet: canvas units are screen points from the canvas's corner.
    let want = at - canvas.min;
    assert!((added[0] - want.x).abs() < 1.0 && (added[1] - want.y).abs() < 1.0, "{added:?} at {want:?}");
}

#[test]
fn wire_geometry_measures_distance_and_crossings() {
    use crate::node_editor::{crosses, segments_cross, wire_distance};
    let p = [egui::pos2(0.0, 0.0), egui::pos2(50.0, 0.0), egui::pos2(50.0, 0.0), egui::pos2(100.0, 0.0)];
    assert!(wire_distance(&p, egui::pos2(50.0, 4.0)) <= 4.01);
    assert!(wire_distance(&p, egui::pos2(50.0, 6.0)) > 5.0);
    assert!(segments_cross(egui::pos2(0.0, -1.0), egui::pos2(0.0, 1.0), egui::pos2(-1.0, 0.0), egui::pos2(1.0, 0.0)));
    assert!(!segments_cross(egui::pos2(2.0, -1.0), egui::pos2(2.0, 1.0), egui::pos2(-1.0, 0.0), egui::pos2(1.0, 0.0)));
    assert!(crosses(&p, egui::pos2(30.0, -10.0), egui::pos2(30.0, 10.0)));
    assert!(!crosses(&p, egui::pos2(130.0, -10.0), egui::pos2(130.0, 10.0)));
}

// ---------------------------------------------------------------- UI pass: how nodes look

#[test]
fn a_held_wire_says_why_an_input_refuses_it() {
    let mut h = harness(three());
    h.run();
    // Beta's output held: Alpha's Left would close a loop (Alpha feeds Beta).
    focus(&mut h, Part::Output(1, 0));
    press(&mut h, Key::Enter);
    focus(&mut h, Part::Input(0, 0));
    assert_eq!(h.state().editor.announcement, "This input cannot take that wire: it would make a loop");
    // An input that takes it says nothing of the kind; Enter there links.
    focus(&mut h, Part::Input(2, 0));
    assert_ne!(h.state().editor.announcement, "This input cannot take that wire: it would make a loop");
    press(&mut h, Key::Enter);
    assert!(h.state().graph.links.contains(&Link { from: 1, output: 0, to: 2, input: 0 }));
    // Ports name what they carry.
    let port = h.get_by_role_and_label(Role::Button, "Out output of Alpha, 1 links");
    assert_eq!(port.accesskit_node().description().as_deref(), Some("Any value"));
}

#[test]
fn numbers_on_nodes_read_short() {
    use crate::node_editor::number_text;
    assert_eq!(number_text(1.0), "1");
    assert_eq!(number_text(0.5), "0.5");
    assert_eq!(number_text(-0.0001), "0");
    assert_eq!(number_text(2.12345), "2.123");
    assert_eq!(number_text(f64::NAN), "NaN");
}
