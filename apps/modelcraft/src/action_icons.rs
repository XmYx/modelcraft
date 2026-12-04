//! The icon of each command, from the suite's icon set (craft-ui `IconSpec::svg`), so every place
//! that shows a command (the Quick Bar, menus, context and radial menus, the palette) can show
//! the same picture beside its name. Commands with no fitting picture in the set have none; their
//! name alone stands.

use crate::actions::Action;

/// The suite icon name of `a`, if it has one.
pub fn icon(a: Action) -> Option<&'static str> {
    use crate::anim_ui::AnimAction as An;
    use crate::object_manager::Op as Obj;
    use crate::organize_ui::Op as Org;
    use crate::view_extras::ViewAction as V;
    use Action::*;
    Some(match a {
        New => "new_file",
        Open => "folder_open",
        Save | SaveAs | SaveIncremental => "save",
        Import => "open",
        Undo => "undo",
        Redo => "redo",
        Delete => "trash",
        Duplicate => "copy",
        Rename => "text_cursor",
        Frame => "maximize_2",
        ToggleQuad => "layout_grid",
        AddGroup => "folder",
        ModeObject => "square",
        ModeVertex => "circle_filled",
        ModeEdge => "slash",
        ModeFace => "triangle",
        ToolSelect => "mouse_pointer_2",
        ToolMove => "move",
        ToolRotate => "rotate_cw",
        ToolScale => "scaling",
        SelectAll => "marquee_rect",
        Mirror(_) => "flip_horizontal",
        Symmetry => "symmetry_vertical",
        Brush(_) => "brush",
        MaskClear => "eraser",
        ToggleSnap => "snap",
        Palette => "search",
        KeyboardShortcuts => "keyboard",
        Preferences => "settings",
        RenderView => "image",
        ScriptWindow => "note",
        ScriptRun | ScriptRunSelection => "play",
        SaveView => "bookmark",
        TimeBar => "clock",
        Anim(An::PlayPause) => "play",
        Anim(An::FirstFrame) => "step_back",
        Anim(An::LastFrame) => "step_forward",
        Anim(An::PrevFrame) => "chevron_left",
        Anim(An::NextFrame) => "chevron_right",
        Anim(An::PrevKey) => "chevrons_left",
        Anim(An::NextKey) => "chevrons_right",
        Anim(An::TogglePanel) => "panels_top_left",
        Anim(An::LoopPlayback) => "refresh",
        Anim(An::Stop) => "square",
        Anim(An::SwitchTimeDisplay) => "clock",
        Anim(An::AddMarker) => "flag",
        Anim(An::SetRangeStart) => "mark_in",
        Anim(An::SetRangeEnd) => "mark_out",
        Anim(An::FrameAllKeys) => "maximize_2",
        Anim(An::FrameSelectedKeys) => "target",
        Anim(An::ZoomTimeIn) | Anim(An::ZoomValuesIn) => "zoom_in",
        Anim(An::ZoomTimeOut) | Anim(An::ZoomValuesOut) => "zoom_out",
        Anim(An::SnapKeys) => "snap",
        Anim(An::KeysStepped) => "key_hold",
        Anim(An::KeysLinear) => "keyframe_linear",
        Anim(An::KeysCurved) => "key_bezier",
        Anim(An::TangentAuto) => "key_auto_bezier",
        Anim(An::TangentFlat) => "minus",
        Anim(An::TangentFree) => "key_continuous_bezier",
        Anim(An::TangentSplit) => "scissors",
        Anim(An::MakeClip) => "extract_clip",
        Anim(An::AddStrip) => "insert_clip",
        Anim(An::RemoveClip) => "trash",
        Anim(An::AllObjects) => "list",
        Anim(An::AnimLayers) => "layers",
        Anim(An::SoundOn) => "volume",
        Subdivide => "grid_small",
        TransformDialog => "adjustments",
        Flip => "swap_vertical",
        LoopCut => "split_horizontal",
        Paint(crate::paint_ui::Op::Brush) | MatPaint(crate::matpaint_ui::Op::Brush) => "brush",
        Paint(crate::paint_ui::Op::FillSelection | crate::paint_ui::Op::FillAll) => "paint_bucket",
        MatPaint(
            crate::matpaint_ui::Op::FillSelection | crate::matpaint_ui::Op::FillAll | crate::matpaint_ui::Op::FillRegion | crate::matpaint_ui::Op::FillPatch,
        ) => "paint_bucket",
        MatPaint(crate::matpaint_ui::Op::Pick) => "eyedropper",
        Anim(An::KeyTransform) => "key_linear",
        Anim(An::AutoKey) => "key_linear_filled",
        Anim(An::DeleteKeys) => "trash",
        Anim(An::CopyKeys) => "copy",
        ViewExtra(V::Isolate) => "target",
        ViewExtra(V::HideSelected) | ViewExtra(V::HideUnselected) => "eye_off",
        ViewExtra(V::ShowAll) => "eye",
        Objects(Obj::ToggleLock) => "lock",
        Objects(Obj::CopyAttributes) => "copy",
        Objects(Obj::SaveSelectionSet) => "bookmark",
        Organize(Org::Layers) => "layers",
        Organize(Org::NewLayer) => "new_layer",
        Organize(Org::Instance) => "link",
        Organize(Org::MakeUnique) => "unlink",
        _ => return None,
    })
}

/// The suite icon of `a`, ready for a craft-ui button or menu row.
pub fn spec(a: Action) -> Option<craft_ui::primitives::IconSpec<'static>> {
    icon(a).map(|name| craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_named_is_in_the_suite_set() {
        let mut with = 0;
        for a in crate::actions::all() {
            if let Some(name) = icon(a) {
                assert!(craft_ui::primitives::has_icon(&craft_behavior::IconId::new(name)), "{a:?}: no suite icon {name:?}");
                with += 1;
            }
        }
        assert!(with >= 40, "most everyday commands have an icon: {with}");
    }

    #[test]
    fn a_quick_bar_button_with_an_icon_keeps_its_name_and_runs_by_keyboard() {
        use egui::Key;
        use egui_kittest::kittest::Queryable;
        let mut h = crate::ui_tests::harness();
        h.run();
        crate::ui_tests::palette(&mut h, "Add Cube");
        assert_eq!(h.state().doc.scene.len(), 1);
        crate::shelf::toggle(h.state_mut(), Action::Undo);
        h.run();
        assert!(icon(Action::Undo).is_some(), "Undo has an icon");
        h.get_by_label("Undo, on the Quick Bar").focus();
        h.run();
        h.key_press(Key::Enter);
        h.run();
        h.run();
        assert_eq!(h.state().doc.scene.len(), 0, "the icon button ran Undo");
    }
}
