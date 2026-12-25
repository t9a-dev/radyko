use crate::{
    cli::SearchArgs,
    command::{RADYKO_CACHE_TTL, RADYKO_MAX_ATTEMPTS, write_programs_to_stdout},
    discovery::{
        search,
        types::{Keyword, Station},
    },
    radiko::new_radiko_client,
};

#[tracing::instrument(name = "cli_command_search")]
pub async fn run(args: SearchArgs) -> anyhow::Result<()> {
    let radiko_client = new_radiko_client(None, RADYKO_MAX_ATTEMPTS, RADYKO_CACHE_TTL).await?;
    let search_result = search::search_programs(
        radiko_client,
        Keyword::new(args.keyword),
        Station::new(args.station_id),
    )
    .await?;
    write_programs_to_stdout(search_result.programs())?;

    Ok(())
}
