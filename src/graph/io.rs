//! validates project files on open and saves them atomically as json

use std::{
    fs,
    io::{self, Write},
    path::Path,
};

use super::model::{Project, VERSION};

impl Project {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        Self::validate(serde_json::from_slice(&fs::read(path)?)?)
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
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
        let mut file = tempfile::NamedTempFile::new_in(parent.unwrap_or(Path::new(".")))?;
        serde_json::to_writer_pretty(&mut file, self)?;
        file.write_all(b"\n")?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::model::NodeId;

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
        assert_eq!(project.passes(), Ok(vec![1]));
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
        assert_eq!(project.passes(), Ok(vec![1, 2]), "the rings render first");
        assert_eq!(project.input(2, 1), Some(1), "the blur reads slot 1");
        assert_eq!(project.attached(2), Some(1), "the radius feeds the blur");
        assert_eq!(project.params_for(2).len(), 1);

        // and it is written back exactly as it is bundled, so loading a preset
        // and saving it is not an edit
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("graph.json");
        project.save(&path).unwrap();
        assert_eq!(Project::open(&path).unwrap(), project);
    }
}
