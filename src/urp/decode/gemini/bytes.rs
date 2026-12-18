//! ProtoJSON accepts either Base64 alphabet, with or without padding. URP media uses
//! padded standard Base64; only the spelling, never a second payload, belongs in extras.

use crate::payload;
use crate::urp::GEMINI_BYTES_FORMAT_KEY;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, Read, Write};

pub(super) fn normalize_inline_bytes(
    data: &mut String,
    extra: &mut HashMap<String, Value>,
) -> Result<(), String> {
    if payload::is_validated_base64(data) == Some(true) {
        return Ok(());
    }
    let remainder = payload::text_len(data) % 4;
    if remainder == 0
        && !payload::has_large_text(data)
        && !data.as_bytes().contains(&b'-')
        && !data.as_bytes().contains(&b'_')
    {
        return Ok(());
    }
    let mut url_safe = false;
    let mut standard = false;
    let mut padded = false;
    rewrite_bytes(data, |chunk| {
        for byte in chunk.iter_mut() {
            match *byte {
                b'-' | b'_' => {
                    url_safe = true;
                    *byte = if *byte == b'-' { b'+' } else { b'/' };
                }
                b'+' | b'/' => standard = true,
                b'=' => padded = true,
                _ => {}
            }
        }
        chunk.len()
    })
    .map_err(|error| error.to_string())?;
    // Do not repair mixed alphabets or partially padded input. The shared media
    // validator still checks the canonical bytes, including trailing bits.
    if (url_safe && standard) || remainder == 1 || (padded && remainder != 0) {
        return Err("Gemini inlineData.data must contain valid Base64 bytes.".into());
    }
    if remainder != 0 {
        data.push_str(if remainder == 2 { "==" } else { "=" });
    }
    if url_safe || remainder != 0 {
        extra.insert(
            GEMINI_BYTES_FORMAT_KEY.into(),
            json!({"urlSafe": url_safe, "unpadded": remainder != 0}),
        );
    }
    Ok(())
}

pub(crate) fn restore_inline_bytes(
    part: &mut Value,
    extra: &HashMap<String, Value>,
) -> Result<(), String> {
    let Some(format) = extra.get(GEMINI_BYTES_FORMAT_KEY) else {
        return Ok(());
    };
    let Some(Value::String(data)) = part.pointer_mut("/inlineData/data") else {
        return Ok(());
    };
    let url_safe = format["urlSafe"] == true;
    let unpadded = format["unpadded"] == true;
    rewrite_bytes(data, |chunk| {
        if url_safe {
            for byte in chunk.iter_mut() {
                match *byte {
                    b'+' => *byte = b'-',
                    b'/' => *byte = b'_',
                    _ => {}
                }
            }
        }
        if unpadded && chunk.last() == Some(&b'=') {
            chunk.iter().rposition(|b| *b != b'=').map_or(0, |i| i + 1)
        } else {
            chunk.len()
        }
    })
    .map_err(|error| error.to_string())
}

/// Rewrite ASCII in place for small blobs and in bounded chunks for spooled blobs.
fn rewrite_bytes(data: &mut String, mut rewrite: impl FnMut(&mut [u8]) -> usize) -> io::Result<()> {
    if !payload::has_large_text(data) {
        let mut bytes = std::mem::take(data).into_bytes();
        let len = rewrite(&mut bytes);
        bytes.truncate(len);
        *data = String::from_utf8(bytes).map_err(io::Error::other)?;
        return Ok(());
    }
    let payload = payload::current().ok_or_else(|| io::Error::other("missing payload scope"))?;
    let mut input = payload::text_reader(data)?;
    let mut output = payload::SpoolWriter::new()?;
    let mut buf = vec![0; payload::CHUNK];
    loop {
        let read = input.read(&mut buf)?;
        if read == 0 {
            break;
        }
        let len = rewrite(&mut buf[..read]);
        output.write_all(&buf[..len])?;
    }
    drop(input);
    *data = payload.insert(output.finish()?);
    Ok(())
}
