use std::{
    io::{BufWriter, Write},
    num::{NonZeroU32, NonZeroUsize},
    time::Duration,
};

use tracing::error;

use crate::program::Program;

pub mod recorder;
pub mod rule;
pub mod search;

/// 並行処理の同時実行数指定に利用
pub(crate) const RADYKO_CONCURRENCY: NonZeroUsize = const { NonZeroUsize::new(2).unwrap() };
/// radiko外部APIエラー時の最大再試行回数
pub(crate) const RADYKO_MAX_ATTEMPTS: NonZeroU32 = const { NonZeroU32::new(5).unwrap() };
/// radiko外部APIのキャッシュ有効時間
pub(crate) const RADYKO_CACHE_TTL: Duration = Duration::from_mins(30);

fn write_programs_to_stdout(programs: &[Program]) -> anyhow::Result<()> {
    // println!(): programsをforで回しながらprintln!()するとprintln!()のたびにstdioをロックする。
    // writeln!(): 一度stdioをロックして、出力内容をbufferに書き溜めて最後に一度表示する方法が効率が良い。
    // programsは100も行かないので記述量の増加を回収できないと考えるが、学習のためということで良しとする。
    let stdio = std::io::stdout();
    let mut writer = BufWriter::new(stdio.lock());
    if let Err(e) = programs
        .iter()
        .try_for_each(|program| writeln!(writer, "{}", program.info()))
    {
        error!("failed wirte program info to stdout: {:#?}", e);
    };
    writer.flush()?;
    Ok(())
}
