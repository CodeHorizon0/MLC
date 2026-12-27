//! Worker stdout is untrusted. Only bounded output and scoped source lookups are accepted.
use crate::{KernelError as E, KernelResult as Result, Language, graph::Sources};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Read, Write};

#[derive(Deserialize, Serialize)]
pub(crate) struct Header {
    pub language: Language,
    pub entry: String,
    pub memory: usize,
    pub filter: Vec<(u16, u8, u8, u32)>,
}
pub(crate) fn send(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let len = u32::try_from(body.len()).map_err(io::Error::other)?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(body)
}
fn size(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}
fn read_data(r: &mut impl Read, n: usize) -> io::Result<Vec<u8>> {
    let mut b = vec![0; n];
    r.read_exact(&mut b)?;
    Ok(b)
}
pub(crate) fn receive(r: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let n = size(r)?;
    match n {
        u32::MAX => Ok(None),
        0..=67108864 => read_data(r, n as usize).map(Some),
        _ => Err(io::Error::other("oversize message")),
    }
}
pub(crate) fn exchange(
    mut input: impl Write,
    output: impl Read,
    header: Header,
    sources: &mut Sources,
    max: usize,
) -> Result<Vec<u8>> {
    if header.language == Language::Python {
        input.write_all(include_bytes!("python.py"))?;
    }
    send(
        &mut input,
        &serde_json::to_vec(&header).map_err(|_| E::Protocol)?,
    )?;
    send(&mut input, sources.entry_code().as_bytes())?;
    input.flush()?;
    let mut r = BufReader::new(output);
    let mut log = Vec::new();
    let mut traffic = 128usize << 20;
    while !r.fill_buf()?.is_empty() {
        let mut op = [0];
        r.read_exact(&mut op)?;
        let n = size(&mut r)? as usize;
        match op[0] {
            b'O' => {
                if n == 0 {
                    return Err(E::Protocol);
                }
                if n > max - log.len() {
                    return Err(E::Limit("stdout"));
                }
                let offset = log.len();
                log.resize(offset + n, 0);
                r.read_exact(&mut log[offset..])?;
            }
            b'M' if (1..=1024).contains(&n) => {
                let name = String::from_utf8(read_data(&mut r, n)?).map_err(|_| E::Protocol)?;
                if let Some(code) = sources.get(&name)? {
                    traffic = traffic
                        .checked_sub(code.len())
                        .ok_or(E::Limit("module transfer"))?;
                    send(&mut input, code.as_bytes())?;
                } else {
                    input.write_all(&u32::MAX.to_le_bytes())?;
                }
                input.flush()?;
            }
            _ => return Err(E::Protocol),
        }
    }
    Ok(log)
}
fn message(op: u8, data: &str) -> io::Result<()> {
    let mut w = io::stdout().lock();
    w.write_all(&[op])?;
    send(&mut w, data.as_bytes())?;
    w.flush()
}
pub(crate) fn module(name: &str) -> io::Result<Option<String>> {
    message(b'M', name)?;
    receive(&mut io::stdin().lock())?
        .map(|v| String::from_utf8(v).map_err(io::Error::other))
        .transpose()
}
pub(crate) fn print(text: &str) -> io::Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    message(b'O', text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KernelConfig, RunRequest};
    #[test]
    fn validates_frames_before_allocating() {
        let dir = tempfile::tempdir().unwrap();
        let root =
            cap_std::fs::Dir::open_ambient_dir(dir.path(), cap_std::ambient_authority()).unwrap();
        for bytes in [
            &b"O\xff\xff\xff\xff"[..],
            b"M\xff\xff\xff\xff",
            b"X\x01\0\0\0x",
            b"M\x07\0\0\0../x.js",
            b"O\x08\0\0\0short",
        ] {
            let cfg = KernelConfig {
                allow_inline_modules: true,
                ..Default::default()
            };
            let mut sources =
                Sources::new(&root, &cfg, RunRequest::code(Language::Js, "")).unwrap();
            let header = Header {
                language: Language::Js,
                entry: "inline.js".into(),
                memory: 64 << 20,
                filter: vec![],
            };
            assert!(exchange(io::sink(), bytes, header, &mut sources, 1024).is_err());
        }
    }
}
