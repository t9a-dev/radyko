pub mod cli;
pub mod command;
pub mod config;
mod constants;
pub mod discovery;
pub mod media;
pub mod port;
pub mod program;
pub mod radiko;
pub mod recording;
pub mod telemetry;
mod time;

pub use time::now_in_tz_tokyo;

pub const RADYKO_TZ_NAME: &str = "Asia/Tokyo";

#[cfg(test)]
pub mod test_helper {

    use std::{
        io::{BufReader, Cursor},
        num::NonZeroU32,
        sync::Arc,
        time::Duration,
    };

    use anyhow::Context;
    use jiff::{Zoned, civil::DateTime};
    use reqwest::Client;
    use tokio::sync::{self, OnceCell};

    use crate::{
        RADYKO_TZ_NAME,
        config::{EXAMPLE_CONFIG, RadykoConfig, credential::RadikoCredential},
        port::RadikoClient,
        radiko::new_radiko_client,
    };

    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    static RADIKO_CLIENT: sync::OnceCell<Arc<dyn RadikoClient>> = OnceCell::const_new();
    static AREA_FREE_RADIKO_CLIENT: sync::OnceCell<Arc<dyn RadikoClient>> = OnceCell::const_new();

    pub const TEST_RADIKO_AUTH_MAX_ATTEMPTS: NonZeroU32 = const { NonZeroU32::new(5).unwrap() };
    pub const TEST_RADIKO_CACHE_TTL: Duration = Duration::from_mins(30);

    pub fn reqwest_client() -> &'static reqwest::Client {
        CLIENT.get_or_init(Client::new)
    }

    pub fn load_example_config() -> anyhow::Result<RadykoConfig> {
        let cursor = Cursor::new(EXAMPLE_CONFIG);
        let reader = BufReader::new(cursor);

        RadykoConfig::parse(reader)
    }

    pub async fn radiko_client() -> &'static Arc<dyn RadikoClient> {
        RADIKO_CLIENT
            .get_or_init(|| async {
                new_radiko_client(None, TEST_RADIKO_AUTH_MAX_ATTEMPTS, TEST_RADIKO_CACHE_TTL)
                    .await
                    .unwrap()
            })
            .await
    }

    pub async fn area_free_radiko_client() -> &'static Arc<dyn RadikoClient> {
        AREA_FREE_RADIKO_CLIENT
            .get_or_init(|| async {
                let credential = RadikoCredential::load_from_env_file().unwrap();
                new_radiko_client(
                    Some(credential),
                    TEST_RADIKO_AUTH_MAX_ATTEMPTS,
                    TEST_RADIKO_CACHE_TTL,
                )
                .await
                .unwrap()
            })
            .await
    }

    /// "%Y-%m-%d %H:%M:%S" -> Zoned in Asia/Tokyo
    pub fn parse_datetime_in_tz_tokyo(s: &str) -> Zoned {
        DateTime::strptime("%Y-%m-%d %H:%M:%S", s)
            .with_context(|| format!("parse_datetime_in_tz_tokyo error s: {s}"))
            .unwrap()
            .in_tz(RADYKO_TZ_NAME)
            .unwrap()
    }
}
