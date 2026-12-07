use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
const LEN: usize = 10;

static LAST: AtomicU64 = AtomicU64::new(0);

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

/// Returns a short, unique, time-sortable message ID: 42 bits of milliseconds
/// plus an 8-bit sequence, base32 encoded into 10 characters.
pub fn next(now_ms: u64) -> String {
    let candidate = now_ms << 8;
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        let value = candidate.max(last + 1);
        match LAST.compare_exchange(last, value, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return encode(value),
            Err(actual) => last = actual,
        }
    }
}

/// Makes sure IDs generated later sort after an ID loaded from disk.
pub fn observe(id: &str) {
    if let Some(value) = decode(id) {
        LAST.fetch_max(value, Ordering::Relaxed);
    }
}

fn encode(value: u64) -> String {
    (0..LEN)
        .rev()
        .map(|i| ALPHABET[((value >> (i * 5)) & 31) as usize] as char)
        .collect()
}

fn decode(id: &str) -> Option<u64> {
    if id.len() != LEN {
        return None;
    }
    id.bytes().try_fold(0u64, |acc, c| {
        let v = ALPHABET.iter().position(|&a| a == c)?;
        Some((acc << 5) | v as u64)
    })
}

pub fn is_valid(id: &str) -> bool {
    decode(id).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_sorted() {
        let now = 1_800_000_000_000;
        let ids: Vec<String> = (0..600).map(|_| next(now)).collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
        assert!(ids.iter().all(|id| id.len() == LEN && is_valid(id)));
        assert_eq!(decode(&encode(12345)), Some(12345));
    }
}
