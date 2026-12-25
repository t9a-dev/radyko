use std::{num::NonZeroUsize, path::Path, sync::Arc};

use futures::StreamExt;
use tracing::error;

use super::{hls::StreamHandler, state::RecorderState};
use crate::{
    discovery::resolver,
    port::RadikoClient,
    program::{Program, ProgramId},
};

#[derive(Clone)]
pub struct DownloadTimeFreeUseCase {
    http_client: reqwest::Client,
    radiko_client: Arc<dyn RadikoClient>,
    recorder_state: Arc<RecorderState>,
}

impl DownloadTimeFreeUseCase {
    pub fn new(
        http_client: reqwest::Client,
        radiko_client: Arc<dyn RadikoClient>,
        recorder_state: Arc<RecorderState>,
    ) -> Self {
        Self {
            http_client,
            radiko_client,
            recorder_state,
        }
    }

    pub async fn exec(
        &self,
        output_root_dir: &Path,
        download_concurrency: NonZeroUsize,
    ) -> anyhow::Result<()> {
        // 有効なトークンが確実に利用できるように毎回リフレッシュする。
        self.radiko_client.refresh_auth().await?;

        let reserved_program_ids =
            futures::stream::iter(self.recorder_state.collect_aired_program_ids(None).await?);
        let mut download_results = reserved_program_ids
            .then(|reserved_program_id| async move {
                let resolved_program = resolver::resolve_program_id(
                    Arc::clone(&self.radiko_client),
                    &reserved_program_id,
                )
                .await;
                /*
                録音予約リストから読み取ったProgramIdをそのまま録音完了時まで使い回す
                録音予約リストの情報と解決した番組情報から得られるProgramIdが異なる場合(end_atに数分程度の差がある)
                タイムフリーダウンロード後に録音情報を削除することができないケースに遭遇した
                */
                (reserved_program_id, resolved_program)
            })
            .filter_map(|(reserved_id, program)| async move {
                match program {
                    Ok(Some(program)) => Some((reserved_id, program)),
                    Ok(None) => None,
                    Err(e) => {
                        error!("failed resolve program error: {e:#?}");
                        None
                    }
                }
            })
            .map(|(reserved_id, program)| {
                let shared_download_concurrency = download_concurrency;
                async move {
                    if let Err(e) = self
                        .download_timefree_program(
                            output_root_dir,
                            &program,
                            shared_download_concurrency,
                        )
                        .await
                    {
                        error!("failed download timefree program: {program:#?} error:{e:#?}");
                        return Err(e);
                    };
                    Ok(reserved_id)
                }
            })
            .buffer_unordered(download_concurrency.get())
            .boxed();

        let mut deletion_reserved_program_handles = tokio::task::JoinSet::new();
        while let Some(download_result) = download_results.next().await {
            match download_result {
                // ダウンロードに成功したら録音予約から削除。失敗していたらそのまま残しておくので次回実行時に処理対象になる。
                Ok(program_id) => {
                    let recorder_state = Arc::clone(&self.recorder_state);
                    deletion_reserved_program_handles.spawn(async move {
                        recorder_state.delete_reserved_program(program_id).await
                    });
                }
                Err(e) => error!("failed download timefree program error: {e:#?}"),
            }
        }
        while let Some(deletion_result) = deletion_reserved_program_handles.join_next().await {
            match deletion_result {
                Ok(Ok(())) => {}
                Ok(Err(e)) => error!("reserved program deletion error: {e:#?}"),
                Err(e) => error!("reserved program deletion task error: {e:#?}"),
            }
        }

        Ok(())
    }

    async fn download_timefree_program(
        &self,
        output_root_dir: &Path,
        program: &Program,
        download_concurrency: NonZeroUsize,
    ) -> anyhow::Result<ProgramId> {
        let stream_media_playlist_urls = self
            .radiko_client
            .concurrent_timefree_medialist_urls(program.program_id(), download_concurrency);
        let file_name = program.output_filename();
        let audio_segments = StreamHandler::new(self.http_client.clone())
            .download_timefree_program(
                stream_media_playlist_urls,
                &program.on_air_duration_for_timefree(),
            )
            .await?;
        tracing::info!("success download audio segments {file_name:#?}");

        let output_dir = program.output_dir(output_root_dir);
        tokio::fs::create_dir_all(&output_dir).await?;
        let recording_file_path = output_dir.join(&file_name);

        // closureに所有権のあるPathBufをムーブする
        let path_for_write = recording_file_path.to_path_buf();
        // 同期I/Oはspawn_blocking内で行う
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(path_for_write)?;
            audio_segments.flush(&mut file)?;
            Ok(())
        })
        .await??;

        tracing::info!("success timefree download {file_name:#?}");
        Ok(program.program_id())
    }
}
