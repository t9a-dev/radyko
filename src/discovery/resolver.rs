use std::{collections::HashMap, sync::Arc};

use crate::{
    port::RadikoClient,
    program::{Program, ProgramId, StartAt},
};

pub async fn resolve_program_id(
    radiko_client: Arc<dyn RadikoClient>,
    id: &ProgramId,
) -> anyhow::Result<Option<Program>> {
    let radiko_client = radiko_client.clone();
    radiko_client
        .find_program(id.start_at(), id.station_id())
        .await
}

pub async fn start_time_to_programs(
    radiko_client: Arc<dyn RadikoClient>,
    station_id: &str,
) -> anyhow::Result<HashMap<StartAt, Program>> {
    Ok(radiko_client
        .weekly_programs(station_id)
        .await?
        .programs()
        .iter()
        .map(|program| (program.start_at(), program.clone()))
        .collect::<HashMap<_, _>>())
}
