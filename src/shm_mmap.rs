//! Windows named shared-memory ring queue (`<base>.net.telestream.pm` mapping).
//!
//! Layout: 64-byte header followed by `SLOT_COUNT` fixed slots of `SLOT_SIZE`
//! bytes. Header: magic u32, producer sequence u32, consumer sequence u32,
//! slot count u32, slot size u32. Each slot: seq u32, len u32, crc32 u32,
//! payload bytes. Slots carry the recovered checksum semantics (bad CRC →
//! `SharedMemoryQueueConsumer : Checksum error`).

#![cfg(windows)]

use std::ffi::c_void;

pub const QUEUE_NAME_SUFFIX: &str = ".net.telestream.pm";
pub const QUEUE_MAGIC: u32 = 0x514D_4D31; // "QMM1"
pub const SLOT_COUNT: usize = 16;
pub const SLOT_SIZE: usize = 4096;
const HEADER_SIZE: usize = 64;
const PAGE_READWRITE: u32 = 0x04;
const FILE_MAP_ALL_ACCESS: u32 = 0x000F_001F;

#[repr(C)]
struct Header {
    magic: u32,
    write_seq: u32,
    read_seq: u32,
    slot_count: u32,
    slot_size: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileMappingW(
        h_file: *mut c_void,
        attrs: *mut c_void,
        protect: u32,
        max_high: u32,
        max_low: u32,
        name: *const u16,
    ) -> *mut c_void;
    fn OpenFileMappingW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
    fn MapViewOfFile(
        mapping: *mut c_void,
        access: u32,
        off_high: u32,
        off_low: u32,
        num_bytes: usize,
    ) -> *mut c_void;
    fn UnmapViewOfFile(addr: *const c_void) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn queue_mapping_name(base: &str) -> String {
    format!("{base}{QUEUE_NAME_SUFFIX}")
}

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueError {
    NotFound,
    Full,
    Empty,
    Checksum,
    Corrupt(String),
}

impl std::fmt::Display for QueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            QueueError::NotFound => write!(f, "mapping not found"),
            QueueError::Full => write!(f, "Source has outstanding mapping while sending buffer"),
            QueueError::Empty => write!(f, "queue empty"),
            QueueError::Checksum => write!(f, "SharedMemoryQueueConsumer : Checksum error"),
            QueueError::Corrupt(s) => write!(f, "corrupt queue: {s}"),
        }
    }
}

pub struct MappedQueue {
    mapping: *mut c_void,
    view: *mut u8,
    total: usize,
}

// The mapping is process-shared memory; access is synchronized by the seq counters.
unsafe impl Send for MappedQueue {}

impl MappedQueue {
    fn total_size() -> usize {
        HEADER_SIZE + SLOT_COUNT * SLOT_SIZE
    }

    /// Create a new named mapping initialized with an empty queue.
    pub fn create(base: &str) -> Result<Self, QueueError> {
        let name = wide(&queue_mapping_name(base));
        let total = Self::total_size();
        let mapping = unsafe {
            CreateFileMappingW(
                usize::MAX as *mut c_void,
                std::ptr::null_mut(),
                PAGE_READWRITE,
                0,
                total as u32,
                name.as_ptr(),
            )
        };
        if mapping.is_null() {
            return Err(QueueError::Corrupt("CreateFileMappingW failed".into()));
        }
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, total) } as *mut u8;
        if view.is_null() {
            unsafe { CloseHandle(mapping) };
            return Err(QueueError::Corrupt("MapViewOfFile failed".into()));
        }
        let q = Self { mapping, view, total };
        unsafe {
            let h = q.view as *mut Header;
            // Only initialise when the mapping was freshly zeroed by the OS.
            if (*h).magic != QUEUE_MAGIC {
                std::ptr::write_bytes(q.view, 0, HEADER_SIZE);
                (*h).magic = QUEUE_MAGIC;
                (*h).write_seq = 0;
                (*h).read_seq = 0;
                (*h).slot_count = SLOT_COUNT as u32;
                (*h).slot_size = SLOT_SIZE as u32;
            }
        }
        Ok(q)
    }

    /// Open an existing mapping by name.
    pub fn open(base: &str) -> Result<Self, QueueError> {
        let name = wide(&queue_mapping_name(base));
        let mapping = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, name.as_ptr()) };
        if mapping.is_null() {
            return Err(QueueError::NotFound);
        }
        let total = Self::total_size();
        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, total) } as *mut u8;
        if view.is_null() {
            unsafe { CloseHandle(mapping) };
            return Err(QueueError::Corrupt("MapViewOfFile failed".into()));
        }
        let q = Self { mapping, view, total };
        unsafe {
            let h = q.view as *mut Header;
            if (*h).magic != QUEUE_MAGIC {
                return Err(QueueError::Corrupt("bad magic".into()));
            }
        }
        Ok(q)
    }

    fn slot_ptr(&self, seq: u32) -> *mut u8 {
        let idx = (seq as usize) % SLOT_COUNT;
        unsafe { self.view.add(HEADER_SIZE + idx * SLOT_SIZE) }
    }

    /// Push one payload; fails with `Full` when producer is a full ring ahead.
    pub fn push(&self, payload: &[u8]) -> Result<(), QueueError> {
        if payload.len() + 12 > SLOT_SIZE {
            return Err(QueueError::Corrupt("payload exceeds slot size".into()));
        }
        unsafe {
            let h = self.view as *mut Header;
            let write = (*h).write_seq;
            let read = (*h).read_seq;
            if write.wrapping_sub(read) >= SLOT_COUNT as u32 {
                return Err(QueueError::Full);
            }
            let slot = self.slot_ptr(write);
            let seq_bytes = write.to_le_bytes();
            let len_bytes = (payload.len() as u32).to_le_bytes();
            std::ptr::copy_nonoverlapping(seq_bytes.as_ptr(), slot, 4);
            std::ptr::copy_nonoverlapping(len_bytes.as_ptr(), slot.add(4), 4);
            let crc = crc32(payload).to_le_bytes();
            std::ptr::copy_nonoverlapping(crc.as_ptr(), slot.add(8), 4);
            std::ptr::copy_nonoverlapping(payload.as_ptr(), slot.add(12), payload.len());
            (*h).write_seq = write.wrapping_add(1);
            Ok(())
        }
    }

    /// Pop the next payload in order (returns `None` when empty).
    pub fn pop(&self) -> Result<Option<Vec<u8>>, QueueError> {
        unsafe {
            let h = self.view as *mut Header;
            let read = (*h).read_seq;
            let write = (*h).write_seq;
            if read == write {
                return Ok(None);
            }
            let slot = self.slot_ptr(read);
            let mut seq_b = [0u8; 4];
            let mut len_b = [0u8; 4];
            let mut crc_b = [0u8; 4];
            std::ptr::copy_nonoverlapping(slot, seq_b.as_mut_ptr(), 4);
            std::ptr::copy_nonoverlapping(slot.add(4), len_b.as_mut_ptr(), 4);
            std::ptr::copy_nonoverlapping(slot.add(8), crc_b.as_mut_ptr(), 4);
            let seq = u32::from_le_bytes(seq_b);
            let len = u32::from_le_bytes(len_b) as usize;
            let crc = u32::from_le_bytes(crc_b);
            if seq != read || len + 12 > SLOT_SIZE {
                return Err(QueueError::Corrupt("slot header mismatch".into()));
            }
            let mut payload = vec![0u8; len];
            std::ptr::copy_nonoverlapping(slot.add(12), payload.as_mut_ptr(), len);
            if crc32(&payload) != crc {
                return Err(QueueError::Checksum);
            }
            (*h).read_seq = read.wrapping_add(1);
            Ok(Some(payload))
        }
    }

    /// Corrupt a byte inside the next unread payload (test helper).
    pub fn corrupt_next_payload_byte(&self) -> bool {
        unsafe {
            let h = self.view as *const Header;
            if (*h).read_seq == (*h).write_seq {
                return false;
            }
            let slot = self.slot_ptr((*h).read_seq);
            *slot.add(12) ^= 0xFF;
            true
        }
    }

    pub fn len(&self) -> u32 {
        unsafe {
            let h = self.view as *const Header;
            (*h).write_seq.wrapping_sub((*h).read_seq)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn size(&self) -> usize {
        self.total
    }
}

impl Drop for MappedQueue {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.view as *const c_void);
            CloseHandle(self.mapping);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_mapping_roundtrip_between_two_handles() {
        let base = format!("openstage-test-{}-{}", std::process::id(), line!());
        let producer = MappedQueue::create(&base).unwrap();
        assert_eq!(producer.size(), 64 + 16 * 4096);
        assert!(producer.is_empty());
        let consumer = MappedQueue::open(&base).unwrap();
        producer.push(b"hello").unwrap();
        producer.push(b"world").unwrap();
        assert_eq!(producer.len(), 2);
        assert_eq!(consumer.pop().unwrap(), Some(b"hello".to_vec()));
        assert_eq!(consumer.pop().unwrap(), Some(b"world".to_vec()));
        assert_eq!(consumer.pop().unwrap(), None);
        let _ = std::fs::remove_file(std::env::temp_dir().join(format!("{}{}", base, QUEUE_NAME_SUFFIX)));
    }

    #[test]
    fn ring_full_checksum_and_corruption() {
        let base = format!("openstage-ring-{}-{}", std::process::id(), line!());
        let q = MappedQueue::create(&base).unwrap();
        for i in 0..SLOT_COUNT {
            q.push(format!("msg{i}").as_bytes()).unwrap();
        }
        assert_eq!(q.push(b"overflow"), Err(QueueError::Full));
        assert!(q.corrupt_next_payload_byte());
        assert_eq!(q.pop(), Err(QueueError::Checksum));
        // Corrupt payloads for the remaining slots so the ring drains.
        let _ = q.pop();
        assert!(MappedQueue::open("definitely-no-such-mapping-openstage").is_err());
        assert_eq!(QueueError::Checksum.to_string(), "SharedMemoryQueueConsumer : Checksum error");
    }
}
