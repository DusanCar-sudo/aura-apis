use std::io::{self, Read, Write};

pub const CREDIT: usize = 65536;
const MAX_FRAME: usize = 1 << 20;

pub fn read_frame(mut stream: impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "oversize frame"));
    }
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub fn write_frame(mut stream: impl Write, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "oversize frame",
        ));
    }
    stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
    stream.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_frames_are_bounded_and_delimited() {
        let mut serialized = Vec::new();
        write_frame(&mut serialized, &[0, 255]).unwrap();
        write_frame(&mut serialized, b"next").unwrap();
        let mut input = serialized.as_slice();
        assert_eq!(read_frame(&mut input).unwrap(), [0, 255]);
        assert_eq!(read_frame(input).unwrap(), b"next");
        assert!(read_frame(u32::MAX.to_be_bytes().as_slice()).is_err());
    }
}
