use super::*;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize, Default)]
struct Part {
    name: String,
    at: [f32; 2],
    limit: Option<f32>,
    by_key: BTreeMap<u32, f64>,
    shapes: Vec<Shape>,
}

#[derive(Serialize)]
enum Shape {
    Nothing,
    Round(f32),
    Line(f32, f32),
    Box { w: f32 },
}

fn path(part: Part) -> Option<String> {
    first_not_finite(&[Part::default(), part])
}

#[test]
fn the_first_number_that_is_not_finite_is_found_by_its_path() {
    let sound = || Part { limit: Some(1.0), by_key: [(7, 1e300)].into(), shapes: vec![Shape::Nothing, Shape::Round(1.0), Shape::Line(0.0, f32::MAX), Shape::Box { w: 1.0 }], ..Part::default() };
    assert_eq!(path(sound()), None);
    assert_eq!(path(Part { at: [0.0, f32::NAN], ..sound() }).as_deref(), Some("[1].at[1]"));
    // Read back as "no limit" without an error, were it written.
    assert_eq!(path(Part { limit: Some(f32::INFINITY), ..sound() }).as_deref(), Some("[1].limit"));
    assert_eq!(path(Part { by_key: [(7, f64::NEG_INFINITY)].into(), ..sound() }).as_deref(), Some("[1].by_key.7"));
    let shapes = |shape| Part { shapes: vec![Shape::Line(1.0, 1.0), Shape::Box { w: 1.0 }, shape], ..sound() };
    assert_eq!(path(shapes(Shape::Round(f32::NAN))).as_deref(), Some("[1].shapes[2].Round"));
    assert_eq!(path(shapes(Shape::Line(0.0, f32::NAN))).as_deref(), Some("[1].shapes[2].Line[1]"));
    assert_eq!(path(shapes(Shape::Box { w: f32::NAN })).as_deref(), Some("[1].shapes[2].Box.w"));
}

#[test]
fn a_field_holds_what_is_finite_as_f32() {
    assert!(holds(f32::MAX.into()) && holds(-1e38) && holds(u64::MAX as f64) && holds(1e-300));
    assert!(!holds(1e39) && !holds(-1e39) && !holds(f64::NAN));
}
