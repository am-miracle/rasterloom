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

    fn validate(project: Self) -> io::Result<Self> {
        if project.version != VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Unsupported project version {}", project.version),
            ));
        }
        if project
            .output()
            .is_some_and(|id| project.source(id).is_none())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Output references a missing shader",
            ));
        }
        Ok(project)
    }

    pub(crate) fn save(&self, path: &Path) -> io::Result<()> {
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
}
