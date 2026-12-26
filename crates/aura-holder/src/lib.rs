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

    #[test]
    fn empty_frame_round_trips_and_oversized_write_rejected() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &[]).unwrap();
        assert_eq!(read_frame(buf.as_slice()).unwrap(), Vec::<u8>::new());

        let too_big = vec![0u8; MAX_FRAME + 1];
        let err = write_frame(&mut buf, &too_big).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn truncated_frame_returns_eof() {
        let err = read_frame(&[0u8, 0, 0, 4, 1, 2][..]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }
}
