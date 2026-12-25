#![allow(dead_code)]

#[cfg(test)]
pub mod tests_common {
    use std::io::BufReader;
    use std::io::Cursor;
    use std::num::NonZeroU32;
    use std::num::NonZeroUsize;
    use std::sync::Arc;
    use std::time::Duration;

    use radyko::config;
    use radyko::config::RadykoConfig;
    use radyko::port::RadikoClient;
    use radyko::radiko::new_radiko_client;
    use sanitise_file_name::sanitise;
    use tokio::sync::OnceCell;
    use walkdir::WalkDir;

    /// RN2(ラジオNIKKEI第2)は地域判定に関わらず安定して視聴できるためハードコーディング
    pub const TEST_STATION_ID: &str = "RN2";
    pub const TEST_EMPTY_KEYWORDS_CONFIG_PATH: &str = "tests/fixtures/empty_keywords_radyko.toml";
    pub const TEST_EMPTY_RULES_CONFIG_PATH: &str = "tests/fixtures/empty_rules_radyko.toml";
    pub const TEST_CONCURRENCY: NonZeroUsize = const { NonZeroUsize::new(2).unwrap() };
    pub const TEST_RADIKO_AUTH_MAX_ATTEMPTS: NonZeroU32 = const { NonZeroU32::new(10).unwrap() };
    pub const TEST_RADIKO_CACHE_TTL: Duration = Duration::from_mins(30);

    static RADIKO_CLIENT: tokio::sync::OnceCell<Arc<dyn RadikoClient>> = OnceCell::const_new();

    pub fn load_example_config() -> anyhow::Result<RadykoConfig> {
        let cursor = Cursor::new(config::EXAMPLE_CONFIG);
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

    pub fn exists_file(dir: &str, target_file_name: &str) -> bool {
        WalkDir::new(dir)
            .into_iter()
            .filter_map(Result::ok)
            .any(|entry| {
                entry.file_type().is_file()
                    && Some(sanitise(entry.file_name().to_str().unwrap()))
                        == Some(sanitise(target_file_name))
            })
    }
}
