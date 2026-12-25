use std::{sync::Arc, time::Duration};

use anyhow::Context;

use crate::{
    program::{Program, Programs, StartAt, StationId},
    radiko::{
        api::{cache::TypedCache, endpoint::Endpoint},
        dto::xml::program_xml::RadikoProgramXml,
    },
};

#[derive(Debug, Clone)]
pub struct RadikoProgram {
    inner: Arc<RadikoProgramRef>,
}

#[derive(Debug)]
struct RadikoProgramRef {
    client: reqwest::Client,
    now_on_air_programs_cache: TypedCache<String, Programs>,
    weekly_programs_by_station_cache: TypedCache<String, Programs>,
}

impl RadikoProgram {
    pub fn new(client: reqwest::Client, cache_ttl: Duration) -> Self {
        Self {
            inner: Arc::new(RadikoProgramRef {
                client,
                now_on_air_programs_cache: TypedCache::new(cache_ttl),
                weekly_programs_by_station_cache: TypedCache::new(cache_ttl),
            }),
        }
    }

    pub async fn now_on_air_programs(&self, area_id: &str) -> anyhow::Result<Programs> {
        if let Some(cache) = self.inner.now_on_air_programs_cache.get(area_id).await {
            return Ok(cache);
        }

        let res = self
            .inner
            .client
            .get(Endpoint::now_on_air_programs(area_id))
            .send()
            .await?
            .text()
            .await?;

        let radiko_program_xml: RadikoProgramXml = quick_xml::de::from_str(&res)?;
        let radiko_program = Programs::try_from(radiko_program_xml)?;
        self.inner
            .now_on_air_programs_cache
            .insert(area_id.to_string(), radiko_program.clone())
            .await;

        Ok(radiko_program)
    }

    pub async fn weekly_programs_by_station(&self, station_id: &str) -> anyhow::Result<Programs> {
        if let Some(cache) = self
            .inner
            .weekly_programs_by_station_cache
            .get(station_id)
            .await
        {
            return Ok(cache);
        }

        let endpoint = Endpoint::weekly_programs_endpoint(station_id);
        let res = self
            .inner
            .client
            .get(&endpoint)
            .send()
            .await?
            .text()
            .await?;

        let radiko_program_xml: RadikoProgramXml = quick_xml::de::from_str(&res)
            .with_context(|| format!("failed deserialize programs. endpoint: {endpoint}"))?;
        let radiko_program = Programs::try_from(radiko_program_xml)?;
        self.inner
            .weekly_programs_by_station_cache
            .insert(station_id.to_string(), radiko_program.clone())
            .await;

        Ok(radiko_program)
    }

    pub async fn find_program(
        &self,
        station_id: &StationId,
        start_at: &StartAt,
    ) -> anyhow::Result<Option<Program>> {
        let StationId(station_id) = station_id;
        if let Some(cache) = self
            .inner
            .weekly_programs_by_station_cache
            .get(station_id)
            .await
        {
            return Ok(cache.find_program(start_at));
        }

        let endpoint = Endpoint::weekly_programs_endpoint(station_id);
        let res = self
            .inner
            .client
            .get(&endpoint)
            .send()
            .await?
            .text()
            .await?;

        let radiko_program: RadikoProgramXml = quick_xml::de::from_str(&res)
            .with_context(|| format!("failed deserialize programs. endpoint: {endpoint}"))?;
        let programs = Programs::try_from(radiko_program)?;
        self.inner
            .weekly_programs_by_station_cache
            .insert(station_id.to_string(), programs.clone())
            .await;

        Ok(programs.find_program(start_at))
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Not;

    use crate::{constants::test_constants::TEST_STATION_ID, radiko::test_helper::radiko_program};

    #[tokio::test]
    #[ignore = "radiko apiに依存"]
    async fn get_now_on_air_programs_smoke() -> anyhow::Result<()> {
        let radiko_program = radiko_program();
        let programs = radiko_program.now_on_air_programs("JP13").await?;
        assert!(programs.programs().is_empty().not());

        Ok(())
    }

    #[tokio::test]
    #[ignore = "radiko apiに依存"]
    async fn weekly_programs_from_station_smoke() -> anyhow::Result<()> {
        let radiko_program = radiko_program();
        let station_weekly_programs = radiko_program
            .weekly_programs_by_station(TEST_STATION_ID)
            .await?;
        assert!(station_weekly_programs.programs().is_empty().not());

        Ok(())
    }
}
