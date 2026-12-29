use super::*;
use crate::model::Part;

/// The value is found again when the lists change, and is known once it is another one or its object is gone.
#[test]
fn a_value_is_unknown_until_it_is_entered() {
    let part = |number: &str| Part { number: number.into(), ..Default::default() };
    let mut prj = Project::default();
    prj.parts.extend([part("A"), part("B")]);
    prj.electrical.coordination.push(Default::default());
    let json = serde_json::to_value(&prj).unwrap();
    let value = |path: &str| UnknownValue { at: steps_to(&json, path), place: path.into(), ..Default::default() };
    prj.check_settings.unknown_values = vec![value("parts[1].mounting_data.power_loss"), value("electrical.supply.ik_min"), value("electrical.coordination[0].backup")];
    assert_eq!(prj.check_settings.unknown_values[0].at, ["parts", "number=B", "mounting_data", "power_loss"]);
    assert_eq!(unknown(&prj).count(), 3);
    prj.parts.remove(0);
    prj.parts.insert(0, part("C"));
    prj.parts[0].mounting_data.power_loss = 5.0;
    assert_eq!(unknown(&prj).count(), 3, "another part");
    prj.parts[1].mounting_data.power_loss = 5.0;
    prj.electrical.supply.ik_min = 900.0;
    assert_eq!(unknown(&prj).map(|v| v.place.as_str()).collect::<Vec<_>>(), ["electrical.coordination[0].backup"]);
    prj.electrical.coordination.clear();
    assert_eq!(unknown(&prj).count(), 0, "nothing needs it any more");
}
