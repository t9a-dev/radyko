use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, RwLock},
};

use jiff::Zoned;
use tokio::sync::{mpsc, oneshot};
use tracing::error;

use crate::{
    config::RadykoConfig,
    port::{RadikoClient, ReservedProgramRepository},
    program::{Program, ProgramId, RadykoDateTime},
};
use crate::{program::RecordingDurationBuffers, time};

pub struct AppState {
    config: Arc<RwLock<RadykoConfig>>,
    radiko_client: Arc<dyn RadikoClient>,
}

impl AppState {
    pub async fn new(
        config: RadykoConfig,
        radiko_client: Arc<dyn RadikoClient>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            config: Arc::new(RwLock::new(config)),
            radiko_client,
        })
    }

    pub fn reload_config(&self, config_path: PathBuf) -> anyhow::Result<()> {
        let radyko_config = RadykoConfig::parse_from_path(config_path)?;

        // writer guardの生存期間を短くしたいのでスコープを明示的に切る
        {
            let mut config_guard = self
                .config
                .write()
                .expect("reserved_programs RwLock poisoned");
            *config_guard = radyko_config;
        }

        Ok(())
    }

    pub fn radiko_client(&self) -> Arc<dyn RadikoClient> {
        Arc::clone(&self.radiko_client)
    }

    pub fn config(&self) -> Arc<RwLock<RadykoConfig>> {
        Arc::clone(&self.config)
    }

    pub fn output_dir(&self) -> PathBuf {
        self.config
            .read()
            .expect("config RwLock poisoned")
            .recording
            .output_dir
            .clone()
    }

    pub fn schedule_update_interval_secs(&self) -> u64 {
        self.config
            .read()
            .expect("config RwLock poisoned")
            .recording
            .schedule_update_interval_secs
    }

    pub fn recording_duration_buffers(&self) -> RecordingDurationBuffers {
        self.config
            .read()
            .expect("config RwLock poisoned")
            .recording
            .duration_buffer_secs
            .clone()
            .into()
    }
}

enum RecorderCommand {
    Reserve(Vec<Program>, oneshot::Sender<Vec<Program>>),
    Recording(ProgramId),
    Delete(ProgramId, oneshot::Sender<()>),
    Recorded(ProgramId),
    CollectReserved(oneshot::Sender<Vec<ProgramId>>),
    CollectAired(Zoned, oneshot::Sender<Vec<ProgramId>>),
}

#[derive(Clone)]
pub struct RecorderState {
    tx: mpsc::Sender<RecorderCommand>,
}

impl RecorderState {
    pub fn new(reserved_program_repository: Arc<dyn ReservedProgramRepository>) -> Self {
        let (tx, rx) = mpsc::channel(64);
        RecorderActor::new(reserved_program_repository).spawn(rx);
        Self { tx }
    }

    pub async fn add_reserve_programs(
        &self,
        programs: Vec<Program>,
    ) -> anyhow::Result<Vec<Program>> {
        let (reply_tx, reply_rx) = oneshot::channel();
        if self
            .tx
            .send(RecorderCommand::Reserve(programs, reply_tx))
            .await
            .is_err()
        {
            error!("recorder actor has alredy been dropped");
        };
        reply_rx
            .await
            .map_err(|_| anyhow::anyhow!("recorder actor has been dropped while responding"))
    }

    pub async fn delete_reserved_program(&self, program_id: ProgramId) -> anyhow::Result<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        if self
            .tx
            .send(RecorderCommand::Delete(program_id, reply_tx))
            .await
            .is_err()
        {
            error!("recorder actor has alredy been dropped");
        };
        reply_rx
            .await
            .map_err(|_| anyhow::anyhow!("recorder actor has been dropped while responding"))
    }

    pub async fn add_recording_program(&self, program_id: ProgramId) {
        if self
            .tx
            .send(RecorderCommand::Recording(program_id))
            .await
            .is_err()
        {
            error!("recorder actor has alredy been dropped");
        };
    }

    pub async fn delete_recording_program(&self, program_id: ProgramId) {
        if self
            .tx
            .send(RecorderCommand::Recorded(program_id))
            .await
            .is_err()
        {
            error!("recorder actor has alredy been dropped");
        };
    }

    pub async fn reserved_program_ids(&self) -> anyhow::Result<Vec<ProgramId>> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(RecorderCommand::CollectReserved(reply_tx))
            .await
            .map_err(|_| anyhow::anyhow!("recorder actor has alredy been dropped"))?;

        reply_rx
            .await
            .map_err(|_| anyhow::anyhow!("recorder actor has been dropped while responding"))
    }

    pub async fn collect_aired_program_ids(
        &self,
        now: Option<Zoned>,
    ) -> anyhow::Result<Vec<ProgramId>> {
        let now = now.unwrap_or(time::now_in_tz_tokyo());
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(RecorderCommand::CollectAired(now, reply_tx))
            .await
            .map_err(|_| anyhow::anyhow!("recorder actor has alredy been dropped"))?;

        reply_rx
            .await
            .map_err(|_| anyhow::anyhow!("recorder actor has been dropped while responding"))
    }
}

struct RecorderActor {
    reserved_programs: HashMap<ProgramId, String>,
    reserved_program_repository: Arc<dyn ReservedProgramRepository>,
    recording_programs: HashSet<ProgramId>,
}

impl RecorderActor {
    pub fn new(reserved_program_repository: Arc<dyn ReservedProgramRepository>) -> Self {
        Self {
            reserved_program_repository,
            reserved_programs: HashMap::new(),
            recording_programs: HashSet::new(),
        }
    }

    fn spawn(mut self, mut rx: mpsc::Receiver<RecorderCommand>) {
        tokio::spawn(async move {
            while let Some(command) = rx.recv().await {
                self.handle(command);
            }
        });
    }

    fn handle(&mut self, command: RecorderCommand) {
        match command {
            RecorderCommand::Reserve(programs, sender) => {
                let added_programs: Vec<Program> = programs
                    .into_iter()
                    .flat_map(|program| {
                        self.reserved_programs
                            .insert(program.program_id(), program.info())
                            .is_none()
                            .then_some(program)
                    })
                    .collect();
                self.persist();
                let _ = sender.send(added_programs);
            }
            RecorderCommand::Recording(programid) => {
                self.recording_programs.insert(programid);
            }
            RecorderCommand::Delete(program_id, sender) => {
                if self.reserved_programs.remove(&program_id).is_none() {
                    tracing::warn!(?program_id, "reserved program not found for deletion");
                    tracing::warn!(?self.reserved_programs,"current reserved programs");
                } else {
                    self.persist();
                }
                // persist()が完了したことをsenderの対であるreceiverに通知することで保証する
                let _ = sender.send(());
            }
            RecorderCommand::Recorded(program_id) => {
                self.recording_programs.remove(&program_id);
            }
            RecorderCommand::CollectReserved(sender) => {
                let _ = sender.send(
                    self.reserved_program_repository
                        .program_ids()
                        .expect("failed load reserved program ids")
                        .into_iter()
                        .map(|(program_id, _)| program_id)
                        .collect(),
                );
            }
            RecorderCommand::CollectAired(now, sender) => {
                let aired_programs: Vec<ProgramId> = self
                    .reserved_programs
                    .iter()
                    .filter(|(program_id, _)| {
                        program_id.end_at().date() < now
                            && !self.recording_programs.contains(*program_id)
                    })
                    .map(|(program_id, _)| program_id.clone())
                    .collect();
                let _ = sender.send(aired_programs);
            }
        };
    }

    fn persist(&self) {
        let mut snapshot = self
            .reserved_programs
            .iter()
            .map(|(id, info)| (id, info.as_str()))
            .collect::<Vec<_>>();
        snapshot.sort_by_key(|(program_id, _)| program_id.start_at().date());

        if let Err(e) = self.reserved_program_repository.save(&snapshot) {
            error!("failed persist reserved programs error: {:#?} ", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::PathBuf, time::Duration};

    use jiff::{ToSpan, civil::DateTime};

    use crate::{
        RADYKO_TZ_NAME,
        program::{EndAt, Program, ProgramId, RadykoDateTime, StartAt, StationId},
        recording::new_file_reserved_repository,
    };

    const DATETIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

    fn setup_recorder_state(reserved_programs_file_path: PathBuf) -> anyhow::Result<RecorderState> {
        Ok(RecorderState::new(new_file_reserved_repository(
            reserved_programs_file_path,
        )?))
    }

    #[tokio::test]
    async fn get_reserved_program_test() -> anyhow::Result<()> {
        let reserved_programs_file = tempfile::NamedTempFile::new()?;
        let sut = setup_recorder_state(reserved_programs_file.path().to_path_buf())?;

        let on_air_duration = 1.hours();
        let dummy_start_at =
            DateTime::strptime(DATETIME_FORMAT, "2000-01-01 00:00:00")?.in_tz(RADYKO_TZ_NAME)?;
        let dummy_end_at = dummy_start_at.checked_add(on_air_duration).unwrap();
        let dummy_title = "オールナイトニッポン".to_string();
        let dummy_performer = "フワちゃん".to_string();
        let program = Program::new(
            ProgramId::new(
                StationId::new("LFR".to_string())?,
                StartAt::new(dummy_start_at),
                EndAt::new(dummy_end_at),
            ),
            dummy_title,
            dummy_performer,
        );

        // 録音予約を永続化(LFR)
        sut.add_reserve_programs(vec![program]).await?;

        // 過去（放送済み）の録音予約を全て取得
        let aired_reserve_program_ids = sut
            .collect_aired_program_ids(Some(
                DateTime::strptime(DATETIME_FORMAT, "2100-01-01 00:00:00")?
                    .in_tz(RADYKO_TZ_NAME)?,
            ))
            .await?;
        assert_eq!(aired_reserve_program_ids.len(), 1);
        assert_eq!(
            *aired_reserve_program_ids.first().unwrap().station_id(),
            StationId::new("LFR".to_string())?
        );

        // 放送が終了していない番組情報は取得できない
        let now =
            DateTime::strptime(DATETIME_FORMAT, "1999-04-02 00:00:00")?.in_tz(RADYKO_TZ_NAME)?;
        let program_ids = sut.collect_aired_program_ids(Some(now)).await?;
        assert!(program_ids.is_empty());

        // 放送が終了している番組情報が取得できる
        let now =
            DateTime::strptime(DATETIME_FORMAT, "2000-04-02 00:00:00")?.in_tz(RADYKO_TZ_NAME)?;
        let program_ids = sut.collect_aired_program_ids(Some(now)).await?;
        assert_eq!(program_ids.len(), 1);
        assert_eq!(
            *program_ids.first().unwrap().station_id(),
            StationId::new("LFR".to_string())?
        );

        Ok(())
    }

    #[tokio::test]
    async fn add_reserve_program_test() -> anyhow::Result<()> {
        let reserved_programs_file = tempfile::NamedTempFile::new()?;
        let sut = setup_recorder_state(reserved_programs_file.path().to_path_buf())?;

        let on_air_duration = 1.hours();
        let start_at =
            DateTime::strptime(DATETIME_FORMAT, "2000-01-01 00:00:00")?.in_tz(RADYKO_TZ_NAME)?;
        let end_at = start_at.checked_add(on_air_duration)?;
        let aired_date_time = end_at.checked_add(Duration::from_hours(1))?;
        let dummy_title = "オールナイトニッポン".to_string();
        let dummy_performer = "フワちゃん".to_string();
        let program = Program::new(
            ProgramId::new(
                StationId::new("LFR".to_string())?,
                StartAt::new(start_at.clone()),
                EndAt::new(end_at.clone()),
            ),
            dummy_title.clone(),
            dummy_performer.clone(),
        );

        // 録音予約を永続化(LFR)
        sut.add_reserve_programs(vec![program.clone()]).await?;
        let aired_programs = sut
            .collect_aired_program_ids(Some(aired_date_time.clone()))
            .await?;
        assert_eq!(aired_programs.len(), 1);

        // 重複した予約情報は登録されない(LFR)
        sut.add_reserve_programs(vec![program.clone()]).await?;
        let aired_programs = sut
            .collect_aired_program_ids(Some(aired_date_time.clone()))
            .await?;
        assert_eq!(aired_programs.len(), 1);

        // 別の放送局(TBS)情報を指定して予約情報を削除
        // 録音予約(LFR)が残っている
        let program = Program::new(
            ProgramId::new(
                StationId::new("TBS".to_string())?,
                StartAt::new(start_at.clone()),
                EndAt::new(end_at.clone()),
            ),
            dummy_title.clone(),
            dummy_performer.clone(),
        );
        sut.delete_reserved_program(program.program_id()).await?;
        let aired_programs = sut
            .collect_aired_program_ids(Some(aired_date_time.clone()))
            .await?;
        assert_eq!(
            *aired_programs.first().unwrap().station_id(),
            StationId::new("LFR".to_string())?
        );

        // 録音が完了したので"LFR"予約情報を削除
        let program = Program::new(
            ProgramId::new(
                StationId::new("LFR".to_string())?,
                StartAt::new(start_at),
                EndAt::new(end_at),
            ),
            dummy_title,
            dummy_performer,
        );
        sut.delete_reserved_program(program.program_id()).await?;
        let aired_programs = sut
            .collect_aired_program_ids(Some(aired_date_time.clone()))
            .await?;
        assert!(aired_programs.is_empty());

        Ok(())
    }

    #[tokio::test]
    async fn collect_aired_programs_test() -> anyhow::Result<()> {
        let reserved_programs_file = tempfile::NamedTempFile::new()?;
        let sut = setup_recorder_state(reserved_programs_file.path().to_path_buf())?;

        let on_air_duration = 1.hours();
        let start_at =
            DateTime::strptime(DATETIME_FORMAT, "2000-01-01 00:00:00")?.in_tz(RADYKO_TZ_NAME)?;
        let end_at = start_at.checked_add(on_air_duration)?;
        let aired_date_time = end_at.checked_add(Duration::from_hours(1))?;
        let dummy_title = "オールナイトニッポン".to_string();
        let dummy_performer = "フワちゃん".to_string();
        let program = Program::new(
            ProgramId::new(
                StationId::new("LFR".to_string())?,
                StartAt::new(start_at.clone()),
                EndAt::new(end_at.clone()),
            ),
            dummy_title.clone(),
            dummy_performer.clone(),
        );

        // 録音予約を永続化(LFR)
        sut.add_reserve_programs(vec![program.clone()]).await?;
        // 録音中に追加
        sut.add_recording_program(program.program_id()).await;
        let aired_programs = sut
            .collect_aired_program_ids(Some(aired_date_time.clone()))
            .await?;
        // 録音中の番組は放送済みとして取得対象とならない
        assert_eq!(aired_programs.len(), 0);

        // 重複した予約情報は登録されない(LFR)
        sut.add_reserve_programs(vec![program.clone()]).await?;
        // 録音完了したので録音中から削除
        sut.delete_recording_program(program.program_id()).await;
        let aired_programs = sut
            .collect_aired_program_ids(Some(aired_date_time.clone()))
            .await?;
        // 録音中ではないので一意の番組が取得できる
        assert_eq!(aired_programs.len(), 1);

        Ok(())
    }

    #[tokio::test]
    async fn delete_reserved_program_is_persisted() -> anyhow::Result<()> {
        let reserved_programs_file = tempfile::NamedTempFile::new()?;
        let path = reserved_programs_file.path().to_path_buf();
        let sut = setup_recorder_state(path.clone())?;

        let start_at =
            DateTime::strptime(DATETIME_FORMAT, "2000-01-01 00:00:00")?.in_tz(RADYKO_TZ_NAME)?;
        let end_at = start_at.checked_add(1.hours())?;
        let program = Program::new(
            ProgramId::new(
                StationId::new("LFR".to_string())?,
                StartAt::new(start_at),
                EndAt::new(end_at),
            ),
            "オールナイトニッポン".to_string(),
            "フワちゃん".to_string(),
        );

        // 追加が永続化されていることを確認する
        sut.add_reserve_programs(vec![program.clone()]).await?;
        let now =
            DateTime::strptime(DATETIME_FORMAT, "2100-01-01 00:00:00")?.in_tz(RADYKO_TZ_NAME)?;
        assert_eq!(sut.collect_aired_program_ids(Some(now)).await?.len(), 1);

        // ファイルから再ロードして、削除が永続化されていることを確認する
        sut.delete_reserved_program(program.program_id()).await?;
        let reloaded = setup_recorder_state(path)?;
        let now =
            DateTime::strptime(DATETIME_FORMAT, "2100-01-01 00:00:00")?.in_tz(RADYKO_TZ_NAME)?;
        assert!(
            reloaded
                .collect_aired_program_ids(Some(now))
                .await?
                .is_empty()
        );

        Ok(())
    }
}
