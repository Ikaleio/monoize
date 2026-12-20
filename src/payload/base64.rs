use super::{Part, SPOOL_IO_CHUNK, SpoolText, acquire_spool_io_permit, current};
use bytes::{Bytes, BytesMut};
use futures_util::Stream;
use std::collections::VecDeque;
use std::io;

const fn build_b64_table() -> [u8; 256] {
    let mut table = [255u8; 256];
    let mut i = 0u8;
    while i < 26 {
        table[(b'A' + i) as usize] = i;
        table[(b'a' + i) as usize] = i + 26;
        i += 1;
    }
    let mut d = 0u8;
    while d < 10 {
        table[(b'0' + d) as usize] = d + 52;
        d += 1;
    }
    table[b'+' as usize] = 62;
    table[b'/' as usize] = 63;
    table[b'=' as usize] = 64;
    table
}

static B64_TABLE: [u8; 256] = build_b64_table();

/// Incremental RFC 4648 standard Base64 validator matching
/// `base64::engine::general_purpose::STANDARD` (padded, canonical trailing bits,
/// no whitespace). Runs in O(n) while bytes are spooled so post-receive
/// `validate_base64` is O(1) with zero disk re-reads.
#[derive(Clone, Copy)]
pub(super) struct StreamingBase64Validator {
    len: u64,
    pad: u8,
    last_non_pad: u8,
    valid: bool,
}

impl StreamingBase64Validator {
    pub(super) fn new() -> Self {
        Self {
            len: 0,
            pad: 0,
            last_non_pad: 0,
            valid: true,
        }
    }

    #[inline]
    pub(super) fn update(&mut self, bytes: &[u8]) {
        if !self.valid || bytes.is_empty() {
            return;
        }
        let mut rest = bytes;
        if self.pad == 0 {
            let mut offset = 0usize;
            while offset + 8 <= rest.len() {
                let c0 = B64_TABLE[rest[offset] as usize];
                let c1 = B64_TABLE[rest[offset + 1] as usize];
                let c2 = B64_TABLE[rest[offset + 2] as usize];
                let c3 = B64_TABLE[rest[offset + 3] as usize];
                let c4 = B64_TABLE[rest[offset + 4] as usize];
                let c5 = B64_TABLE[rest[offset + 5] as usize];
                let c6 = B64_TABLE[rest[offset + 6] as usize];
                let c7 = B64_TABLE[rest[offset + 7] as usize];
                if ((c0 | c1 | c2 | c3 | c4 | c5 | c6 | c7) & 0xC0) != 0 {
                    break;
                }
                self.last_non_pad = c7;
                offset += 8;
            }
            self.len += offset as u64;
            rest = &rest[offset..];
            if rest.is_empty() {
                return;
            }
        }
        let mut pad = self.pad;
        let mut last = self.last_non_pad;
        for &b in rest {
            let v = B64_TABLE[b as usize];
            if v < 64 {
                if pad != 0 {
                    self.valid = false;
                    return;
                }
                last = v;
            } else if v == 64 {
                pad += 1;
                if pad > 2 {
                    self.valid = false;
                    return;
                }
            } else {
                self.valid = false;
                return;
            }
        }
        self.pad = pad;
        self.last_non_pad = last;
        self.len += rest.len() as u64;
    }

    #[inline]
    pub(super) fn is_valid(&self) -> bool {
        if !self.valid || !self.len.is_multiple_of(4) {
            return false;
        }
        if self.len == 0 {
            return true;
        }
        match self.pad {
            0 => true,
            1 => (self.last_non_pad & 0x03) == 0,
            2 => (self.last_non_pad & 0x0f) == 0,
            _ => false,
        }
    }
}

pub(crate) fn validate_base64_bytes(bytes: &[u8]) -> bool {
    let len = bytes.len();
    if len == 0 {
        return true;
    }
    if !len.is_multiple_of(4) {
        return false;
    }
    let mut pad = 0usize;
    if bytes[len - 1] == b'=' {
        pad = 1;
        if bytes[len - 2] == b'=' {
            pad = 2;
        }
    }
    let body = &bytes[..len - pad];
    let mut bad = 0u8;
    let (chunks, rem) = body.as_chunks::<8>();
    for c in chunks {
        bad |= B64_TABLE[c[0] as usize]
            | B64_TABLE[c[1] as usize]
            | B64_TABLE[c[2] as usize]
            | B64_TABLE[c[3] as usize]
            | B64_TABLE[c[4] as usize]
            | B64_TABLE[c[5] as usize]
            | B64_TABLE[c[6] as usize]
            | B64_TABLE[c[7] as usize];
    }
    for &b in rem {
        bad |= B64_TABLE[b as usize];
    }
    if (bad & 0xC0) != 0 {
        return false;
    }
    match pad {
        0 => true,
        1 => (B64_TABLE[body[body.len() - 1] as usize] & 0x03) == 0,
        2 => (B64_TABLE[body[body.len() - 1] as usize] & 0x0f) == 0,
        _ => false,
    }
}

enum OwnedPart {
    Inline(Bytes),
    Spool { source: SpoolText, offset: u64 },
}

struct Base64StreamState {
    parts: VecDeque<OwnedPart>,
    carry: [u8; 4],
    carry_len: usize,
    done: bool,
}

impl Base64StreamState {
    async fn next_raw_chunk(&mut self) -> io::Result<Option<Bytes>> {
        loop {
            match self.parts.front_mut() {
                None => return Ok(None),
                Some(OwnedPart::Inline(_)) => {
                    let Some(OwnedPart::Inline(bytes)) = self.parts.pop_front() else {
                        unreachable!()
                    };
                    if !bytes.is_empty() {
                        return Ok(Some(bytes));
                    }
                }
                Some(OwnedPart::Spool { source, offset }) => {
                    if *offset >= source.len() {
                        self.parts.pop_front();
                        continue;
                    }
                    let source_ref = source.clone();
                    let source_len = source_ref.len();
                    let read_offset = *offset;
                    let to_read = ((source_len - read_offset) as usize).min(SPOOL_IO_CHUNK);
                    let _permit = acquire_spool_io_permit().await;
                    let chunk = tokio::task::spawn_blocking(move || -> io::Result<Bytes> {
                        let mut buf = vec![0u8; to_read];
                        let n = source_ref.read_at(read_offset, &mut buf)?;
                        buf.truncate(n);
                        Ok(Bytes::from(buf))
                    })
                    .await
                    .map_err(io::Error::other)??;
                    if chunk.is_empty() {
                        self.parts.pop_front();
                        continue;
                    }
                    if let Some(OwnedPart::Spool { offset, .. }) = self.parts.front_mut() {
                        *offset += chunk.len() as u64;
                        if *offset >= source_len {
                            self.parts.pop_front();
                        }
                    }
                    return Ok(Some(chunk));
                }
            }
        }
    }

    fn decode_chunk(&mut self, chunk: &[u8]) -> io::Result<Option<Bytes>> {
        use base64::Engine as _;
        let total = self.carry_len + chunk.len();
        if total < 4 {
            self.carry[self.carry_len..total].copy_from_slice(chunk);
            self.carry_len = total;
            return Ok(None);
        }
        let mut out = BytesMut::with_capacity((total / 4) * 3 + 3);
        let mut slice = chunk;
        if self.carry_len > 0 {
            let need = 4 - self.carry_len;
            self.carry[self.carry_len..4].copy_from_slice(&slice[..need]);
            slice = &slice[need..];
            self.carry_len = 0;
            let mut decoded = [0u8; 3];
            let n = base64::engine::general_purpose::STANDARD
                .decode_slice(self.carry, &mut decoded)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            out.extend_from_slice(&decoded[..n]);
        }
        let rem = slice.len() % 4;
        let main_len = slice.len() - rem;
        if main_len > 0 {
            let start = out.len();
            let max_decoded = (main_len / 4) * 3;
            out.resize(start + max_decoded, 0);
            let n = base64::engine::general_purpose::STANDARD
                .decode_slice(&slice[..main_len], &mut out[start..])
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            out.truncate(start + n);
        }
        if rem > 0 {
            self.carry[..rem].copy_from_slice(&slice[main_len..]);
            self.carry_len = rem;
        }
        Ok((!out.is_empty()).then(|| out.freeze()))
    }

    fn finish_carry(&mut self) -> io::Result<Option<Bytes>> {
        use base64::Engine as _;
        self.done = true;
        if self.carry_len == 0 {
            return Ok(None);
        }
        let mut decoded = [0u8; 3];
        let n = base64::engine::general_purpose::STANDARD
            .decode_slice(&self.carry[..self.carry_len], &mut decoded)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        self.carry_len = 0;
        Ok(Some(Bytes::copy_from_slice(&decoded[..n])))
    }
}

/// Pull-based async Base64 decoder stream over inline and spooled text. Never
/// parks a blocking thread across consumer backpressure.
pub(crate) fn base64_stream(
    text: String,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    let payload = current().expect("large Base64 text belongs to a payload scope");
    let parts: VecDeque<OwnedPart> = payload
        .parts(&text)
        .map(|part| match part {
            Part::Inline(inline) => OwnedPart::Inline(Bytes::copy_from_slice(inline.as_bytes())),
            Part::Spool(source) => OwnedPart::Spool { source, offset: 0 },
        })
        .collect();
    let state = Base64StreamState {
        parts,
        carry: [0; 4],
        carry_len: 0,
        done: false,
    };
    futures_util::stream::try_unfold(state, |mut state| async move {
        if state.done {
            return Ok(None);
        }
        loop {
            match state.next_raw_chunk().await? {
                Some(chunk) => {
                    if let Some(decoded) = state.decode_chunk(&chunk)? {
                        return Ok(Some((decoded, state)));
                    }
                }
                None => return Ok(state.finish_carry()?.map(|bytes| (bytes, state))),
            }
        }
    })
}
