use std::{sync::Arc, time::Duration};

use anyhow::Result;
use reqwest::Client;

use crate::{
    radiko::dto::region::{Region, RegionStations},
    radiko::dto::station::Stations,
    radiko::{
        api::endpoint::Endpoint,
        dto::xml::{region_xml::RegionXml, station_xml::StationsXml},
    },
};

use super::cache::TypedCache;

#[derive(Clone)]
pub struct RadikoStation {
    inner: Arc<RadikoStationRef>,
}

struct RadikoStationRef {
    client: Client,
    stations_cache: TypedCache<String, Stations>,
    all_stations_cache: TypedCache<(), Vec<RegionStations>>,
}

impl RadikoStation {
    pub fn new(cache_ttl: Duration) -> Self {
        Self {
            inner: Arc::new(RadikoStationRef {
                client: Client::new(),
                stations_cache: TypedCache::new(cache_ttl),
                all_stations_cache: TypedCache::new(cache_ttl),
            }),
        }
    }

    pub async fn stations_from_area_id(&self, area_id: &str) -> Result<Stations> {
        if let Some(cache) = self.inner.stations_cache.get(area_id).await {
            return Ok(cache);
        }
        let res = self
            .inner
            .client
            .get(Endpoint::station_list_from_area_id_endpoint(area_id))
            .send()
            .await?
            .text()
            .await?;
        let radiko_station_xml: StationsXml = quick_xml::de::from_str(&res)?;
        let radiko_station = Stations::from(radiko_station_xml);
        self.inner
            .stations_cache
            .insert(area_id.to_string(), radiko_station.clone())
            .await;

        Ok(radiko_station)
    }

    pub async fn stations_all(&self) -> Result<Vec<RegionStations>> {
        if let Some(cache) = self.inner.all_stations_cache.get(&()).await {
            return Ok(cache);
        }
        let res = self
            .inner
            .client
            .get(Endpoint::station_list_all_endpoint())
            .send()
            .await?
            .text()
            .await?;
        let region_xml: RegionXml = quick_xml::de::from_str(&res)?;
        let region = Region::from(region_xml).stations_groups;
        self.inner
            .all_stations_cache
            .insert((), region.clone())
            .await;

        Ok(region)
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Not;

    use crate::radiko::test_helper::radiko_station;

    use super::*;

    #[tokio::test]
    #[ignore = "radiko apiに依存"]
    async fn stations_from_area_id_smoke() -> Result<()> {
        let radiko_station = radiko_station();
        let area_id = "JP13"; // TOKYO JAPAN
        let _stations_from_area = radiko_station.stations_from_area_id(area_id).await?;

        Ok(())
    }

    #[tokio::test]
    #[ignore = "radiko apiに依存"]
    async fn stations_all_smoke() -> Result<()> {
        let radiko_station = radiko_station();
        let all_stations = radiko_station.stations_all().await?;
        assert!(all_stations.is_empty().not());

        Ok(())
    }
}
