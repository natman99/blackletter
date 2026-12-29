//! Sheet view tests: the features slice.

use super::*;

#[gpui::test]
fn feature_charges_spend_and_z_restores(cx: &mut TestAppContext) {
    use blackletter_types::feature::{Effect, Feature};
    use blackletter_types::meter::{Meter, RestoreTime};
    let (window, root) = open_sheet(cx);
    let view = sheet(cx, &root);
    view.update(cx, |v, _| {
        v.doc.edit(|c| {
            c.meters.meters.insert(
                "test_charge".into(),
                Meter::new(
                    "test_charge".into(),
                    2,
                    RestoreTime {
                        short_rest: true,
                        long_rest: true,
                    },
                ),
            );
            c.features.inner.push(Feature {
                roll_triggers: Vec::new(),
                name: "Test Charge".into(),
                source: None,
                effects: vec![Effect::Meter(c.meters.meters["test_charge"].clone())],
            });
        });
    });
    cx.simulate_keystrokes(window.into(), "] ] ] ] ] ] ] ]"); // Features
    cx.run_until_parked();
    // Row 0 = Test Charge: space spends one charge.
    cx.simulate_keystrokes(window.into(), "space");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.meters.meters["test_charge"].spent),
        1,
        "space spends a charge"
    );
    // z restores the charge just spent (mirrors the Spells tab).
    cx.simulate_keystrokes(window.into(), "z");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.meters.meters["test_charge"].spent),
        0,
        "z restores the last spent charge"
    );
    // A second z has nothing left to restore (one restore per spend).
    cx.simulate_keystrokes(window.into(), "z");
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| view.read(cx).doc().character.meters.meters["test_charge"].spent),
        0,
        "z does not over-restore"
    );
}
