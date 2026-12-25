mod api;
mod client;
pub(crate) mod dto;
mod mapper;

pub use client::new_radiko_client;

#[cfg(test)]
mod test_helper {
    use std::sync::Arc;

    use reqwest::Client;
    use tokio::sync::RwLock;

    use crate::command::RADYKO_CACHE_TTL;
    use crate::config::credential::RadikoCredential;
    use crate::radiko::api::{
        auth::RadikoAuth, program::RadikoProgram, search::RadikoSearch, station::RadikoStation,
        stream::RadikoStream,
    };
    use crate::test_helper::TEST_RADIKO_AUTH_MAX_ATTEMPTS;

    pub enum AuthType {
        Normal,
        AreaFree,
    }

    // tokio::sync
    static RADIKO_AUTH: tokio::sync::OnceCell<Arc<RwLock<RadikoAuth>>> =
        tokio::sync::OnceCell::const_new();
    static RADIKO_AUTH_AREA_FREE: tokio::sync::OnceCell<Arc<RwLock<RadikoAuth>>> =
        tokio::sync::OnceCell::const_new();
    static RADIKO_STREAM: tokio::sync::OnceCell<RadikoStream> = tokio::sync::OnceCell::const_new();
    // std::sync
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    static RADIKO_STATION: std::sync::OnceLock<RadikoStation> = std::sync::OnceLock::new();
    static RADIKO_SEARCH: std::sync::OnceLock<RadikoSearch> = std::sync::OnceLock::new();
    static RADIKO_PROGRAM: std::sync::OnceLock<RadikoProgram> = std::sync::OnceLock::new();

    pub fn reqwest_client() -> &'static reqwest::Client {
        CLIENT.get_or_init(Client::new)
    }

    pub async fn radiko_auth(auth_type: AuthType) -> &'static Arc<RwLock<RadikoAuth>> {
        match auth_type {
            AuthType::Normal => {
                RADIKO_AUTH
                    .get_or_init(|| async {
                        Arc::new(RwLock::new(
                            RadikoAuth::new(None, TEST_RADIKO_AUTH_MAX_ATTEMPTS)
                                .await
                                .unwrap(),
                        ))
                    })
                    .await
            }
            AuthType::AreaFree => {
                RADIKO_AUTH_AREA_FREE
                    .get_or_init(|| async {
                        let credential = RadikoCredential::load_from_env_file();
                        Arc::new(RwLock::new(
                            RadikoAuth::new(credential, TEST_RADIKO_AUTH_MAX_ATTEMPTS)
                                .await
                                .unwrap(),
                        ))
                    })
                    .await
            }
        }
    }

    pub async fn radiko_stream(auth_type: AuthType) -> &'static RadikoStream {
        RADIKO_STREAM
            .get_or_init(|| async { RadikoStream::new(radiko_auth(auth_type).await.clone()) })
            .await
    }

    pub fn radiko_station() -> &'static RadikoStation {
        RADIKO_STATION.get_or_init(|| RadikoStation::new(RADYKO_CACHE_TTL))
    }

    pub fn radiko_search() -> &'static RadikoSearch {
        RADIKO_SEARCH.get_or_init(|| RadikoSearch::new(reqwest_client().clone(), RADYKO_CACHE_TTL))
    }

    pub fn radiko_program() -> &'static RadikoProgram {
        RADIKO_PROGRAM
            .get_or_init(|| RadikoProgram::new(reqwest_client().clone(), RADYKO_CACHE_TTL))
    }
}
