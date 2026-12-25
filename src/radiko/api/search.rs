use std::time::Duration;

use serde_derive::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use strum_macros::{AsRefStr, Display};
use thiserror::Error;

use crate::{
    program::Programs,
    radiko::{
        api::{cache::TypedCache, endpoint::Endpoint},
        dto::json::program_json::RootJson,
    },
};
use anyhow::{Context, Result};

#[derive(Error, Debug, PartialEq, Eq)]
pub enum SearchConditionError {
    #[error("search condition keyword is required")]
    RequireKeyword,
}

#[derive(Debug)]
pub struct RadikoSearch {
    client: reqwest::Client,
    programs_cache: TypedCache<RadikoSearchCondition, Programs>,
}

impl RadikoSearch {
    pub fn new(client: reqwest::Client, cache_ttl: Duration) -> Self {
        Self {
            client,
            programs_cache: TypedCache::new(cache_ttl),
        }
    }

    pub async fn search_programs(&self, condition: RadikoSearchCondition) -> Result<Programs> {
        if condition.key.is_empty() {
            return Err(SearchConditionError::RequireKeyword.into());
        }

        if let Some(cache) = self.programs_cache.get(&condition).await {
            return Ok(cache);
        }
        let res = &self
            .client
            .get(Endpoint::search_endpoint())
            .query(&condition.to_query_params())
            .send()
            .await?
            .text()
            .await?;
        let programs: Programs = serde_json::from_str::<RootJson>(res)?
            .try_into()
            .context("response json deserialize error")?;
        self.programs_cache
            .insert(condition, programs.clone())
            .await;

        Ok(programs)
    }
}

#[derive(Debug, Clone, Copy, Display, AsRefStr, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Filter {
    #[strum(to_string = "future")]
    Live,
    #[strum(to_string = "")]
    All,
    #[strum(to_string = "past")]
    Timefree,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct RadikoSearchCondition {
    /// キーワード
    pub key: Vec<String>,
    pub filter: Option<Filter>,
    pub start_day: Option<String>,
    pub end_day: Option<String>,
    pub row_limit: Option<i32>,
    pub area_id: Option<Vec<String>>,
    pub station_id: Option<Vec<String>>,
    pub cur_area_id: Option<String>,
}

impl Default for RadikoSearchCondition {
    fn default() -> Self {
        Self {
            filter: Some(Filter::Live),
            row_limit: Some(50),
            key: Default::default(),
            start_day: Default::default(),
            end_day: Default::default(),
            area_id: Default::default(),
            station_id: Default::default(),
            cur_area_id: Default::default(),
        }
    }
}
impl RadikoSearchCondition {
    pub fn new() -> Self {
        Self::default()
    }
}

impl RadikoSearchCondition {
    fn to_query_params(&self) -> Vec<(String, String)> {
        let mut params = Vec::new();

        for key in &self.key {
            params.push(("key".to_string(), key.clone()));
        }

        if let Some(station_ids) = &self.station_id {
            for station_id in station_ids {
                params.push(("station_id".to_string(), station_id.clone()));
            }
        }

        if let Some(area_ids) = &self.area_id {
            for area_id in area_ids {
                params.push(("area_id".to_string(), area_id.clone()));
            }
        }

        if let Some(cur_area_id) = &self.cur_area_id {
            params.push(("cur_area_id".to_string(), cur_area_id.clone()));
        }

        if let Some(start_day) = &self.start_day {
            params.push(("start_day".to_string(), start_day.clone()));
        }

        if let Some(end_day) = &self.end_day {
            params.push(("end_day".to_string(), end_day.clone()));
        }

        if let Some(filter) = &self.filter {
            params.push(("filter".to_string(), filter.to_string().clone()));
        }

        if let Some(row_limit) = &self.row_limit {
            params.push(("row_limit".to_string(), row_limit.to_string()));
        }

        params
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Not;

    use crate::{constants::test_constants::TEST_STATION_ID, radiko::test_helper::radiko_search};

    use super::*;

    #[tokio::test]
    #[ignore = "radiko apiに依存"]
    async fn find_program_keyword_test() -> Result<()> {
        let radiko_search = radiko_search();
        let mut search_condition = RadikoSearchCondition::new();
        search_condition
            .key
            .push("オールナイトニッポン".to_string());

        let search_result = radiko_search.search_programs(search_condition).await?;
        assert!(search_result.programs().is_empty().not());

        Ok(())
    }

    #[tokio::test]
    #[ignore = "radiko apiに依存"]
    async fn find_program_keyword_required_test() -> Result<()> {
        let radiko_search = radiko_search();
        let mut search_condition = RadikoSearchCondition::new();
        search_condition.station_id = Some(vec![TEST_STATION_ID.to_string()]);

        let search_result = radiko_search.search_programs(search_condition).await;
        assert_eq!(
            search_result
                .unwrap_err()
                .downcast_ref::<SearchConditionError>()
                .unwrap(),
            &SearchConditionError::RequireKeyword
        );

        Ok(())
    }
}
