use crate::program::ProgramId;

pub enum RecordingEvent {
    Done(ProgramId),
    Fail(ProgramId),
}
