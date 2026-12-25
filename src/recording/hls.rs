/*
  MEMO:
  radikoのストリーミング配信はHLS(HTTP Live Streaming)で行われている
  https://www.rfc-editor.org/rfc/rfc8216
  #EXT-X-MEDIA-SEQUENCE:24484340 <- ここがインデックスのベース
  medialistにはセグメントのURLが3つ並んでいる。
  先頭をインデックス0として、ベースインデックスとプラスして管理する
  last_processed_sequence として #EXT-X-MEDIA-SEQUENCE + indexを保持しておく
  last_processed_sequence より大きい場合に処理対象とすることで、一度処理したセグメントをスキップできる

  HLS(HTTP Live Streaming) Packed Audioについて
  radikoのHLSでは5秒の.aac音声ファイルがセグメントとして配信されている
  この音声ファイルを結合することで録音が可能になる
  しかし、そのままセグメントファイルを結合して再生するとノイズが発生する
  セグメントが純粋な音声データだけでなく、メタデータを含むため
  メタデータを取り除いて、音声ファイルのみを結合する必要がある

  $ xxd -g 1 20260410_075630_xv6d3.aac | head
  - 16進数で表示されている
    - 1Byte = 8bit で　4bit 4bit の並び
      - 0x49のとき　0100 1001
        - 0xが16進数であることを表している
  - 0x49 0x44 0x33 : "ID3" ASCII TableのHEX(16進数)列が対応している
    - https://www.ascii-code.com/
  - 仕様書からID3 tag 全体のサイズがわかるので、この部分のデータをスキップすると音声データが始まる
    - https://id3.org/id3v2.4.0-structure

  // 00000040:は音声データなので$で置換している
  00000000: 49 44 33 04 00 00 00 00 00 3f 50 52 49 56 00 00  ID3......?PRIV..
  00000010: 00 35 00 00 63 6f 6d 2e 61 70 70 6c 65 2e 73 74  .5..com.apple.st
  00000020: 72 65 61 6d 69 6e 67 2e 74 72 61 6e 73 70 6f 72  reaming.transpor
  00000030: 74 53 74 72 65 61 6d 54 69 6d 65 73 74 61 6d 70  tStreamTimestamp
  00000040: 00 00 00 00 01 b7 0f cd 00 ff f9 $$ $$ $$ $$ $$  ...........X....
  00000050: $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$  !..$...$..$.....
  00000060: $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$  ..$.....;.$"....
  00000070: $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$  ..\..~^^.....$..
  00000080: $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$  $}$..$$$$$..]..$
  00000090: $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$ $$  .>$.$....!....[.

*/

use std::{num::NonZeroU32, time::Duration};

use anyhow::Context;
use bytes::Bytes;
use futures::{StreamExt, stream::BoxStream};
use hls_m3u8::{MediaPlaylist, MediaSegment};
use tokio::{
    sync::mpsc::{self, Receiver, Sender},
    time::Instant,
};
use tracing::{Instrument, error, trace};

use crate::media::{
    audio_segments::{AudioSegment, AudioSegments},
    id3,
    verify::verify_enough_duration,
};

#[derive(Debug, Clone)]
pub struct StreamHandler {
    http_client: reqwest::Client,
}

impl Default for StreamHandler {
    fn default() -> Self {
        StreamHandler::new(reqwest::Client::new())
    }
}

impl StreamHandler {
    const MAX_ATTEMPTS: NonZeroU32 = const { NonZeroU32::new(3).unwrap() };
    pub fn new(http_client: reqwest::Client) -> Self {
        Self { http_client }
    }
    pub async fn start_recording(
        &self,
        media_playlist_url: String,
        recording_duration: &Duration,
    ) -> anyhow::Result<AudioSegments> {
        let mut audio_segments_receiver = self.start_read(media_playlist_url).await?;
        let end_recording = Instant::now() + *recording_duration;

        let mut audio_segments = AudioSegments::new();
        while let Some(audio_segment) = audio_segments_receiver.recv().await {
            if end_recording <= Instant::now() {
                break;
            }

            audio_segments.push_segment(audio_segment?);
        }

        verify_enough_duration(&audio_segments.total_duration(), recording_duration)?;
        Ok(audio_segments)
    }

    pub async fn download_timefree_program(
        &self,
        stream_media_playlist_urls: BoxStream<'static, anyhow::Result<String>>,
        program_duration: &Duration,
    ) -> anyhow::Result<AudioSegments> {
        let mut segment_stream = stream_media_playlist_urls
            .then(|url_result| async move {
                let media_playlist_url = url_result?;
                self.collect_audio_segments(&media_playlist_url).await
            })
            .boxed();

        let mut audio_segments = AudioSegments::new();
        while let Some(result) = segment_stream.next().await {
            for segment in result? {
                audio_segments.push_segment(segment);
            }
        }
        verify_enough_duration(&audio_segments.total_duration(), program_duration)?;

        Ok(audio_segments)
    }

    async fn collect_audio_segments(
        &self,
        media_playlist_url: &str,
    ) -> anyhow::Result<Vec<AudioSegment>> {
        let mut audio_segments = Vec::new();
        let media_playlist = self.fetch_media_playlist(media_playlist_url).await?;
        let media_sequence = media_playlist.media_sequence;
        let segments = media_playlist.segments;
        for (segment_sequence, segment) in segments {
            let segment_url = segment.uri();
            let processing_sequence = media_sequence + segment_sequence;
            let audio_bytes = self
                .download_segment_with_retry(segment_url, Self::MAX_ATTEMPTS)
                .await?;
            audio_segments.push(AudioSegment::new(
                processing_sequence,
                audio_bytes,
                segment.duration.duration(),
            ));
        }

        Ok(audio_segments)
    }

    async fn start_read(
        &self,
        media_playlist_url: String,
    ) -> anyhow::Result<Receiver<anyhow::Result<AudioSegment>>> {
        trace!("start read");
        // radikoのHLSで返されるセグメント数が常に3なので適当に2倍を見ておいてbufferを6にした
        let (tx, rx) = mpsc::channel::<anyhow::Result<AudioSegment>>(6);
        let this = self.clone();
        tokio::spawn(
            async move {
                // エラーをチャネル経由で伝搬する
                // handle_hls_stream自体は無限ループなので正常系で値を返さないのでエラーのみ処理
                if let Err(e) = this
                    .handle_hls_stream(&media_playlist_url, tx.clone())
                    .await
                {
                    error!("handle hls stream error: {:#?}", e);
                    let _ = tx.send(Err(e)).await;
                }
            }
            .in_current_span(),
        );

        Ok(rx)
    }

    async fn handle_hls_stream(
        &self,
        media_playlist_url: &str,
        tx: Sender<anyhow::Result<AudioSegment>>,
    ) -> anyhow::Result<()> {
        trace!("start handle hls stream");
        let mut last_processed_sequence: Option<usize> = None;

        // Recieverが破棄されたら（録音終了時）無限ループを抜ける
        'stream: loop {
            let media_playlist = self.fetch_media_playlist(media_playlist_url).await?;
            let target_duration = media_playlist.target_duration;

            // 利用側でリトライ処理ができるようにエラーを伝搬させたい
            // しかし、無限ループでは関数の戻り値でエラーを伝搬できないのでチャネル経由でエラーも伝搬させる
            match self
                .handle_hls_stream_step(&media_playlist, last_processed_sequence)
                .await
            {
                Ok(audio_segments) => {
                    for audio_segment in audio_segments {
                        let processed_sequence = audio_segment.sequence();
                        if tx.send(Ok(audio_segment)).await.is_err() {
                            // send自体がErrのときはReceiverに到達していない
                            break 'stream;
                        };
                        // 最後に処理したシーケンス番号を更新する
                        last_processed_sequence = Some(processed_sequence);
                        tracing::trace!(
                            "delivered audio_segment sequence: {processed_sequence:#?}"
                        );
                    }
                }
                Err(e) => {
                    error!("handle hls stream step: {:#?}", e);
                    if tx.send(Err(e)).await.is_err() {
                        // send自体がErrのときはReceiverに到達していない
                        break 'stream;
                    };
                }
            }

            tokio::time::sleep(target_duration).await;
        }

        Ok(())
    }

    fn select_unprocessed_segments<'a, 'b, I>(
        media_sequence: usize,
        last_processed_sequence: Option<usize>,
        segments: I,
    ) -> Vec<(usize, &'b MediaSegment<'a>)>
    where
        I: IntoIterator<Item = (usize, &'b MediaSegment<'a>)>,
    {
        segments
            .into_iter()
            .map(|(i, s)| (media_sequence + i, s))
            .filter(|(segment_sequence, _)| {
                last_processed_sequence.is_none_or(|last| last < *segment_sequence)
            })
            .collect()
    }

    async fn handle_hls_stream_step(
        &self,
        media_playlist: &MediaPlaylist<'_>,
        last_processed_sequence: Option<usize>,
    ) -> anyhow::Result<Vec<AudioSegment>> {
        let media_sequence = media_playlist.media_sequence;
        let segments = Self::select_unprocessed_segments(
            media_sequence,
            last_processed_sequence,
            &media_playlist.segments,
        );
        let mut audio_segments = Vec::new();
        for (segment_sequence, segment) in segments {
            let segment_url = segment.uri();
            let audio_bytes = self
                .download_segment_with_retry(segment_url, Self::MAX_ATTEMPTS)
                .await
                .with_context(|| format!("failed download audio segment: {segment_sequence:#?}"))?;
            audio_segments.push(AudioSegment::new(
                segment_sequence,
                audio_bytes,
                segment.duration.duration(),
            ));
        }

        Ok(audio_segments)
    }

    async fn fetch_media_playlist(
        &self,
        media_playlist_url: &str,
    ) -> anyhow::Result<MediaPlaylist<'_>> {
        // media_playlist_urlは再読込すると新しいセグメントの配信URLが返ってくる
        let media_playlist_response = self
            .http_client
            .get(media_playlist_url)
            .send()
            .await
            .context("faild get playlist")?;
        let media_playlist_content = media_playlist_response
            .text()
            .await
            .context("faild get playlist text content")?;
        /*
           MediaPlaylistの#EXT-X-TARGETDURATIONの秒数を超過するsegmentが含まれている時、そのままtry_fromでパースするとバリデーションでエラーになる
           allowable_excess_durationで超過を許容する分の秒数を設定することでバリデーションに引っかからないようにしている
           radikoのHLSでは#EXT-X-TARGETDURATIONが5秒なので、10秒までのsegmentを許容することにしている
           audio segmentをファイルにappendしていくことが目的なので、segmentあたりの秒数がTARGETDURATIONを超過していても関係がない
           hls_m3u8クレートのmedia_playlist.rsのテストコードtoo_large_segment_duration_testで確認できる
        */
        Ok(MediaPlaylist::builder()
            .allowable_excess_duration(Duration::from_secs(5))
            .parse(&media_playlist_content)
            .context("faild parse media playlist")?
            .into_owned())
    }

    async fn download_segment_with_retry(
        &self,
        segment_url: &str,
        max_attempts: NonZeroU32,
    ) -> anyhow::Result<Bytes> {
        let download = async || -> anyhow::Result<bytes::Bytes> {
            let segment_response = self
                .http_client
                .get(segment_url.to_string())
                .send()
                .await
                .context("failed get segment")?;
            let segment_bytes = segment_response
                .bytes()
                .await
                .context("failed get segment from response")?;
            // https://www.rfc-editor.org/rfc/rfc8216#section-3.4
            let packed_audio_segment = segment_bytes;
            id3::skip_id3_tag_bytes(packed_audio_segment).context("failed skip id3 tag bytes")
        };

        let mut attempt = 0u32;
        loop {
            match download().await {
                Ok(bytes) => return Ok(bytes),
                Err(e) => {
                    attempt += 1;
                    if max_attempts.get() <= attempt {
                        return Err(e);
                    }
                    error!("segment download failed (attempt: {attempt}): {e:#?}");
                    tokio::time::sleep(Duration::from_millis(500 * 2u64.pow(attempt - 1))).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {

    use crate::{telemetry::init_telemetry, test_helper::radiko_client};

    use super::*;

    #[tokio::test]
    #[ignore = "radiko apiに依存"]
    async fn output_smoke() -> anyhow::Result<()> {
        init_telemetry("output_smoke_test", Some("trace"));
        let radiko_client = radiko_client().await;
        let now_on_air_programs = radiko_client.now_on_air_programs(None).await?;
        let program = now_on_air_programs.first().unwrap();

        let media_playlist_url = radiko_client
            .media_playlist_url_for_live(program.station_id())
            .await?;
        if let Err(e) = StreamHandler::default()
            .start_recording(media_playlist_url, &Duration::from_secs(6))
            .await
        {
            error!("hls::StreamHandler test error: {:#?}", e);
            return Err(e);
        };

        Ok(())
    }
}
