use crate::program::ProgramId;

pub trait ReservedProgramRepository: Sync + Send {
    fn program_ids(&self) -> anyhow::Result<Vec<(ProgramId, String)>>;

    fn save(&self, programs: &[(&ProgramId, &str)]) -> anyhow::Result<()>;
}
