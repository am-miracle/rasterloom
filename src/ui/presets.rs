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
    (
        "Compute Noise Field",
        include_str!("../../assets/presets/03_compute_noise.json"),
    ),
];

#[cfg(test)]
mod tests {
    use super::PRESETS;
    use crate::graph::Project;

    #[test]
    fn every_bundled_preset_opens_and_its_wgsl_parses() {
        for (label, source) in PRESETS {
            let project = Project::parse(source)
                .unwrap_or_else(|problem| panic!("{label} does not open: {problem}"));
            let shaders = project.shaders().filter_map(|id| project.source(id));
            let kernels = project
                .computes()
                .filter_map(|id| project.compute_source(id));
            for wgsl in shaders.chain(kernels) {
                let module = wgpu::naga::front::wgsl::parse_str(wgsl)
                    .unwrap_or_else(|error| panic!("{label} carries WGSL naga rejects: {error}"));
                wgpu::naga::valid::Validator::new(
                    wgpu::naga::valid::ValidationFlags::all(),
                    wgpu::naga::valid::Capabilities::all(),
                )
                .validate(&module)
                .unwrap_or_else(|error| panic!("{label} carries invalid WGSL: {error}"));
            }
        }
    }
}
