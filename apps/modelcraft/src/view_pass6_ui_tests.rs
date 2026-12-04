//! kittest tests of the view stream's polish after design review: a calmer grid whose major lines
//! keep 3:1 contrast in both themes, Axes and Pivot showing their choice beside distinct glyphs,
//! and buttons a workspace disables never drawn as chosen.

use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};

use crate::actions::Action;
use crate::app::{SelectMode, Workspace};
use crate::ui_tests::{harness, palette};

#[test]
fn the_grid_major_lines_keep_3_to_1_contrast_in_both_themes_and_minor_lines_are_fainter() {
    let to32 = |c: [f32; 4]| egui::Color32::from_rgb((c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8);
    // A dark view with light text, and a light view with dark text.
    for (bg, text) in [([0.16, 0.16, 0.16, 1.0], egui::Color32::from_rgb(230, 230, 230)), ([0.93, 0.93, 0.94, 1.0], egui::Color32::from_rgb(30, 30, 34))] {
        let (minor, major) = crate::viewport::grid_colours(bg, text);
        let back = to32(bg);
        let strong = crate::theme::contrast(to32(major), back);
        let faint = crate::theme::contrast(to32(minor), back);
        assert!(strong >= 3.0, "major lines {strong}:1 on {bg:?}");
        assert!(faint < strong && faint > 1.0, "minor lines are fainter but still there: {faint}:1");
    }
}

#[test]
fn axes_and_pivot_show_their_choice_beside_the_glyph() {
    let mut h = harness();
    h.run();
    let shown = |h: &egui_kittest::Harness<'static, crate::app::ModelApp>, text: &str| h.query_all_by_role_and_label(Role::Label, text).next().is_some();
    assert!(shown(&h, "World") && shown(&h, "Active"));
    // A new choice shows at once.
    palette(&mut h, &Action::Snap(crate::snap_ui::Op::Space(crate::snap_ui::GizmoSpace::Local)).label());
    h.run();
    h.run();
    assert!(shown(&h, "Local"));
    // The buttons keep their names.
    h.query_all_by_label("Axes").next().expect("Axes");
    h.query_all_by_label("Pivot").next().expect("Pivot");
}

#[test]
fn disabled_modes_and_tools_never_look_chosen() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    h.state_mut().set_workspace(Workspace::Sculpt);
    h.run();
    h.run();
    assert_eq!(h.state().mode, SelectMode::Object);
    for name in [crate::tool_rail::mode_name(SelectMode::Object), Action::ToolMove.label(), Action::ModeObject.label()] {
        let node = h.query_all_by_role_and_label(Role::Button, &name).next().unwrap_or_else(|| panic!("{name}"));
        let n = node.accesskit_node();
        assert!(n.is_disabled(), "{name} is disabled in Sculpt");
        assert_eq!(n.toggled(), Some(Toggled::False), "{name} does not look chosen while disabled");
    }
    // Back in Model the current ones show as chosen again.
    h.state_mut().set_workspace(Workspace::Model);
    h.run();
    h.run();
    let object = crate::tool_rail::mode_name(SelectMode::Object);
    let n = h.get_by_role_and_label(Role::Button, &object);
    assert_eq!(n.accesskit_node().toggled(), Some(Toggled::True));
}

/// The tool-options buttons of `ws` drawn on the bar (not in More): their names and rectangles.
fn bar_buttons(h: &egui_kittest::Harness<'static, crate::app::ModelApp>, labels: &[String]) -> Vec<(String, egui::Rect)> {
    h.query_all_by_role(Role::Button)
        .filter_map(|n| {
            let label = n.accesskit_node().label()?;
            // The tool-options row sits under the toolbar, far above the time bar.
            (labels.contains(&label) && n.rect().center().y < 200.0).then(|| (label, n.rect()))
        })
        .collect()
}

#[test]
fn a_tool_options_button_that_does_not_fit_goes_to_more_and_is_never_drawn_shortened() {
    let mut h = harness();
    h.run();
    palette(&mut h, "Add Cube");
    h.state_mut().set_workspace(Workspace::Animate);
    let mut labels: Vec<String> = crate::create_menu::workspace_actions(Workspace::Animate).into_iter().map(|a| a.label()).collect();
    labels.extend([Action::Subdivide, Action::AddCage, Action::Mirror(0), Action::Collapse, Action::TransformDialog].map(|a| a.label()));
    let painter = egui::Painter::new(h.ctx.clone(), egui::LayerId::background(), egui::Rect::EVERYTHING);
    let font = egui::TextStyle::Button.resolve(&h.ctx.global_style());
    for width in [1500.0, 1100.0, 800.0] {
        h.set_size(egui::vec2(width, 950.0));
        for _ in 0..4 {
            h.run();
        }
        let shown = bar_buttons(&h, &labels);
        assert!(!shown.is_empty(), "{width}: some buttons on the bar");
        for (label, rect) in &shown {
            assert!(rect.max.x <= width + 0.5, "{width}: {label} ends at {} past the window", rect.max.x);
            let text = painter.layout_no_wrap(label.clone(), font.clone(), egui::Color32::WHITE).size().x;
            assert!(rect.width() >= text, "{width}: {label} is drawn shortened ({} < {text})", rect.width());
        }
        if shown.len() < labels.len() {
            assert!(h.query_all_by_label("More").next().is_some(), "{width}: the rest are in More");
        }
    }
}
