use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;

use memchr::memchr;

pub const CHUNK_SIZE: usize = 256 << 10;
const NEWLINE: u8 = b'\n';

pub fn read(path: &Path, offset: u64, mut handler: impl FnMut(&[u8])) -> Option<u64> {
    let mut file = File::open(path).ok()?;
    let size = file.seek(SeekFrom::End(0)).ok()?;
    let start = if offset > size { 0 } else { offset };
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut pending: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; CHUNK_SIZE];
    let mut consumed = start;
    loop {
        let count = match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        pending.extend_from_slice(&chunk[..count]);
        let mut position = 0;
        while let Some(hit) = memchr(NEWLINE, &pending[position..]) {
            let end = position + hit;
            if end > position {
                handler(&pending[position..end]);
            }
            position = end + 1;
        }
        consumed += position as u64;
        pending.drain(..position);
    }
    Some(consumed)
}
