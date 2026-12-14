//! The new curve must match the legacy app's WindowsDisplayAPI.dll bit for bit.

use npt_core::curve::legacy_channel;

const GOLDEN: &[(f32, f32, f32, [u16; 256])] = include!("data/legacy_ramps.rs");

#[test]
fn matches_windows_display_api_exactly() {
    assert!(GOLDEN.len() >= 8);
    for (brightness, contrast, gamma, expected) in GOLDEN {
        let actual = legacy_channel(
            f64::from(*brightness),
            f64::from(*contrast),
            f64::from(*gamma),
        );
        let mismatch = actual.iter().zip(expected).position(|(a, e)| a != e);
        assert_eq!(
            mismatch, None,
            "brightness={brightness} contrast={contrast} gamma={gamma}: first difference at index {mismatch:?}"
        );
    }
}
