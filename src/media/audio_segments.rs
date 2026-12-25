use std::{collections::BTreeMap, time::Duration};

use bytes::Bytes;

pub struct AudioSegments {
    segments: BTreeMap<usize, AudioSegment>,
}

impl AudioSegments {
    pub fn new() -> Self {
        Self {
            segments: BTreeMap::new(),
        }
    }

    pub fn push_segment(&mut self, segment: AudioSegment) {
        self.segments.insert(segment.sequence, segment);
    }

    pub fn total_duration(&self) -> Duration {
        self.segments.values().map(|segment| segment.duration).sum()
    }

    pub fn flush<W: std::io::Write>(self, writer: &mut W) -> anyhow::Result<()> {
        for (_sequence, segment) in self.segments {
            writer.write_all(&segment.audio_bytes)?;
        }
        Ok(())
    }
}

impl Default for AudioSegments {
    fn default() -> Self {
        Self::new()
    }
}

pub struct AudioSegment {
    sequence: usize,
    audio_bytes: Bytes,
    duration: Duration,
}

impl AudioSegment {
    pub fn new(sequence: usize, audio_bytes: Bytes, duration: Duration) -> Self {
        Self {
            sequence,
            audio_bytes,
            duration,
        }
    }

    pub fn sequence(&self) -> usize {
        self.sequence
    }
}

#[cfg(test)]
mod audio_segments_test {
    use super::*;
    use std::io::Cursor;

    use bytes::Bytes;

    #[test]
    fn flush_entries_in_ascending_sequence_order() -> anyhow::Result<()> {
        let segment_duration = Duration::from_secs(5);
        let mut audio_segments = AudioSegments::new();
        audio_segments.push_segment(AudioSegment::new(2, Bytes::from("b"), segment_duration));
        audio_segments.push_segment(AudioSegment::new(1, Bytes::from("a"), segment_duration));
        audio_segments.push_segment(AudioSegment::new(3, Bytes::from("c"), segment_duration));

        let mut writer = Cursor::new(Vec::new());
        audio_segments.flush(&mut writer)?;

        assert_eq!(writer.get_ref(), b"abc");
        Ok(())
    }
}
