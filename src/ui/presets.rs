//! graphs bundled into the binary, so opening one is a menu item rather than
//! a file dialog

pub(super) const PRESETS: &[(&str, &str)] = &[
    (
        "Animated Plasma",
        include_str!("../../assets/presets/01_animated_plasma.json"),
    ),
    (
        "Multi-Pass Blur Chain",
        include_str!("../../assets/presets/02_blur_chain.json"),
    ),
];
