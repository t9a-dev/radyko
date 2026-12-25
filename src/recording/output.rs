use anyhow::Context;
use tracing::info;

/// 録音出力ディレクトリに書き込み可能かをチェック
pub fn ensure_writable_output_dir(output_dir: &str) -> anyhow::Result<()> {
    std::fs::create_dir_all(output_dir)
        .with_context(|| format!("failed create directory: {output_dir:#?}"))?;
    tempfile::tempfile_in(output_dir)
        .with_context(|| format!("output_dir is not writable : {output_dir:#?}"))?;

    info!("output_dir is writable");
    Ok(())
}
