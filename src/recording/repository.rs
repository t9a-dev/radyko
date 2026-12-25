use std::{
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context;

use crate::{port, program::ProgramId};

pub fn new_file_reserved_repository(
    reserved_state_file_path: PathBuf,
) -> anyhow::Result<Arc<dyn port::ReservedProgramRepository>> {
    match fs::File::create_new(reserved_state_file_path.as_path()) {
        Ok(_) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => Err(e).with_context(|| {
            format!("failed create reserved_program file: {reserved_state_file_path:#?}")
        })?,
    };
    Ok(Arc::new(FileReservedProgramRepository {
        reserved_state_file_path,
    }))
}

struct FileReservedProgramRepository {
    reserved_state_file_path: PathBuf,
}

impl port::ReservedProgramRepository for FileReservedProgramRepository {
    fn program_ids(&self) -> anyhow::Result<Vec<(ProgramId, String)>> {
        ProgramId::parse_from_string(fs::read_to_string(self.reserved_state_file_path.clone())?)
    }

    fn save(&self, programs: &[(&ProgramId, &str)]) -> anyhow::Result<()> {
        let reserved_file_dir =
            Path::new(&self.reserved_state_file_path)
                .parent()
                .context(format!(
                    "failed get reserved_state_file_path parent: {:?}",
                    self.reserved_state_file_path
                ))?;
        let mut temp_file = tempfile::NamedTempFile::new_in(reserved_file_dir)?;

        {
            let mut writer = BufWriter::new(temp_file.as_file_mut());
            for (program_id, program_info) in programs {
                writeln!(writer, "{} {}", program_id, program_info)?;
            }
            writer.flush()?;
        }

        temp_file.persist(&self.reserved_state_file_path)?;

        Ok(())
    }
}
