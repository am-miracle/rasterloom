//! validates project files on open and saves them atomically as json

use std::{
    fs,
    io::{self, Write},
    path::Path,
};

use std::path::PathBuf;

use super::model::{Project, VERSION};

impl Project {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let mut project = Self::validate(serde_json::from_slice(&fs::read(path)?)?)?;
        // a project file names its images beside itself; the running app wants
        // them wherever it was started from, so they are resolved on the way in
        // and made relative again on the way out
        if let Some(base) = parent(path) {
            for stored in project.texture_paths_mut() {
                let path = PathBuf::from(&stored);
                if path.is_relative() {
                    *stored = base.join(path).to_string_lossy().into_owned();
                }
            }
        }
        Ok(project)
    }

    pub(crate) fn parse(source: &str) -> io::Result<Self> {
        Self::validate(serde_json::from_str(source)?)
    }

    fn validate(mut project: Self) -> io::Result<Self> {
        if project.version == 0 || project.version > VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Unsupported project version {}", project.version),
            ));
        }
        project.upgrade();
        if let Some(problem) = project.problem() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, problem));
        }
        Ok(project)
    }

    pub(crate) fn save(&self, path: &Path) -> io::Result<()> {
        // never overwrite good work with a file that cannot be reopened
        if let Some(problem) = self.problem() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, problem));
        }
        // write beside the project so the final rename is atomic
        let parent = parent(path);
        // relative to the project wherever it can be, so a graph and its images
        // move together
        let mut portable = self.clone();
        if let Some(base) = parent {
            for stored in portable.texture_paths_mut() {
                if let Some(beside) = PathBuf::from(&stored)
                    .strip_prefix(base)
                    .ok()
                    .map(|relative| relative.to_string_lossy().into_owned())
                {
                    *stored = beside;
                }
            }
        }
        let mut file = tempfile::NamedTempFile::new_in(parent.unwrap_or(Path::new(".")))?;
        serde_json::to_writer_pretty(&mut file, &portable)?;
        file.write_all(b"\n")?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
}

/// The directory a project file sits in, which is what its image paths are
/// stored relative to.
fn parent(path: &Path) -> Option<&Path> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::model::{Frame, NodeId};

    #[test]
    fn round_trips_the_connected_shader_and_its_invalid_draft() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("graph.json");
        let mut project = Project::new();
        let second = project.add_shader().unwrap();
        let draft = "@fragment\nfn fs_main( // Unfinished\n";
        assert!(project.set_source(second, draft.into()));
        project.connect(Some(second));
        project.save(&path).unwrap();

        let reopened = Project::open(&path).unwrap();
        assert_eq!(reopened, project);
        assert_eq!(reopened.source(second), Some(draft));
        assert_eq!(reopened.output(), Some(second));
    }

    // a graph and the images beside it move together, so the file stores the
    // way there from itself rather than from whoever saved it
    #[test]
    fn an_image_beside_the_project_is_stored_relative_to_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("graph.json");
        let beside = directory.path().join("noise.png");
        let elsewhere = PathBuf::from("/tmp/rasterloom-elsewhere.png");
        let mut project = Project::new();
        let near = project.add_texture().unwrap();
        let far = project.add_texture().unwrap();
        assert!(project.set_texture_path(near, Some(beside.to_string_lossy().into_owned())));
        assert!(project.set_texture_path(far, Some(elsewhere.to_string_lossy().into_owned())));
        project.save(&path).unwrap();

        let written = fs::read_to_string(&path).unwrap();
        assert!(written.contains("\"noise.png\""), "{written}");
        assert!(
            written.contains(&elsewhere.to_string_lossy().into_owned()),
            "a file somewhere else keeps its own path: {written}"
        );

        let reopened = Project::open(&path).unwrap();
        assert_eq!(
            reopened.texture_path(near).map(PathBuf::from),
            Some(beside),
            "the way back to the image is resolved on the way in"
        );
        assert_eq!(
            reopened.texture_path(far).map(PathBuf::from),
            Some(elsewhere)
        );
        assert_eq!(reopened, project, "the round trip is lossless");
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "a position is stored verbatim, so it comes back bit for bit"
    )]
    fn a_version_1_project_keeps_its_output_and_its_cards() {
        let project = Project::parse(
            r#"{
                "version": 1,
                "shaders": { "1": "@fragment\nfn fs_main() {}\n" },
                "output": 1,
                "positions": { "1": [12.0, 34.0] },
                "output_at": [56.0, 78.0]
            }"#,
        )
        .unwrap();
        assert_eq!(project.output(), Some(1));
        assert_eq!(project.position(NodeId::Shader(1)), [12.0, 34.0]);
        assert_eq!(project.position(NodeId::Output), [56.0, 78.0]);

        // and the upgrade is what gets written back, not the version 1 fields
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("graph.json");
        project.save(&path).unwrap();
        let written = fs::read_to_string(&path).unwrap();
        assert!(!written.contains("output_at"), "{written}");
        assert_eq!(Project::open(&path).unwrap(), project);
    }

    #[test]
    fn a_version_1_project_still_has_to_connect_a_shader_that_exists() {
        let dangling = Project::parse(r#"{ "version": 1, "shaders": { "1": "" }, "output": 2 }"#);
        assert!(dangling.is_err());
        // and a file from a newer build says so rather than losing what it holds
        let newer = format!(r#"{{ "version": {}, "shaders": {{}} }}"#, VERSION + 1);
        assert!(Project::parse(&newer).is_err());
    }

    // version 3 only added slots a version 2 file never used
    #[test]
    fn a_version_2_project_opens_as_it_was_written() {
        let project = Project::parse(
            r#"{
                "version": 2,
                "shaders": { "1": "@fragment\nfn fs_main() {}\n" },
                "edges": [{ "from": "shader:1", "to": "output" }]
            }"#,
        )
        .unwrap();
        assert_eq!(project.output(), Some(1));
        assert_eq!(project.passes(), Ok(vec![NodeId::Shader(1)]));
    }

    // version 4 only added compute nodes a version 3 file never held
    #[test]
    fn the_compute_preset_shows_the_buffer_its_kernel_fills() {
        let preset = include_str!("../../assets/presets/03_compute_noise.json");
        let project = Project::parse(preset).unwrap();
        assert_eq!(project.name(), Some("Compute Noise Field"));
        assert_eq!(
            project.passes(),
            Ok(vec![NodeId::Compute(1)]),
            "the kernel is the only pass, coloured in by the preview"
        );
        // a square grid, so the preview's sqrt layout puts it on screen as written
        assert_eq!(project.elements(1), 256 * 256);
        assert_eq!(project.attached(NodeId::Compute(1)), Some(1));
    }

    #[test]
    fn a_version_3_project_opens_as_version_4() {
        let project = Project::parse(
            r#"{
                "version": 3,
                "shaders": { "1": "@fragment\nfn fs_main() {}\n" },
                "edges": [{ "from": "shader:1", "to": "output" }]
            }"#,
        )
        .unwrap();
        assert_eq!(project.version, VERSION, "it was written back as current");
        assert_eq!(project.computes().count(), 0);
        assert_eq!(project.passes(), Ok(vec![NodeId::Shader(1)]));
    }

    #[test]
    fn a_compute_pass_survives_the_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("graph.json");
        let mut project = Project::new();
        let compute = project.add_compute().unwrap();
        assert!(project.set_elements(compute, 256));
        assert!(project.set_buffer(1, Some(compute)));
        project.save(&path).unwrap();

        let reopened = Project::open(&path).unwrap();
        assert_eq!(reopened, project);
        assert_eq!(reopened.elements(compute), 256);
        assert_eq!(reopened.buffer(1), Some(compute));
    }

    #[test]
    fn the_bundled_preset_opens() {
        let preset = include_str!("../../assets/presets/01_animated_plasma.json");
        let project = Project::parse(preset).unwrap();
        assert_eq!(project.name(), Some("Animated Plasma"));
        assert_eq!(
            project.title(NodeId::Uniform(1)),
            Some("Plasma Controls"),
            "a preset names its cards"
        );
    }

    #[test]
    fn the_blur_preset_chains_two_passes() {
        let preset = include_str!("../../assets/presets/02_blur_chain.json");
        let project = Project::parse(preset).unwrap();
        assert_eq!(project.name(), Some("Multi-Pass Blur Chain"));
        assert_eq!(
            project.passes(),
            Ok(vec![NodeId::Shader(1), NodeId::Shader(2)]),
            "the rings render first"
        );
        assert_eq!(
            project.input(2, 1),
            Some(Frame::Pass(1)),
            "the blur reads slot 1"
        );
        assert_eq!(
            project.attached(NodeId::Shader(2)),
            Some(1),
            "the radius feeds the blur"
        );
        assert_eq!(project.params_for(NodeId::Shader(2)).len(), 1);

        // and it is written back exactly as it is bundled, so loading a preset
        // and saving it is not an edit
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("graph.json");
        project.save(&path).unwrap();
        assert_eq!(Project::open(&path).unwrap(), project);
    }
}
