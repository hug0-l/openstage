//! Shared-memory queue companion protocol model.
//!
//! Packet framing: `[u32 magic][u16 type][u16 length][payload][u32 crc32]`.
//! Queue control RPC methods are `<token>::start_queue` (returns a
//! `memoryBase` handle and the base name `<base>.net.telestream.pm`) and
//! `<token>::delete_memory`. Errors mirror the recovered strings:
//! `Unknown packet type`, `SharedMemoryQueueConsumer : Checksum error`,
//! `consumer no longer active`.

pub const QUEUE_RESOURCE_SUFFIX: &str = ".net.telestream.pm";
pub const PACKET_MAGIC: u32 = 0x5051_4D31; // "PQM1"
pub const PACKET_TYPE_DATA: u16 = 1;
pub const PACKET_TYPE_CONTROL: u16 = 2;

pub fn start_queue_command(token: &str) -> String {
    format!("{token}::start_queue")
}
pub fn delete_memory_command(token: &str) -> String {
    format!("{token}::delete_memory")
}
pub fn queue_resource_name(base: &str) -> String {
    format!("{base}{QUEUE_RESOURCE_SUFFIX}")
}

/// CRC-32 (IEEE) used for packet checksums.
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
pub struct Packet {
    pub packet_type: u16,
    pub payload: Vec<u8>,
}

impl Packet {
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        if !matches!(self.packet_type, PACKET_TYPE_DATA | PACKET_TYPE_CONTROL) {
            return Err("Unknown packet type".into());
        }
        if self.payload.len() > u16::MAX as usize {
            return Err("packet payload too large".into());
        }
        let mut out = Vec::with_capacity(12 + self.payload.len());
        out.extend_from_slice(&PACKET_MAGIC.to_le_bytes());
        out.extend_from_slice(&self.packet_type.to_le_bytes());
        out.extend_from_slice(&(self.payload.len() as u16).to_le_bytes());
        out.extend_from_slice(&self.payload);
        let body_len = out.len();
        let crc = crc32(&out[..body_len]);
        out.extend_from_slice(&crc.to_le_bytes());
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Packet, String> {
        if bytes.len() < 12 {
            return Err("packet too short".into());
        }
        let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if magic != PACKET_MAGIC {
            return Err("Unknown packet type".into());
        }
        let packet_type = u16::from_le_bytes([bytes[4], bytes[5]]);
        if !matches!(packet_type, PACKET_TYPE_DATA | PACKET_TYPE_CONTROL) {
            return Err("Unknown packet type".into());
        }
        let len = u16::from_le_bytes([bytes[6], bytes[7]]) as usize;
        if bytes.len() < 12 + len {
            return Err("SharedMemoryQueueConsumer : Checksum error".into());
        }
        let payload = bytes[8..8 + len].to_vec();
        let stored_crc = u32::from_le_bytes([
            bytes[8 + len],
            bytes[8 + len + 1],
            bytes[8 + len + 2],
            bytes[8 + len + 3],
        ]);
        if crc32(&bytes[..8 + len]) != stored_crc {
            return Err("SharedMemoryQueueConsumer : Checksum error".into());
        }
        Ok(Packet { packet_type, payload })
    }
}

/// Simple in-memory ring standing in for the named queue mapping.
#[derive(Debug, Clone)]
pub struct SharedQueue {
    pub name: String,
    pub capacity: usize,
    bytes: Vec<Packet>,
    pub consumer_active: bool,
    pub consumer_checksum_errors: u32,
}

impl SharedQueue {
    pub fn create(base: &str, token: &str, capacity: usize) -> Self {
        Self {
            name: queue_resource_name(base),
            capacity: capacity.max(1),
            bytes: Vec::new(),
            consumer_active: true,
            consumer_checksum_errors: 0,
        }
    }

    pub fn push(&mut self, packet: Packet) -> Result<(), String> {
        let _ = packet.encode()?;
        if self.bytes.len() >= self.capacity {
            return Err("Source has outstanding mapping while sending buffer".into());
        }
        self.bytes.push(packet);
        Ok(())
    }

    pub fn pop(&mut self, raw: &[u8]) -> Result<Option<Packet>, String> {
        if !self.consumer_active {
            return Err("consumer no longer active".into());
        }
        match Packet::decode(raw) {
            Ok(packet) => {
                if let Some(pos) = self.bytes.iter().position(|p| p == &packet) {
                    self.bytes.remove(pos);
                }
                Ok(Some(packet))
            }
            Err(e) => {
                if e.contains("Checksum error") {
                    self.consumer_checksum_errors += 1;
                }
                Err(e)
            }
        }
    }

    pub fn delete_memory(&mut self) {
        self.bytes.clear();
        self.consumer_active = false;
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_resource_name() {
        assert_eq!(start_queue_command("tok"), "tok::start_queue");
        assert_eq!(delete_memory_command("tok"), "tok::delete_memory");
        assert_eq!(queue_resource_name("base"), "base.net.telestream.pm");
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn packet_roundtrip_and_errors() {
        let p = Packet { packet_type: PACKET_TYPE_DATA, payload: b"hello".to_vec() };
        let enc = p.encode().unwrap();
        assert_eq!(Packet::decode(&enc).unwrap(), p);
        let mut corrupt = enc.clone();
        corrupt[8] ^= 0xFF;
        assert_eq!(Packet::decode(&corrupt).unwrap_err(), "SharedMemoryQueueConsumer : Checksum error");
        let bad_type = Packet { packet_type: 9, payload: vec![] };
        assert_eq!(bad_type.encode().unwrap_err(), "Unknown packet type");
    }

    #[test]
    fn queue_push_pop_checksum_and_delete() {
        let mut q = SharedQueue::create("base", "tok", 2);
        let p1 = Packet { packet_type: PACKET_TYPE_DATA, payload: b"one".to_vec() };
        let p2 = Packet { packet_type: PACKET_TYPE_CONTROL, payload: b"two".to_vec() };
        q.push(p1.clone()).unwrap();
        q.push(p2.clone()).unwrap();
        assert!(q.push(p1.clone()).is_err()); // capacity reached
        let raw = p1.encode().unwrap();
        assert_eq!(q.pop(&raw).unwrap(), Some(p1));
        assert_eq!(q.len(), 1);
        let mut bad = raw.clone();
        bad[8] ^= 1;
        assert!(q.pop(&bad).is_err());
        assert_eq!(q.consumer_checksum_errors, 1);
        q.delete_memory();
        assert!(q.is_empty());
        assert_eq!(q.pop(&raw).unwrap_err(), "consumer no longer active");
    }
}
