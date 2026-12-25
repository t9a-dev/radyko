#[derive(Debug)]
pub struct ByteSize(u64);

impl ByteSize {
    pub fn from_bytes(bytes: u64) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(self) -> u64 {
        self.0
    }
}
