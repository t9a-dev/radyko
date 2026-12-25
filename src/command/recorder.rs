use crate::{
    cli::RecorderArgs,
    command::{RADYKO_CACHE_TTL, RADYKO_CONCURRENCY, RADYKO_MAX_ATTEMPTS},
    config::{RadykoConfig, credential::RadikoCredential},
    discovery::selector::ProgramSelector,
    port::RadikoClient,
    radiko::new_radiko_client,
    recording::{
        AppState, DownloadTimeFreeUseCase, RecorderState, ReserveProgramUseCase,
        live::ReserveProgramDeps, new_file_reserved_repository, output,
    },
    time,
};
use futures::StreamExt;
use std::{num::NonZeroUsize, path::PathBuf, sync::Arc};
use tracing::error;

// 構造体の内容がまるごと表示されてノイズになるので出力対象外にしている。skip(recorder_state)
#[tracing::instrument(name = "cli_command_recorder" skip(args))]
pub async fn run(args: RecorderArgs) -> anyhow::Result<()> {
    let radyko_config = RadykoConfig::parse_from_path(args.config.config_path.clone())?;
    let radiko_credential = RadikoCredential::load_from_env_file();
    let radiko_client =
        new_radiko_client(radiko_credential, RADYKO_MAX_ATTEMPTS, RADYKO_CACHE_TTL).await?;
    let app_state = Arc::new(AppState::new(radyko_config, radiko_client).await?);
    output::ensure_writable_output_dir(&app_state.output_dir().to_string_lossy())?;

    let mut reserve_schedule_update_interval = tokio::time::interval(
        tokio::time::Duration::from_secs(app_state.schedule_update_interval_secs()),
    );
    // 最初のtick()は即座に完了する
    reserve_schedule_update_interval.tick().await;

    // 録音ファイル出力ディレクトリ直下に録音予約管理ファイルを配置することでコンテナ環境でも追加の設定無しに永続化できる
    let reserved_state_file_path = app_state.output_dir().join("reserved_programs");
    let recorder_state = Arc::new(RecorderState::new(new_file_reserved_repository(
        reserved_state_file_path,
    )?));
    let http_client = reqwest::Client::new();
    let reserve_program_deps = Arc::new(ReserveProgramDeps {
        radiko_client: app_state.radiko_client(),
        recorder_state: Arc::clone(&recorder_state),
        http_client: http_client.clone(),
        output_root_dir: app_state.output_dir(),
        recording_duration_buffers: app_state.recording_duration_buffers(),
    });

    loop {
        let mut program_selectors = app_state
            .config()
            .read()
            .expect("config RwLock poisoned")
            .collect_program_selectors()?;
        if let Ok(reserved_program_ids) = reserve_program_deps
            .recorder_state
            .reserved_program_ids()
            .await
        {
            // 永続化されている録音予約情報からProgramSelectorを生成
            program_selectors.push(ProgramSelector::new_program_id_selector(
                reserved_program_ids,
            ));
        };
        reserve_programs(
            Arc::clone(&reserve_program_deps),
            program_selectors,
            RADYKO_CONCURRENCY,
        )
        .await;

        download_timefree(
            http_client.clone(),
            Arc::clone(&app_state.radiko_client()),
            Arc::clone(&recorder_state),
            app_state.output_dir(),
            RADYKO_CONCURRENCY,
        )
        .await;

        reserve_schedule_update_interval.tick().await;
        if let Err(e) = app_state.reload_config(args.config.config_path.clone()) {
            error!("error reload config: {:#?}", e);
        }
    }
}

async fn reserve_programs(
    reserve_program_deps: Arc<ReserveProgramDeps>,
    program_selectors: Vec<ProgramSelector>,
    concurrency_count: NonZeroUsize,
) {
    let radiko_client = Arc::clone(&reserve_program_deps.radiko_client);
    let reserve_program_usecase = ReserveProgramUseCase::new(reserve_program_deps);
    let mut reserve_results = futures::stream::iter(program_selectors)
        .filter_map(|selector| {
            let radiko_client = Arc::clone(&radiko_client);
            async move {
                match selector.resolve(radiko_client).await {
                    Ok(programs) => Some(programs),
                    Err(e) => {
                        error!("failed resolve program selector: {e:#?}");
                        None
                    }
                }
            }
        })
        .map(|programs| {
            let reserve_program_usecase = reserve_program_usecase.clone();
            async move {
                reserve_program_usecase
                    .exec(Some(time::now_in_tz_tokyo()), programs)
                    .await
            }
        })
        .buffer_unordered(concurrency_count.get())
        .boxed();

    while let Some(result) = reserve_results.next().await {
        if let Err(e) = result {
            error!("reserve error: {:#?}", e);
        }
    }
}

async fn download_timefree(
    http_client: reqwest::Client,
    radiko_client: Arc<dyn RadikoClient>,
    recorder_state: Arc<RecorderState>,
    output_root_dir: PathBuf,
    concurrency_count: NonZeroUsize,
) {
    let download_timefree_usecase =
        DownloadTimeFreeUseCase::new(http_client, Arc::clone(&radiko_client), recorder_state);
    if let Err(e) = download_timefree_usecase
        .exec(&output_root_dir, concurrency_count)
        .await
    {
        error!("timefree download error: {:#?}", e);
    };
}
