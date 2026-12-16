//! ip2region XDB v3, vector index, 32-bit pointers. The header's last
//! segment pointer is inclusive, whereas a vector bucket ends *after* it.
use super::Location;
use std::{net::IpAddr, path::Path};

const HEADER: usize = 256;
const DATA: usize = HEADER + 65536 * 8;

pub(super) struct Xdb {
    bytes: Vec<u8>,
    family: u16,
}

// Only used on fixed-width header, bucket and segment slices checked below.
fn pointer(bytes: &[u8]) -> usize {
    u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize
}

fn word(bytes: &[u8]) -> u16 {
    u16::from_le_bytes(bytes[..2].try_into().unwrap())
}

impl Xdb {
    pub(super) fn open(path: &Path, family: u16) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(bytes, family).map_err(|reason| format!("{}: {reason}", path.display()))
    }

    fn parse(bytes: Vec<u8>, family: u16) -> Result<Self, &'static str> {
        if bytes.len() < DATA
            || word(&bytes) != 3
            || word(&bytes[2..]) != 1
            || word(&bytes[16..]) != family
            || word(&bytes[18..]) != 4
        {
            return Err("expected an ip2region v3 XDB with matching address family");
        }
        let width = if family == 4 { 14 } else { 38 };
        let first = pointer(&bytes[8..]);
        let last = pointer(&bytes[12..]);
        if first < DATA
            || last < first
            || last.checked_add(width) != Some(bytes.len())
            || !(last - first).is_multiple_of(width)
        {
            return Err("invalid XDB segment bounds");
        }
        for bucket in bytes[HEADER..DATA].chunks_exact(8) {
            let (lo, hi) = (pointer(bucket), pointer(&bucket[4..]));
            if (lo, hi) == (0, 0) {
                continue;
            }
            if lo < first
                || hi <= lo
                || hi > bytes.len()
                || !(lo - first).is_multiple_of(width)
                || !(hi - lo).is_multiple_of(width)
            {
                return Err("invalid XDB vector pointer");
            }
        }
        for segment in bytes[first..].chunks_exact(width) {
            let ptr = pointer(&segment[width - 4..]);
            let len = usize::from(word(&segment[width - 6..]));
            if ptr < DATA || ptr > first || len > first - ptr {
                return Err("invalid XDB record pointer");
            }
        }
        Ok(Self { bytes, family })
    }

    pub(super) fn lookup(&self, ip: IpAddr) -> Option<Location> {
        let (addr, prefix, size) = match ip {
            IpAddr::V4(ip) if self.family == 4 => (u128::from(ip.to_bits()), ip.to_bits() >> 16, 4),
            IpAddr::V6(ip) if self.family == 6 => (ip.to_bits(), u32::from(ip.segments()[0]), 16),
            _ => return None,
        };
        let address = |data: &[u8]| {
            if size == 4 {
                u128::from(u32::from_le_bytes(data[..4].try_into().unwrap()))
            } else {
                u128::from_be_bytes(data[..16].try_into().unwrap())
            }
        };
        let bucket = &self.bytes[HEADER + prefix as usize * 8..];
        let width = 2 * size + 6;
        let (mut lo, mut hi) = (pointer(bucket), pointer(&bucket[4..]));
        while lo < hi {
            let mid = lo + ((hi - lo) / width / 2) * width;
            let segment = &self.bytes[mid..mid + width];
            if addr < address(segment) {
                hi = mid;
            } else if addr > address(&segment[size..]) {
                lo = mid + width;
            } else {
                let len = usize::from(word(&segment[2 * size..]));
                let start = pointer(&segment[2 * size + 2..]);
                let text = std::str::from_utf8(&self.bytes[start..start + len]).ok()?;
                return record(text);
            }
        }
        None
    }
}

fn record(text: &str) -> Option<Location> {
    // This snapshot stores country | province | city | ISP | ISO alpha-2.
    let mut fields = text.split('|').map(str::trim);
    let value = |s: &str| (!matches!(s, "" | "0")).then(|| s.to_owned());
    let location = Location {
        country: value(fields.next()?),
        region: value(fields.next()?),
        city: value(fields.next()?),
        isp: value(fields.next()?),
    };
    fields.next()?;
    (fields.next().is_none() && !text.contains('\0') && location != Location::default())
        .then_some(location)
}

#[cfg(test)]
mod tests {
    use super::*;

    // One populated /16 bucket. Two ranges exercise both inclusive segment
    // ends as well as the exclusive vector pointer after the last segment.
    fn sample(v6: bool) -> Vec<u8> {
        let mut bytes = vec![0u8; 256 + 65536 * 8];
        let (family, width, prefix) = if v6 { (6, 38, 0x2400) } else { (4, 14, 0x0808) };
        bytes[0] = 3;
        bytes[2] = 1;
        bytes[16] = family;
        bytes[18] = 4;
        let mut records = vec![];
        for text in ["中国|浙江省|杭州市|阿里|CN", "United States|0||0|US"] {
            records.push((bytes.len() as u32, text.len() as u16));
            bytes.extend_from_slice(text.as_bytes());
        }
        let start = bytes.len() as u32;
        let vector = 256 + prefix * 8;
        bytes[8..12].copy_from_slice(&start.to_le_bytes());
        bytes[12..16].copy_from_slice(&(start + width).to_le_bytes());
        bytes[vector..vector + 4].copy_from_slice(&start.to_le_bytes());
        bytes[vector + 4..vector + 8].copy_from_slice(&(start + 2 * width).to_le_bytes());
        for (idx, (offset, len)) in records.into_iter().enumerate() {
            if v6 {
                let first = (0x2400u128 << 112) + (idx as u128 * 256);
                bytes.extend(first.to_be_bytes());
                bytes.extend((first + 255).to_be_bytes());
            } else {
                let first = 0x08080000u32 + idx as u32 * 256;
                bytes.extend(first.to_le_bytes());
                bytes.extend((first + 255).to_le_bytes());
            }
            bytes.extend(len.to_le_bytes());
            bytes.extend(offset.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn family_endianness_and_boundaries() {
        for (family, first, last, next, end, miss) in [
            (4, "8.8.0.0", "8.8.0.255", "8.8.1.0", "8.8.1.255", "8.8.2.0"),
            (
                6,
                "2400::",
                "2400::ff",
                "2400::100",
                "2400::1ff",
                "2400::200",
            ),
        ] {
            let db = Xdb::parse(sample(family == 6), family).unwrap();
            for ip in [first, last] {
                let row = db.lookup(ip.parse().unwrap()).unwrap();
                assert_eq!(row.public().as_deref(), Some("中国 · 浙江省"));
                assert_eq!(row.isp.as_deref(), Some("阿里"));
                assert_eq!(row.city.as_deref(), Some("杭州市"));
            }
            for ip in [next, end] {
                let row = db.lookup(ip.parse().unwrap()).unwrap();
                assert_eq!(row.public().as_deref(), Some("United States"));
                assert_eq!((row.city, row.region, row.isp), (None, None, None));
            }
            assert!(db.lookup(miss.parse().unwrap()).is_none());
            assert!(db.lookup("1.1.1.1".parse().unwrap()).is_none());
        }
    }

    #[test]
    fn rejects_corrupt_or_mismatched_snapshots() {
        assert!(Xdb::parse(sample(false), 6).is_err());
        assert!(Xdb::parse(vec![0; 20], 4).is_err());
        let good = sample(false);
        for i in [0, 2, 8, 12, 18, 256 + 0x0808 * 8, good.len() - 1] {
            let mut data = good.clone();
            data[i] ^= 0xff;
            assert!(Xdb::parse(data, 4).is_err(), "byte {i}");
        }
    }
}
