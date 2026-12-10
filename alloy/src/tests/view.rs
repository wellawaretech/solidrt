use crate::rendertree::{Element, ElementKind, OriginCoord, Size, View};

#[test]
fn origin_defaults_to_center() {
  let v = View::default();
  let c = v.resolve_center(Size::new(200.0, 100.0));
  assert_eq!((c.x, c.y), (100.0, 50.0));
}

#[test]
fn detached_origin_defaults_to_local_origin() {
  // Built the way the plugin builds one, so the flag rides the real path. The
  // size passed here is the INHERITED box (a d-view has none of its own); it
  // must not supply a center pivot.
  let el = Element::from_kind("d-view").expect("known kind");
  let ElementKind::View(v) = &el.kind else { panic!("d-view must be a View") };
  let c = v.resolve_center(Size::new(200.0, 100.0));
  assert_eq!((c.x, c.y), (0.0, 0.0));
}

#[test]
fn detached_scale_pivots_at_local_origin() {
  // The probe that motivated the default: scale on a d-view leaves content
  // authored at (0,0) in place instead of pulling it toward the inherited
  // box's center.
  let mut el = Element::from_kind("d-view").expect("known kind");
  let ElementKind::View(v) = &mut el.kind else { panic!("d-view must be a View") };
  v.set_scale_x(Some(0.5));
  v.set_scale_y(Some(0.5));
  let m = v.paint_matrix(Size::new(1692.0, 1128.0));
  assert_eq!(map(&m, 0.0, 0.0), (0.0, 0.0));
  assert_eq!(map(&m, 200.0, 100.0), (100.0, 50.0));
}

#[test]
fn detached_explicit_origin_still_resolves_against_inherited_size() {
  // Only the unset default changes: an explicit origin keeps its documented
  // meaning, fractions resolving against the box the view inherits.
  let mut el = Element::from_kind("d-view").expect("known kind");
  let ElementKind::View(v) = &mut el.kind else { panic!("d-view must be a View") };
  v.set_origin_x(Some(OriginCoord::Fraction(0.5)));
  v.set_origin_y(Some(OriginCoord::Px(30.0)));
  let c = v.resolve_center(Size::new(200.0, 100.0));
  assert_eq!((c.x, c.y), (100.0, 30.0));
}

#[test]
fn fraction_origin_tracks_size() {
  let mut v = View::default();
  v.set_origin_x(Some(OriginCoord::Fraction(0.0)));
  v.set_origin_y(Some(OriginCoord::Fraction(1.0)));
  // Left on x, bottom on y, resolved against the live extent.
  let c = v.resolve_center(Size::new(200.0, 100.0));
  assert_eq!((c.x, c.y), (0.0, 100.0));
  // Same fractions, a different size: the pivot moves with the box.
  let c = v.resolve_center(Size::new(40.0, 60.0));
  assert_eq!((c.x, c.y), (0.0, 60.0));
}

#[test]
fn unset_axis_falls_back_to_center() {
  let mut v = View::default();
  // Only x is set; y must still default to the box center.
  v.set_origin_x(Some(OriginCoord::Px(10.0)));
  let c = v.resolve_center(Size::new(200.0, 100.0));
  assert_eq!((c.x, c.y), (10.0, 50.0));
}

#[test]
fn pixel_origin_is_absolute() {
  let mut v = View::default();
  v.set_origin_x(Some(OriginCoord::Px(20.0)));
  v.set_origin_y(Some(OriginCoord::Px(30.0)));
  let c = v.resolve_center(Size::new(200.0, 100.0));
  assert_eq!((c.x, c.y), (20.0, 30.0));
  // Unaffected by size, unlike a fraction.
  let c = v.resolve_center(Size::new(40.0, 60.0));
  assert_eq!((c.x, c.y), (20.0, 30.0));
}

// Maps a point through the matrix on the z = 0 plane (no perspective in these
// tests, so no divide needed).
fn map(m: &crate::renderer::Matrix, x: f32, y: f32) -> (f32, f32) {
  (x * m.m11 + y * m.m21 + m.m41, x * m.m12 + y * m.m22 + m.m42)
}

#[test]
fn design_size_fits_and_centers() {
  let mut v = View::default();
  v.set_design_size(Some((100.0, 50.0)));
  // Wide design in a square box: scale by the tighter axis (200/100 = 2),
  // centered vertically ((200 - 50*2) / 2 = 50).
  let m = v.paint_matrix(Size::new(200.0, 200.0));
  assert_eq!(map(&m, 0.0, 0.0), (0.0, 50.0));
  assert_eq!(map(&m, 100.0, 50.0), (200.0, 150.0));
}

#[test]
fn design_size_stays_out_of_box_matrix() {
  let mut v = View::default();
  v.set_design_size(Some((100.0, 100.0)));
  v.set_x(Some(10.0));
  let size = Size::new(200.0, 200.0);
  // The full matrix carries fit and translate; the box matrix only the user
  // chain, so the view's own box is never inflated by the fit.
  assert_eq!(map(&v.paint_matrix(size), 100.0, 100.0), (210.0, 200.0));
  assert_eq!(map(&v.box_matrix(size), 200.0, 200.0), (210.0, 200.0));
}

#[test]
fn design_size_composes_inside_user_transforms() {
  let mut v = View::default();
  v.set_design_size(Some((100.0, 100.0)));
  v.set_scale_x(Some(2.0));
  v.set_scale_y(Some(2.0));
  let size = Size::new(100.0, 100.0);
  // Fit is identity here (design == box); the user scale doubles around the
  // box center: design center stays put, the design corner lands at the
  // doubled corner.
  let m = v.paint_matrix(size);
  assert_eq!(map(&m, 50.0, 50.0), (50.0, 50.0));
  assert_eq!(map(&m, 100.0, 100.0), (150.0, 150.0));
}

#[test]
fn none_resets_transform_props_to_unset() {
  // A cleared JS binding writes None through the setters: the view returns
  // to its unset state, including the cheap translation-only bounds path
  // (needs_matrix) that Some(1.0) could not restore.
  let mut v = View::default();
  v.set_scale_x(Some(2.0));
  v.set_scale_y(Some(2.0));
  v.set_rotate(Some(1.0));
  v.set_scale(Some(3.0));
  v.set_transform(Some([1.0, 0.0, 0.0, 1.0, 5.0, 5.0]));
  v.set_design_size(Some((100.0, 50.0)));
  assert!(v.needs_matrix());
  v.set_scale_x(None);
  v.set_scale_y(None);
  v.set_rotate(None);
  v.set_scale(None);
  v.set_transform(None);
  v.set_design_size(None);
  // Each of the new matrix props alone takes the matrix path.
  let mut scaled = View::default();
  scaled.set_scale(Some(1.5));
  assert!(scaled.needs_matrix());
  let mut framed = View::default();
  framed.set_transform(Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
  assert!(framed.needs_matrix());
  assert!(!v.needs_matrix());

  // x/y reset the translate component; the identity map comes back.
  v.set_x(Some(30.0));
  v.set_y(Some(40.0));
  v.set_x(None);
  v.set_y(None);
  let size = Size::new(100.0, 100.0);
  assert_eq!(map(&v.paint_matrix(size), 10.0, 20.0), (10.0, 20.0));

  // Opacity clears to opaque (None), not to Some(1.0).
  v.set_opacity(Some(0.5));
  v.set_opacity(None);
  assert_eq!(v.opacity, None);
}

#[test]
fn scale_multiplies_the_axes_in_either_write_order() {
  // `scale` is its own field, multiplied in at compose time: a mirror and a
  // uniform factor compose whichever is written last.
  let size = Size::new(100.0, 100.0);
  let mut a = View::default();
  a.set_scale(Some(2.0));
  a.set_scale_x(Some(-1.0));
  let mut b = View::default();
  b.set_scale_x(Some(-1.0));
  b.set_scale(Some(2.0));
  for v in [&a, &b] {
    let m = v.paint_matrix(size);
    // About the center (50, 50): x mirrored and doubled, y doubled.
    assert_eq!(map(&m, 50.0, 50.0), (50.0, 50.0));
    assert_eq!(map(&m, 60.0, 60.0), (30.0, 70.0));
  }
}

#[test]
fn transform_is_the_outermost_step() {
  // A d-view (origin at local (0,0)) with a translating frame and a quarter
  // turn: rotate maps (10, 0) to (0, 10); the frame then moves it by
  // (100, 50).
  let mut el = Element::from_kind("d-view").expect("known kind");
  let ElementKind::View(v) = &mut el.kind else { panic!("d-view must be a View") };
  v.set_transform(Some([1.0, 0.0, 0.0, 1.0, 100.0, 50.0]));
  v.set_rotate(Some(std::f32::consts::FRAC_PI_2));
  let (x, y) = map(&v.paint_matrix(Size::new(800.0, 600.0)), 10.0, 0.0);
  assert!((x - 100.0).abs() < 1e-3 && (y - 60.0).abs() < 1e-3, "got ({x}, {y})");
}

#[test]
fn transform_is_not_origin_relative() {
  // A laid-out view has a box center; the frame ignores it: scale(2) maps
  // (10, 10) to (20, 20) whatever the box, and (0, 0) stays put.
  let mut v = View::default();
  v.set_transform(Some([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
  for size in [Size::new(200.0, 100.0), Size::new(40.0, 60.0)] {
    let m = v.paint_matrix(size);
    assert_eq!(map(&m, 0.0, 0.0), (0.0, 0.0));
    assert_eq!(map(&m, 10.0, 10.0), (20.0, 20.0));
  }
  // Box and full matrix agree (no design-size fit here).
  assert_eq!(map(&v.box_matrix(Size::new(200.0, 100.0)), 10.0, 10.0), (20.0, 20.0));
}

#[test]
fn transform_sextet_is_svg_order() {
  // matrix(a, b, c, d, e, f): x' = a x + c y + e, y' = b x + d y + f.
  let mut v = View::default();
  v.set_transform(Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
  // (1, 0) -> (1 + 5, 2 + 6); (0, 1) -> (3 + 5, 4 + 6).
  let m = v.box_matrix(Size::new(10.0, 10.0));
  assert_eq!(map(&m, 1.0, 0.0), (6.0, 8.0));
  assert_eq!(map(&m, 0.0, 1.0), (8.0, 10.0));
}

#[test]
fn scalar_props_work_inside_the_frame() {
  // A translate under a frame moves in frame units: x = 10 under scale(2)
  // moves the box by 20 in the slot frame.
  let mut v = View::default();
  v.set_transform(Some([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
  v.set_x(Some(10.0));
  assert_eq!(map(&v.box_matrix(Size::new(100.0, 100.0)), 0.0, 0.0), (20.0, 0.0));
  assert_eq!(v.slot_translate(), crate::rendertree::Vector::new(20.0, 0.0));
}
