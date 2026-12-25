use std::{cmp::Reverse, sync::Arc};

use futures::StreamExt;
use tracing::error;

use crate::{
    cli::RuleArgs,
    command::{
        RADYKO_CACHE_TTL, RADYKO_CONCURRENCY, RADYKO_MAX_ATTEMPTS, write_programs_to_stdout,
    },
    config::{RadykoConfig, credential::RadikoCredential},
    program::RadykoDateTime,
    radiko::new_radiko_client,
    recording::{AppState, output},
};

#[tracing::instrument(name = "cli_command_rule")]
pub async fn run(args: RuleArgs) -> anyhow::Result<()> {
    let radyko_config = RadykoConfig::parse_from_path(args.config.config_path)?;
    let radiko_credential = RadikoCredential::load_from_env_file();
    let radiko_client =
        new_radiko_client(radiko_credential, RADYKO_MAX_ATTEMPTS, RADYKO_CACHE_TTL).await?;
    let app_state = Arc::new(AppState::new(radyko_config, Arc::clone(&radiko_client)).await?);
    output::ensure_writable_output_dir(&app_state.output_dir().to_string_lossy())?;

    let program_selectors = app_state
        .config()
        .read()
        .expect("app_state config RwLock poisoned")
        .collect_program_selectors()?;
    let mut resolve_results = futures::stream::iter(program_selectors)
        .map(|selector| {
            let radiko_client = Arc::clone(&radiko_client);
            async move { selector.resolve(radiko_client).await }
        })
        .buffer_unordered(RADYKO_CONCURRENCY.get())
        .boxed();
    let mut programs = vec![];
    while let Some(result) = resolve_results.next().await {
        match result {
            Ok(resolved_programs) => programs.extend(resolved_programs),
            Err(e) => error!("failed resolve program_selector: {e:#?}"),
        }
    }

    programs.sort_by_key(|p| Reverse(p.start_at().date()));
    write_programs_to_stdout(&programs)?;

    Ok(())
}
