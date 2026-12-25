use std::{
    borrow::Borrow,
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};

#[derive(Debug)]
struct Entry<V> {
    value: V,
    inserted_at: Instant,
}

#[derive(Debug)]
pub struct TypedCache<K, V> {
    inner: tokio::sync::RwLock<HashMap<K, Entry<V>>>,
    ttl: Duration,
}

impl<K, V> TypedCache<K, V> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            inner: tokio::sync::RwLock::new(HashMap::new()),
            ttl,
        }
    }
}

impl<K: Eq + Hash, V: Clone> TypedCache<K, V> {
    pub async fn get<Q>(&self, key: &Q) -> Option<V>
    where
        Q: Eq + Hash + ?Sized,
        K: Borrow<Q>,
    {
        let guard = self.inner.read().await;
        let entry = guard.get(key)?;
        if self.ttl < entry.inserted_at.elapsed() {
            return None;
        }
        Some(entry.value.clone())
    }

    pub async fn insert(&self, key: K, value: V) -> Option<V> {
        let mut guard = self.inner.write().await;
        guard
            .insert(
                key,
                Entry {
                    value,
                    inserted_at: Instant::now(),
                },
            )
            .map(|entry| entry.value)
    }
}

#[cfg(test)]
mod tests {

    use std::ops::Add;

    use super::*;

    #[tokio::test]
    async fn cached_entry() -> anyhow::Result<()> {
        let sut = TypedCache::new(Duration::from_hours(1));
        let cache_key = "k";
        let cache_value = "v";
        sut.insert(cache_key, cache_value).await;

        assert!(sut.get(cache_key).await.is_some_and(|v| v == cache_value));

        Ok(())
    }

    #[tokio::test]
    async fn cached_entry_update() -> anyhow::Result<()> {
        let sut = TypedCache::new(Duration::from_hours(1));
        let cache_key = "k";
        let cache_value = "v";
        sut.insert(cache_key, cache_value).await;

        assert!(sut.get(cache_key).await.is_some_and(|v| v == cache_value));

        // update cache
        let update_value = "v2";
        sut.insert(cache_key, update_value).await;
        assert!(sut.get(cache_key).await.is_some_and(|v| v == update_value));

        Ok(())
    }

    #[tokio::test]
    async fn cached_entry_when_expired() -> anyhow::Result<()> {
        let cache_ttl = Duration::from_millis(1);
        let sut = TypedCache::new(cache_ttl);
        let cache_ttl_expired_duration = cache_ttl.add(Duration::from_millis(1));
        let cache_key = "k";
        let cache_value = "v";
        sut.insert(cache_key, cache_value).await;

        // キャシュ切れを待機
        tokio::time::sleep(cache_ttl_expired_duration).await;
        assert!(sut.get(cache_key).await.is_none());

        Ok(())
    }
}
