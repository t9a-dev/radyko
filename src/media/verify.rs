use std::time::Duration;

use anyhow::{Context, ensure};

/// 録音時間が要求時間を満たしているか検証する
pub fn verify_enough_duration(
    total_duration: &Duration,
    expected_duration: &Duration,
) -> anyhow::Result<()> {
    /// 番組の実録音時間は正確に番組情報どおりではない
    /// 番組情報の欠落許容時間は固定秒数のみでは判定が難しいので比率も利用する
    const MIN_TOLERANCE_SECS: Duration = Duration::from_secs(5);
    const SHORTFALL_RATIO: f64 = 0.005; // 0.5%

    let tolerance = expected_duration
        .mul_f64(SHORTFALL_RATIO)
        .max(MIN_TOLERANCE_SECS);
    let minimum_duration = expected_duration.checked_sub(tolerance)
        .with_context(|| format!("expected_duration must be at least {tolerance:#?} expected_duration:{expected_duration:#?}"))?;

    ensure!(
        &minimum_duration <= total_duration,
        "insufficient audio segments: expected: {minimum_duration:#?} but got {total_duration:#?}"
    );

    Ok(())
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn verify_enough_duration_when_insufficient() -> anyhow::Result<()> {
        let audio_segments_total_duration = Duration::from_secs(200);
        let expected_duration = Duration::from_secs(300);

        // 録音時間が足りないのでエラーになること
        assert!(
            verify_enough_duration(&audio_segments_total_duration, &expected_duration).is_err()
        );
        Ok(())
    }

    #[test]
    fn verify_enough_duration_when_enough() -> anyhow::Result<()> {
        let audio_segments_total_duration = Duration::from_secs(7165);
        let expected_duration = Duration::from_secs(7200);

        // 録音時間が足りている
        verify_enough_duration(&audio_segments_total_duration, &expected_duration)?;
        Ok(())
    }
}
