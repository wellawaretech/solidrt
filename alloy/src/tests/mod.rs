mod boundary;
mod boundary_freeze;
mod boundary_move;
mod boundary_switch;
mod box_dash;
mod cadence;
mod camera_tap;
mod camera_upright;
mod color;
mod composite;
mod context_loss;
mod cull;
mod damage;
mod draw_list;
mod draw_slices;
mod effects;
mod fonts;
mod frame;
mod frame_timestamps;
mod glyphs;
mod gpu_gate;
mod gpu_graph;
mod gpu_lease;
mod gpu_order;
mod gpu_validate;
mod grid;
mod hit;
mod inspect;
mod layer_resolve;
mod layout;
mod layout_slides;
mod line;
mod liveness;
mod microphone_ring;
mod paint;
mod path;
mod pixel_snap;
mod present;
mod release;
mod repaint;
mod resample;
mod router;
mod shader;
mod spatial;
mod spatial_collide;
mod spatial_emitters;
mod spatial_ik;
mod spatial_normals;
mod spatial_occlusion;
mod spatial_residency;
mod spatial_rig;
mod spatial_springs;
mod spatial_transitions;
mod target_damage;
mod text_baseline;
mod text_gradient;
mod text_layout;
mod text_motion;
mod text_prepare;
mod text_raster;
mod text_runs;
mod texture;
mod transitions;
mod tree;
mod view;
mod window_size;
mod window_tap;
mod yuv;

/// The shipped Noto Sans registered as "sans": the platform a test that
/// shapes text builds, since the glyph engine resolves registered faces
/// only (a platform with no fonts shapes nothing).
pub(super) fn text_platform() -> crate::rendertree::PlatformContext {
  crate::rendertree::PlatformContext::new(vec![crate::rendertree::FontPayload {
    alias: Some("sans".to_string()),
    bytes: std::borrow::Cow::Borrowed(include_bytes!("../../assets/fonts/NotoSans.ttf")),
  }])
}
