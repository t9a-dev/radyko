mod common;

#[cfg(test)]
mod recording_program_test {
    use std::{sync::Arc, time::Duration};

    use anyhow::Context;
    use radyko::{
        program::{
            BufferSecs, EndAt, EndBuffer, Program, ProgramId, RadykoDateTime,
            RecordingDurationBuffers, StartAt, StartBuffer, StationId,
        },
        recording::{live::ReserveProgramDeps, new_file_reserved_repository, state::RecorderState},
        telemetry::init_telemetry,
    };
    use tempfile::{NamedTempFile, TempDir};

    use crate::common::tests_common::{TEST_STATION_ID, exists_file, radiko_client};
    use radyko::recording::ReserveProgramUseCase;

    #[tokio::test]
    #[ignore = "実際に録音処理を走らせる都合上数秒を要するため"]
    /// cargo test -- --ignored で実行
    async fn now_on_air_recording_test() -> anyhow::Result<()> {
        // Arrange
        init_telemetry("now_on_air_recording_test", None);
        let radiko_client = radiko_client().await;
        let area_id = radiko_client.area_id().await;
        let now_on_air_programs = radiko_client.now_on_air_programs(Some(&area_id)).await?;
        let now = radyko::now_in_tz_tokyo();
        let recording_duration_secs = 5;
        // 今放送している適当な番組を録音
        let program = now_on_air_programs
            .into_iter()
            .find(|program| program.station_id() == StationId(TEST_STATION_ID.to_string()))
            .context("テスト録音で参照するラジオ局（RN2）が見つかりませんでした。")?;
        let reserve_program = Program::new(
            ProgramId::new(
                program.station_id(),
                StartAt::new(now.clone()),
                EndAt::new(now.saturating_add(Duration::from_secs(recording_duration_secs))),
            ),
            program.title(),
            program.performer(),
        );
        let output_program_file_name = reserve_program.output_filename().to_string();
        let programs = vec![reserve_program];
        let recorder_state = RecorderState::new(new_file_reserved_repository(
            NamedTempFile::new()?.path().to_path_buf(),
        )?);
        let output_root_dir = TempDir::new_in("./")?;
        let reserve_program_deps = ReserveProgramDeps {
            radiko_client: Arc::clone(radiko_client),
            recorder_state: Arc::new(recorder_state),
            http_client: reqwest::Client::new(),
            output_root_dir: output_root_dir.path().to_path_buf(),
            recording_duration_buffers: RecordingDurationBuffers::new(
                StartBuffer::new(Duration::from_secs(0)),
                EndBuffer::new(Duration::from_secs(0)),
            ),
        };
        let now = None;
        let sut = ReserveProgramUseCase::new(Arc::new(reserve_program_deps));

        // Act
        sut.exec(now, programs).await?;
        // バックグラウンドで録音処理が実行される時間待機
        tokio::time::sleep(Duration::from_secs(recording_duration_secs + 3)).await;

        // Assert
        assert!(exists_file(
            output_root_dir.path().to_str().unwrap(),
            &output_program_file_name,
        ));
        Ok(())
    }
}
