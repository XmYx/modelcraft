//! ModelCraft desktop app.
//!
//! Usage: `modelcraft [--demo model|sculpt] [--workspace …] [--quad] [--screenshot <file.png>] [--screenshot-state <name>]
//! [--bench-viewport <frames>] [file]`; `--help` prints the options.
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]
#![forbid(unsafe_code)]

#[macro_use]
mod i18n;
mod action_icons;
mod actions;
mod agents;
mod anim_ui;
#[cfg(test)]
mod anim_ui_tests;
mod app;
mod appearance;
mod args;
mod assets_ui;
#[cfg(test)]
mod assets_ui_tests;
mod attr_nodes_ui;
#[cfg(test)]
mod attr_nodes_ui_tests;
#[cfg(test)]
mod bake_attach_ui_tests;
#[cfg(test)]
mod bake_mesh_ui_tests;
mod bake_ui;
#[cfg(test)]
mod bake_ui_tests;
#[cfg(test)]
mod bake_vector_ui_tests;
mod bevel_ui;
#[cfg(test)]
mod bevel_ui_tests;
mod bool_select_ui;
#[cfg(test)]
mod bool_select_ui_tests;
mod bridge_ui;
#[cfg(test)]
mod bridge_ui_tests;
mod brush_tiles;
#[cfg(test)]
mod cage_ui_tests;
#[cfg(test)]
mod camera_view_tests;
mod capture;
mod capture_ui;
#[cfg(test)]
mod capture_ui_tests;
mod character_ui;
#[cfg(test)]
mod character_ui_tests;
mod clips_ui;
#[cfg(test)]
mod clips_ui_tests;
#[cfg(test)]
mod clone_dynamics_ui_tests;
mod clone_pick_ui;
#[cfg(test)]
mod clone_pieces_ui_tests;
#[cfg(test)]
mod clone_spline_ui_tests;
mod clone_ui;
#[cfg(test)]
mod clone_ui_tests;
mod clone_weights_ui;
#[cfg(test)]
mod clone_weights_ui_tests;
mod cloth_grab_ui;
#[cfg(test)]
mod cloth_grab_ui_tests;
mod cloth_pins_ui;
#[cfg(test)]
mod cloth_pins_ui_tests;
mod color_picker;
mod constraint_ui;
#[cfg(test)]
mod constraint_ui_tests;
mod context_menu;
#[cfg(test)]
mod context_menu_more_tests;
#[cfg(test)]
mod context_menu_tests;
mod coord_ui;
#[cfg(test)]
mod coord_ui_tests;
#[cfg(test)]
mod copy_weights_ui_tests;
#[cfg(test)]
mod corrective_ui_tests;
mod crease_ui;
#[cfg(test)]
mod crease_ui_tests;
mod create_menu;
#[cfg(test)]
mod create_menu_tests;
mod cut_ui;
#[cfg(test)]
mod cut_ui_tests;
mod deform_ui;
#[cfg(test)]
mod deform_ui_tests;
mod deformer_params_ui;
#[cfg(test)]
mod deformer_params_ui_tests;
mod deformer_weights_ui;
#[cfg(test)]
mod deformer_weights_ui_tests;
mod demo;
mod displacement_ui;
#[cfg(test)]
mod displacement_ui_tests;
mod display_modes;
mod dock;
mod exchange_ui;
#[cfg(test)]
mod extrude_path_ui_tests;
#[cfg(test)]
mod face_ui_tests;
mod field_layers_ui;
#[cfg(test)]
mod field_layers_ui_tests;
#[cfg(test)]
mod field_time_ui_tests;
mod field_ui;
#[cfg(test)]
mod field_ui_tests;
mod focus_pick_ui;
#[cfg(test)]
mod focus_pick_ui_tests;
mod formula_field;
#[cfg(test)]
mod formula_field_tests;
mod formula_modes_ui;
#[cfg(test)]
mod formula_modes_ui_tests;
#[cfg(test)]
mod fracture_ui_tests;
mod framework;
mod generator_ui;
#[cfg(test)]
mod generator_ui_tests;
#[cfg(test)]
mod generators_ui_tests;
mod glyphs;
mod gpu;
mod gpu_cage;
#[cfg(test)]
mod group_deformer_ui_tests;
mod hair_geo_ui;
#[cfg(test)]
mod hair_geo_ui_tests;
mod hair_guides_ui;
#[cfg(test)]
mod hair_guides_ui_tests;
#[cfg(test)]
mod hair_import_ui_tests;
mod hair_ui;
#[cfg(test)]
mod hair_ui_tests;
#[cfg(test)]
mod icon_palette_mouse_tests;
#[cfg(test)]
mod ik_ui_tests;
mod image_field_ui;
#[cfg(test)]
mod image_field_ui_tests;
#[cfg(test)]
mod implicit_ui_tests;
mod key_marker;
#[cfg(test)]
mod key_marker_tests;
mod keys;
mod lattice_pick_ui;
#[cfg(test)]
mod lattice_pick_ui_tests;
#[cfg(test)]
mod light_link_ui_tests;
#[cfg(test)]
mod light_mc3_ui_tests;
mod link_field;
mod links_ui;
#[cfg(test)]
mod links_ui_tests;
#[cfg(test)]
mod live_detail_ui_tests;
mod markers_ui;
mod material_editor;
#[cfg(test)]
mod material_editor_tests;
#[cfg(test)]
mod material_mc3_ui_tests;
#[cfg(test)]
mod material_paint_ui_tests;
#[cfg(test)]
mod material_sss_ui_tests;
mod material_ui;
#[cfg(test)]
mod matgraph_canvas_ui_tests;
mod matgraph_ui;
#[cfg(test)]
mod matgraph_ui_tests;
#[cfg(test)]
mod matlib_ui_tests;
mod matpaint_ui;
mod menus;
#[cfg(test)]
mod menus_tests;
mod mesh_tools;
mod model_context;
#[cfg(test)]
mod model_context_tests;
mod modeling_ui;
#[cfg(test)]
mod modeling_ui_tests;
#[cfg(test)]
mod modifier_time_ui_tests;
mod modifier_ui;
#[cfg(test)]
mod modifier_ui_tests;
mod motion_path_ui;
#[cfg(test)]
mod motion_path_ui_tests;
#[cfg(test)]
mod motion_ui_tests;
#[cfg(test)]
mod muscle_ui_tests;
mod nav_triad;
#[cfg(test)]
mod nav_triad_tests;
mod node_editor;
#[cfg(test)]
mod node_editor_tests;
mod node_panes;
#[cfg(test)]
mod node_pass_ui_tests;
mod normals_ui;
#[cfg(test)]
mod normals_ui_tests;
mod nurbs_ui;
#[cfg(test)]
mod nurbs_ui_tests;
mod object_manager;
mod organize_ui;
mod paint_ui;
#[cfg(test)]
mod paint_ui_tests;
mod panels;
#[cfg(test)]
mod panels_pass_ui_tests;
mod parts_ui;
#[cfg(test)]
mod parts_ui_tests;
#[cfg(test)]
mod path_follow_ui_tests;
#[cfg(test)]
mod pen_snap_ui_tests;
mod picture_viewer;
#[cfg(test)]
mod plant_ui_tests;
#[cfg(test)]
mod playback_ui_tests;
mod plugin_ui;
#[cfg(test)]
mod plugin_ui_tests;
#[cfg(test)]
mod point_cache_ui_tests;
mod poly_ui;
#[cfg(test)]
mod poly_ui_tests;
mod pose_ui;
#[cfg(test)]
mod pose_ui_tests;
mod prefs;
mod prefs_ui;
#[cfg(test)]
mod proc_context_menu_ui_tests;
mod proc_ui;
#[cfg(test)]
mod proc_ui_tests;
mod procedural_ui;
#[cfg(test)]
mod procedural_ui_tests;
mod projection_paint_ui;
#[cfg(test)]
mod projection_paint_ui_tests;
mod properties_nav;
#[cfg(test)]
mod properties_nav_tests;
mod properties_pages;
#[cfg(test)]
mod properties_pages_tests;
#[cfg(test)]
mod properties_pass_ui_tests;
#[cfg(test)]
mod quad_remesh_guides_ui_tests;
mod quad_remesh_ui;
#[cfg(test)]
mod quad_remesh_ui_tests;
mod radial;
#[cfg(test)]
mod radial_tests;
mod reference_image;
#[cfg(test)]
mod reference_image_tests;
#[cfg(test)]
mod render_mc3_ui_tests;
mod render_region;
#[cfg(test)]
mod render_region_ui_tests;
#[cfg(test)]
mod render_sampling_ui_tests;
#[cfg(test)]
mod render_toon_ui_tests;
mod render_ui;
#[cfg(test)]
mod render_ui_tests;
mod render_view;
#[cfg(test)]
mod retarget_ui_tests;
mod retopo_ui;
#[cfg(test)]
mod retopo_ui_tests;
#[cfg(test)]
mod rig_menu_tests;
mod rig_tools;
#[cfg(test)]
mod rig_tools_tests;
mod rig_ui;
#[cfg(test)]
mod rig_ui_tests;
mod saved_views;
#[cfg(test)]
mod saved_views_tests;
mod scene_nodes_ui;
#[cfg(test)]
mod scene_nodes_ui_tests;
#[cfg(test)]
mod script_cb_ui_tests;
#[cfg(test)]
mod script_library_ui_tests;
mod script_macro;
#[cfg(test)]
mod script_macro_ui_tests;
mod script_recover;
#[cfg(test)]
mod script_recover_ui_tests;
#[cfg(test)]
mod script_run_ui_tests;
mod script_ui;
#[cfg(test)]
mod script_undo_ui_tests;
mod sculpt_alpha_ui;
#[cfg(test)]
mod sculpt_alpha_ui_tests;
mod sculpt_bool_ui;
#[cfg(test)]
mod sculpt_cloth_ui_tests;
#[cfg(test)]
mod sculpt_curve_ui_tests;
#[cfg(test)]
mod sculpt_decimate_ui_tests;
mod sculpt_deform_ui;
#[cfg(test)]
mod sculpt_deform_ui_tests;
mod sculpt_groups_ui;
#[cfg(test)]
mod sculpt_holes_ui_tests;
mod sculpt_insert_ui;
#[cfg(test)]
mod sculpt_insert_ui_tests;
#[cfg(test)]
mod sculpt_live_bool_ui_tests;
#[cfg(test)]
mod sculpt_morph_ui_tests;
mod sculpt_reconstruct_ui;
#[cfg(test)]
mod sculpt_reconstruct_ui_tests;
#[cfg(test)]
mod sculpt_split_ui_tests;
#[cfg(test)]
mod sculpt_topo_sym_ui_tests;
mod sculpt_topo_ui;
mod sculpt_ui;
#[cfg(test)]
mod sculpt_ui_tests;
mod sequencer_ui;
#[cfg(test)]
mod sequencer_ui_tests;
mod shelf;
#[cfg(test)]
mod shell_ui_tests;
mod shot_state;
#[cfg(test)]
mod sim_context_menu_tests;
#[cfg(test)]
mod sim_force_ui_tests;
#[cfg(test)]
mod sim_gas_ui_tests;
mod sim_joints_ui;
#[cfg(test)]
mod sim_joints_ui_tests;
#[cfg(test)]
mod sim_keys_ui_tests;
#[cfg(test)]
mod sim_kinds_ui_tests;
#[cfg(test)]
mod sim_soft_ui_tests;
mod sim_ui;
#[cfg(test)]
mod sim_ui_tests;
mod slide_ui;
#[cfg(test)]
mod slide_ui_tests;
mod snap_bar;
mod snap_ui;
mod soft_ui;
#[cfg(test)]
mod soft_ui_tests;
mod sound_ui;
#[cfg(test)]
mod sound_ui_tests;
#[cfg(test)]
mod spline_bool_ui_tests;
#[cfg(test)]
mod spline_explode_ui_tests;
mod spline_gen_ui;
#[cfg(test)]
mod spline_gen_ui_tests;
#[cfg(test)]
mod spline_ops_ui_tests;
mod spline_pen;
#[cfg(test)]
mod spline_pen_ui_tests;
mod spline_points_ui;
mod spline_ui;
#[cfg(test)]
mod spline_ui_tests;
#[cfg(test)]
mod stacked_layout_tests;
mod stage_ui;
#[cfg(test)]
mod stage_ui_tests;
mod tag_column;
mod tag_views;
#[cfg(test)]
mod tags_ui_tests;
#[cfg(test)]
mod template_ui_tests;
#[cfg(test)]
mod text_outline_ui_tests;
mod text_ui;
#[cfg(test)]
mod text_ui_tests;
mod texture_paint_ui;
#[cfg(test)]
mod texture_paint_ui_tests;
mod theme;
mod time_bar;
#[cfg(test)]
mod time_bar_tests;
#[cfg(test)]
mod time_pass_ui_tests;
mod tool_hints;
mod tool_rail;
mod toolbar;
mod transfer_ui;
#[cfg(test)]
mod transfer_ui_tests;
mod transport;
mod tree_menu;
#[cfg(test)]
mod tree_menu_tests;
#[cfg(test)]
mod tree_pass_ui_tests;
#[cfg(test)]
mod tree_row_tests;
mod tree_rows;
#[cfg(test)]
mod ui_pass_tests;
#[cfg(test)]
mod ui_tests;
#[cfg(test)]
mod uv_keep_ui_tests;
mod uv_ui;
#[cfg(test)]
mod uv_ui_tests;
#[cfg(test)]
mod ux_ui_tests;
mod variants_ui;
#[cfg(test)]
mod variants_ui_tests;
#[cfg(test)]
mod vcol_texture_ui_tests;
mod view_extras;
#[cfg(test)]
mod view_extras_tests;
#[cfg(test)]
mod view_filter_tests;
mod view_header;
#[cfg(test)]
mod view_header_mouse_tests;
#[cfg(test)]
mod view_header_tests;
mod view_helpers;
#[cfg(test)]
mod view_look_tests;
mod view_menu;
#[cfg(test)]
mod view_pass2_ui_tests;
#[cfg(test)]
mod view_pass3_ui_tests;
#[cfg(test)]
mod view_pass4_ui_tests;
#[cfg(test)]
mod view_pass5_ui_tests;
#[cfg(test)]
mod view_pass6_ui_tests;
#[cfg(test)]
mod view_pass_ui_tests;
mod viewport;
mod volume_ui;
#[cfg(test)]
mod volume_ui_tests;
#[cfg(test)]
mod wind_melt_ui_tests;
mod window_places;
#[cfg(test)]
mod wire_ui_tests;
#[cfg(test)]
mod wireframe_ui_tests;

use args::{Cli, Launch};

/// Reverse-DNS app id: Linux `.desktop` file, hicolor icon name and Wayland app id.
pub const APP_ID: &str = "ai.storyteller.modelcraft";

fn main() -> eframe::Result {
    let cli = match args::parse(std::env::args().skip(1)) {
        Ok(Launch::Run(cli)) => cli,
        Ok(Launch::Print(text)) => {
            print!("{text}");
            return Ok(());
        }
        Err(e) => {
            eprintln!("modelcraft: {e}\n\n{}", args::USAGE);
            std::process::exit(2);
        }
    };
    let Cli { screenshot, bench_frames, bench_skin, .. } = &cli;
    // Either benchmark: the same window size and no vsync.
    let bench_frames = bench_frames.or(*bench_skin);
    let mut size = if screenshot.is_some() || bench_frames.is_some() { [1600.0, 1000.0] } else { [1500.0, 920.0] };
    // Pictures at another size: MODELCRAFT_SHOT_SIZE=WxH (docs/cli.md).
    if let Some((w, h)) = std::env::var("MODELCRAFT_SHOT_SIZE").ok().and_then(|v| v.split_once('x').map(|(a, b)| (a.to_string(), b.to_string())))
        && let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>())
    {
        size = [w.clamp(900.0, 4000.0), h.clamp(600.0, 3000.0)];
    }
    let icon =
        eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/app-icon/hicolor/256x256/apps/ai.storyteller.modelcraft.png")).unwrap_or_default();
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ModelCraft")
            .with_app_id(APP_ID)
            .with_icon(icon)
            .with_inner_size(size)
            .with_min_inner_size([900.0, 600.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    if bench_frames.is_some() {
        // Measure the renderer, not the display's refresh rate.
        options.wgpu_options.surface.present_mode = wgpu::PresentMode::AutoNoVsync;
    }
    eframe::run_native("ModelCraft", options, Box::new(move |cc| Ok(Box::new(app::ModelApp::new(cc, cli)))))
}
