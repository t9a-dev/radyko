use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use jiff::Zoned;
use tracing::{debug, error, info, trace};

use super::{event::RecordingEvent, hls::StreamHandler, state::RecorderState};
use crate::{
    port::RadikoClient,
    program::{Program, RecordingDurationBuffers},
    time,
};

#[derive(Clone)]
pub struct ReserveProgramUseCase {
    tx: tokio::sync::mpsc::Sender<ReserveCommand>,
}

impl ReserveProgramUseCase {
    pub fn new(deps: Arc<ReserveProgramDeps>) -> Self {
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        ReserveProgramActor::new(deps).spawn(rx);

        Self { tx }
    }

    pub async fn exec(self, now: Option<Zoned>, programs: Vec<Program>) -> anyhow::Result<()> {
        let now = now.unwrap_or(time::now_in_tz_tokyo());
        self.tx.send(ReserveCommand::Add((now, programs))).await?;

        Ok(())
    }
}

enum ReserveCommand {
    Add((Zoned, Vec<Program>)),
}

#[derive(Clone)]
struct ReserveProgramActor {
    inner: Arc<ReserveProgramDeps>,
}
pub struct ReserveProgramDeps {
    pub radiko_client: Arc<dyn RadikoClient>,
    pub recorder_state: Arc<RecorderState>,
    pub http_client: reqwest::Client,
    pub output_root_dir: PathBuf,
    pub recording_duration_buffers: RecordingDurationBuffers,
}

impl ReserveProgramActor {
    pub fn new(deps: Arc<ReserveProgramDeps>) -> Self {
        Self { inner: deps }
    }

    fn spawn(self, mut rx: tokio::sync::mpsc::Receiver<ReserveCommand>) {
        tokio::spawn(async move {
            while let Some(command) = rx.recv().await {
                if let Err(e) = self.handle(command).await {
                    error!("{e:#?}");
                };
            }
        });
    }

    async fn handle(&self, command: ReserveCommand) -> anyhow::Result<()> {
        match command {
            ReserveCommand::Add((now, programs)) => {
                let added_programs = self
                    .inner
                    .recorder_state
                    .add_reserve_programs(programs)
                    .await?;
                for added_program in added_programs {
                    let this = self.clone();
                    let now = now.clone();
                    tokio::spawn(async move {
                        let event = this.reserve(&now, added_program).await;
                        Self::recording_event_handler(&this.inner.recorder_state, event).await;
                    });
                }
                Ok(())
            }
        }
    }

    async fn reserve(&self, now: &Zoned, program: Program) -> RecordingEvent {
        // 番組開始時間までの秒数を計算してsleep
        let wait_for_on_air_secs = program
            .to_live_on_air_duration(now, &self.inner.recording_duration_buffers.start_buffer())
            .as_secs();
        info!("reserve : {}", &program.info());
        debug!("wait for on air secs: {}", wait_for_on_air_secs);
        tokio::time::sleep(Duration::from_secs(wait_for_on_air_secs)).await;

        // ライブ録音処理開始
        let _ = self
            .inner
            .radiko_client
            .refresh_auth()
            .await
            .map_err(|e| error!("failed refresh auth radiko client: {e:#?}"));

        if let Err(e) =
            tokio::fs::create_dir_all(program.output_dir(&self.inner.output_root_dir)).await
        {
            error!("create recording dir error: {:#?}", e)
        };

        let program_id = program.program_id();
        match self.start_live_recording(program).await {
            Ok(_) => RecordingEvent::Done(program_id),
            Err(e) => {
                error!("recording error: {:#?}", e);
                RecordingEvent::Fail(program_id)
            }
        }
    }

    async fn start_live_recording(&self, program: Program) -> anyhow::Result<()> {
        let program_info = program.info();
        let on_air_duration =
            program.on_air_duration_for_live(&self.inner.recording_duration_buffers);
        trace!(
            "recording for live: on_air_duration_secs: {:#?}, program: {}",
            on_air_duration, program_info
        );

        let media_playlist_url = self
            .inner
            .radiko_client
            .media_playlist_url_for_live(program.station_id())
            .await?;
        info!("start recording for live: {}", program_info);
        self.inner
            .recorder_state
            .add_recording_program(program.program_id())
            .await;
        let audio_segments = StreamHandler::default()
            .start_recording(media_playlist_url, &on_air_duration)
            .await?;

        let output_dir = program.output_dir(&self.inner.output_root_dir);
        tokio::fs::create_dir_all(output_dir.clone()).await?;
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let file_path = Path::new(&output_dir).join(program.output_filename());
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&file_path)?;
            audio_segments.flush(&mut file)?;
            tracing::info!("live recording flushed: {file_path:#?}");
            Ok(())
        })
        .await?
    }

    async fn recording_event_handler(recorder_state: &RecorderState, event: RecordingEvent) {
        match event {
            RecordingEvent::Done(program_id) => {
                // 録音処理に成功したので録音予約情報、録音中リストから削除
                let _ = recorder_state
                    .delete_reserved_program(program_id.clone())
                    .await;
                recorder_state.delete_recording_program(program_id).await;
            }
            RecordingEvent::Fail(program_id) => {
                // 録音予約時点で録音予約は永続化されており、録音成功時に録音情報が削除される
                // タイムフリーダウンロード処理成功時点で永続化してある録音予約情報が削除される
                // ここでは録音予約情報を削除せず、ログだけ出力する
                info!("リアルタイム録音処理に失敗: {}", program_id);
                // 録音処理自体は完了しているので録音中リストから削除
                recorder_state.delete_recording_program(program_id).await;
            }
        }
    }
}
