//! Gets a file's contents into memory in whichever way is cheaper.

use std::{fs::File, io, io::Read, ops::Deref, path::Path};

use memmap2::Mmap;

/// Files at least this large are mapped rather than read.
///
/// Measured on an M1 Pro (`bench/bench.py sizes`): up to 1 MiB, mapping is as
/// fast as reading or up to 6% slower. At 4 MiB it is 28% faster, and at 16 MiB
/// 43% faster.
const MAP_FROM: u64 = 4 << 20;

#[derive(Debug)]
pub enum Contents<'b> {
    Read(&'b [u8]),
    Mapped(Mmap),
}

impl Contents<'_> {
    /// Opens `path`, reusing the memory of `buffer` if the file has to be read.
    pub fn of<'b>(path: &Path, buffer: &'b mut Vec<u8>) -> io::Result<Contents<'b>> {
        let mut file = File::open(path)?;
        let metadata = file.metadata()?;
        if metadata.is_file() && metadata.len() >= MAP_FROM {
            // SAFETY: the map is only ever read. If another process truncates
            // the file meanwhile, touching the missing part kills siftr with
            // SIGBUS. Nothing is written, so that costs a search and no data.
            if let Ok(map) = unsafe { Mmap::map(&file) } {
                return Ok(Contents::Mapped(map));
            }
        }
        buffer.clear();
        file.read_to_end(buffer)?;
        Ok(Contents::Read(buffer))
    }
}

impl Deref for Contents<'_> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Contents::Read(bytes) => bytes,
            Contents::Mapped(map) => map,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_of(len: usize) -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), vec![b'x'; len]).unwrap();
        file
    }

    #[test]
    fn large_files_are_mapped() {
        let file = file_of(MAP_FROM as usize);
        let mut buffer = vec![];
        let contents = Contents::of(file.path(), &mut buffer).unwrap();
        assert!(matches!(contents, Contents::Mapped(_)));
        assert_eq!(contents.len() as u64, MAP_FROM);
        assert!(contents.iter().all(|&b| b == b'x'));
    }

    #[test]
    fn small_files_are_read_and_leave_nothing_behind() {
        let mut buffer = b"left over from the last file".to_vec();
        let contents = Contents::of(file_of(3).path(), &mut buffer).unwrap();
        assert!(matches!(contents, Contents::Read(b"xxx")));
        assert!(
            Contents::of(file_of(0).path(), &mut buffer)
                .unwrap()
                .is_empty()
        );
    }
}
