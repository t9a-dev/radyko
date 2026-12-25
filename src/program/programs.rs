use crate::program::{Program, StartAt};

#[derive(Debug, Clone)]
pub struct Programs {
    programs: Vec<Program>,
}

impl Programs {
    pub fn new(programs: Vec<Program>) -> Self {
        Self { programs }
    }

    pub fn programs(&self) -> &[Program] {
        &self.programs
    }

    pub fn find_program(self, start_at: &StartAt) -> Option<Program> {
        self.programs
            .into_iter()
            .find(|p| p.start_at().eq(start_at))
    }
}
