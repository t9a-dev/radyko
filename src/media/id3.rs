use anyhow::bail;
use bytes::{Buf, Bytes};
use log::warn;

/// HLSで配信されるPacked AudioのID3ヘッダーをスキップして音声データを取り出す
/// ID3: https://id3.org/id3v2.4.0-structure
pub fn skip_id3_tag_bytes(mut audio_segment: Bytes) -> anyhow::Result<Bytes> {
    let header_size = 10;
    let footer_size = 10;

    if audio_segment.len() < header_size {
        bail!("too short for ID3 header");
    }
    if &audio_segment[0..3] != b"ID3" {
        warn!("ID3 header not found");
        return Ok(audio_segment);
    }

    let _version_bytes = 3..5;
    let flags = &audio_segment[5];
    let size = (audio_segment[6] as u32) << 21
        | (audio_segment[7] as u32) << 14
        | (audio_segment[8] as u32) << 7
        | (audio_segment[9] as u32);
    let mut total_size = header_size + size as usize;
    // footerは固定で10バイト
    let has_footer = (flags & 0x10) != 0;
    if has_footer {
        total_size += footer_size;
    }

    audio_segment.advance(total_size);
    Ok(audio_segment)
}

#[cfg(test)]
mod tests {
    use bytes::{BufMut, BytesMut};

    use super::*;

    fn packed_audio(id3: &[u8], audio: &[u8]) -> Bytes {
        let mut buf = BytesMut::new();
        buf.put_slice(id3);
        buf.put_slice(audio);
        buf.freeze()
    }

    #[test]
    fn skip_id3_tag_bytes_strips_header_and_footer() {
        // ID3v2ヘッダー: "ID3" + version(2) + flags(1) + syncsafe size(4) = 10バイト
        let mut id3 = Vec::new();
        id3.extend_from_slice(b"ID3");
        id3.extend_from_slice(&[3, 0]); //version
        id3.push(0x10); //flags
        id3.extend_from_slice(&[0, 0, 0, 4]); // syncsafe size = 4
        id3.extend_from_slice(&[0u8; 4]); // タグ本体
        id3.extend_from_slice(&[0u8; 10]); // footer （固定10バイト）

        let audio: &[u8] = b"audio-bytes";
        let out = skip_id3_tag_bytes(packed_audio(&id3, audio)).unwrap();

        assert_eq!(&out[..], audio);
    }

    #[test]
    fn skip_id3_tag_bytes_returns_as_is_when_no_header() {
        let no_header: &[u8] = b"\xff\xf1audio-bytes";
        let out = skip_id3_tag_bytes(Bytes::from_static(no_header)).unwrap();

        assert_eq!(&out[..], no_header);
    }

    #[test]
    fn skip_id3_tag_bytes_errors_when_to_short() {
        assert!(skip_id3_tag_bytes(Bytes::from_static(b"ID3")).is_err());
    }
}
