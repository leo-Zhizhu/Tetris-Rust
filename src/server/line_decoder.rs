#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct LineDecoder {
    partial: Vec<u8>,
    discard_line: bool,
}

impl LineDecoder {
    pub fn read(&mut self, bytes: &[u8], lines: &mut Vec<String>) {
        for &byte in bytes {
            if byte == b'\n' {
                lines.push(String::from_utf8(std::mem::take(&mut self.partial)).unwrap());
                self.discard_line = false;
            } else if !self.discard_line {
                if !byte.is_ascii() || self.partial.len() == 256 {
                    self.partial.clear();
                    self.discard_line = true;
                } else {
                    self.partial.push(byte);
                }
            }
        }
    }
}
