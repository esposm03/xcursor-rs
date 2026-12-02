use std::{
    fmt::{self, Debug, Formatter},
    io::{Cursor, Error, ErrorKind, Read, Result as IoResult, Seek, SeekFrom},
};

const MAX_IMAGE_BYTES: usize = (!0usize) >> 1;
const MAX_PREALLOC_BYTES: usize = 64 * 1024;
const READ_CHUNK_BYTES: usize = 8 * 1024;
const MAX_INITIAL_IMAGES: usize = 64;

#[derive(Debug, Clone, Eq, PartialEq)]
struct Toc {
    toctype: u32,
    subtype: u32,
    pos: u32,
}

/// A struct representing an image.
/// Pixels are in ARGB format, with each byte representing a single channel.
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct Image {
    /// The nominal size of the image.
    pub size: u32,

    /// The actual width of the image. Doesn't need to match `size`.
    pub width: u32,

    /// The actual height of the image. Doesn't need to match `size`.
    pub height: u32,

    /// The X coordinate of the hotspot pixel (the pixel where the tip of the arrow is situated)
    pub xhot: u32,

    /// The Y coordinate of the hotspot pixel (the pixel where the tip of the arrow is situated)
    pub yhot: u32,

    /// The amount of time (in milliseconds) that this image should be shown for, before switching to the next.
    pub delay: u32,

    /// A slice containing the pixels' bytes, in RGBA format (or, in the order of the file).
    pub pixels_rgba: Vec<u8>,

    /// A slice containing the pixels' bytes, in ARGB format.
    pub pixels_argb: Vec<u8>,
}

impl std::fmt::Display for Image {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Image")
            .field("size", &self.size)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("xhot", &self.xhot)
            .field("yhot", &self.yhot)
            .field("delay", &self.delay)
            .field("pixels", &"/* omitted */")
            .finish()
    }
}

fn parse_header(i: &mut impl Read) -> IoResult<(u32, u32)> {
    i.tag(*b"Xcur")?;
    let header = i.u32_le()?;
    let _version = i.u32_le()?;
    let ntoc = i.u32_le()?;

    Ok((header, ntoc))
}

fn parse_toc(i: &mut impl Read) -> IoResult<Toc> {
    let toctype = i.u32_le()?; // Type
    let subtype = i.u32_le()?; // Subtype
    let pos = i.u32_le()?; // Position

    Ok(Toc {
        toctype,
        subtype,
        pos,
    })
}

fn parse_img(i: &mut impl Read) -> IoResult<Image> {
    i.tag([0x24, 0x00, 0x00, 0x00])?; // Header size
    i.tag([0x02, 0x00, 0xfd, 0xff])?; // Type
    let size = i.u32_le()?;
    i.tag([0x01, 0x00, 0x00, 0x00])?; // Image version (1)
    let width = i.u32_le()?;
    let height = i.u32_le()?;
    let xhot = i.u32_le()?;
    let yhot = i.u32_le()?;
    let delay = i.u32_le()?;

    // Check image is well-formed. Taken from https://gitlab.freedesktop.org/xorg/lib/libxcursor/-/blob/09617bcc9a0f1b5072212da5f8fede92ab85d157/src/file.c#L456-463
    if width > 0x7fff || height > 0x7fff {
        return Err(Error::new(ErrorKind::Other, "Image too large"));
    }
    if width == 0 || height == 0 {
        return Err(Error::new(
            ErrorKind::Other,
            "Image with zero width or height",
        ));
    }
    if xhot > width || yhot > height {
        return Err(Error::new(ErrorKind::Other, "Hotspot outside image"));
    }

    let img_length = u64::from(width) * u64::from(height) * 4;
    if img_length > MAX_IMAGE_BYTES as u64 {
        return Err(Error::new(ErrorKind::Other, "Image too large"));
    }
    let pixels_rgba = i.take_bytes(img_length as usize)?;
    let pixels_argb = rgba_to_argb(&pixels_rgba);

    Ok(Image {
        size,
        width,
        height,
        xhot,
        yhot,
        delay,
        pixels_argb,
        pixels_rgba,
    })
}

/// Converts a RGBA slice into an ARGB vec
///
/// Note that, if the input length is not
/// a multiple of 4, the extra elements are ignored.
fn rgba_to_argb(i: &[u8]) -> Vec<u8> {
    let mut res = Vec::with_capacity(i.len());

    for rgba in i.chunks_exact(4) {
        res.push(rgba[3]);
        res.push(rgba[0]);
        res.push(rgba[1]);
        res.push(rgba[2]);
    }

    res
}

/// Parse an XCursor file into its images.
pub fn parse_xcursor(content: &[u8]) -> Option<Vec<Image>> {
    parse_xcursor_stream(&mut Cursor::new(content)).ok()
}

/// Parse an XCursor file into its images.
pub fn parse_xcursor_stream<R: Read + Seek>(input: &mut R) -> IoResult<Vec<Image>> {
    let (header, ntoc) = parse_header(input)?;
    input.seek(SeekFrom::Start(header as u64))?;

    let mut img_indices = Vec::new();
    for _ in 0..ntoc {
        let toc = parse_toc(input)?;

        if toc.toctype == 0xfffd_0002 {
            img_indices.push(toc.pos);
        }
    }

    let mut imgs = Vec::with_capacity(std::cmp::min(img_indices.len(), MAX_INITIAL_IMAGES));
    for index in img_indices {
        input.seek(SeekFrom::Start(index.into()))?;
        imgs.push(parse_img(input)?);
    }

    Ok(imgs)
}

trait StreamExt {
    /// Parse a series of bytes, returning `None` if it doesn't exist.
    fn tag(&mut self, tag: [u8; 4]) -> IoResult<()>;

    /// Take a slice of bytes.
    fn take_bytes(&mut self, len: usize) -> IoResult<Vec<u8>>;

    /// Parse a 32-bit little endian number.
    fn u32_le(&mut self) -> IoResult<u32>;
}

impl<R: Read> StreamExt for R {
    fn tag(&mut self, tag: [u8; 4]) -> IoResult<()> {
        let mut data = [0u8; 4];
        self.read_exact(&mut data)?;
        if data != tag {
            Err(Error::new(ErrorKind::Other, "Tag mismatch"))
        } else {
            Ok(())
        }
    }

    fn take_bytes(&mut self, len: usize) -> IoResult<Vec<u8>> {
        if len <= MAX_PREALLOC_BYTES {
            let mut data = vec![0; len];
            self.read_exact(&mut data)?;
            return Ok(data);
        }

        let mut data = Vec::new();
        let mut buf = [0u8; READ_CHUNK_BYTES];
        let mut remaining = len;

        while remaining > 0 {
            let to_read = std::cmp::min(remaining, buf.len());
            let chunk = &mut buf[..to_read];
            match self.read(chunk) {
                Ok(0) => {
                    return Err(Error::new(
                        ErrorKind::UnexpectedEof,
                        "failed to fill whole buffer",
                    ));
                }
                Ok(n) => {
                    data.extend_from_slice(&chunk[..n]);
                    remaining -= n;
                }
                Err(e) => {
                    if e.kind() != ErrorKind::Interrupted {
                        return Err(e);
                    }
                }
            }
        }

        Ok(data)
    }

    fn u32_le(&mut self) -> IoResult<u32> {
        let mut data = [0u8; 4];
        self.read_exact(&mut data)?;
        Ok(u32::from_le_bytes(data))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        parse_header, parse_toc, parse_xcursor, parse_xcursor_stream, rgba_to_argb, Image,
        StreamExt, Toc, MAX_PREALLOC_BYTES,
    };
    use std::io::{Cursor, Error, ErrorKind, Read, Result as IoResult};

    // A sample (and simple) XCursor file generated with xcursorgen.
    // Contains a single 4x4 image.
    const FILE_CONTENTS: [u8; 128] = [
        0x58, 0x63, 0x75, 0x72, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00,
        0x00, 0x02, 0x00, 0xFD, 0xFF, 0x04, 0x00, 0x00, 0x00, 0x1C, 0x00, 0x00, 0x00, 0x24, 0x00,
        0x00, 0x00, 0x02, 0x00, 0xFD, 0xFF, 0x04, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x04,
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00,
        0x80, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00,
        0x00, 0x80, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x80, 0x00,
        0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x80,
        0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00, 0x80,
    ];

    #[test]
    fn test_parse_header() {
        let mut cursor = Cursor::new(&FILE_CONTENTS[..]);
        assert_eq!(parse_header(&mut cursor).unwrap(), (16, 1));
        assert_eq!(cursor.position(), 16);
    }

    #[test]
    fn test_parse_toc() {
        let toc = Toc {
            toctype: 0xfffd0002,
            subtype: 4,
            pos: 0x1c,
        };
        let mut cursor = Cursor::new(&FILE_CONTENTS[16..]);
        assert_eq!(parse_toc(&mut cursor).unwrap(), toc);
        assert_eq!(cursor.position(), 28 - 16);
    }

    #[test]
    fn test_parse_image() {
        // The image always repeats the same pixels across its 4 x 4 pixels
        let make_pixels = |pixel: [u8; 4]| {
            // This is just "pixels.repeat(4 * 4)", but working in Rust 1.34
            std::iter::repeat(pixel)
                .take(4 * 4)
                .flat_map(|p| p.iter().cloned().collect::<Vec<_>>())
                .collect()
        };
        let expected = Image {
            size: 4,
            width: 4,
            height: 4,
            xhot: 1,
            yhot: 1,
            delay: 1,
            pixels_rgba: make_pixels([0, 0, 0, 128]),
            pixels_argb: make_pixels([128, 0, 0, 0]),
        };
        assert_eq!(Some(vec![expected]), parse_xcursor(&FILE_CONTENTS));
    }

    #[test]
    fn test_one_image_three_times() {
        let data = [
            b'X', b'c', b'u', b'r', // magic
            0x10, 0x00, 0x00, 0x00, // header file offset (16)
            0x00, 0x00, 0x00, 0x00, // version
            0x03, 0x00, 0x00, 0x00, // num TOC entries, 3
            // TOC
            0x02, 0x00, 0xfd, 0xff, // IMAGE_TYPE
            0x04, 0x00, 0x00, 0x00, // size 4
            0x34, 0x00, 0x00, 0x00, // image offset (52)
            0x02, 0x00, 0xfd, 0xff, // IMAGE_TYPE
            0x03, 0x00, 0x00, 0x00, // size 3
            0x34, 0x00, 0x00, 0x00, // image offset (52)
            0x02, 0x00, 0xfd, 0xff, // IMAGE_TYPE
            0x04, 0x00, 0x00, 0x00, // size 4
            0x34, 0x00, 0x00, 0x00, // image offset (52)
            // image
            0x24, 0x00, 0x00, 0x00, // header
            0x02, 0x00, 0xfd, 0xff, // IMAGE_TYPE
            0x04, 0x00, 0x00, 0x00, // size 4
            0x01, 0x00, 0x00, 0x00, // version
            0x01, 0x00, 0x00, 0x00, // width 1
            0x01, 0x00, 0x00, 0x00, // height 1
            0x00, 0x00, 0x00, 0x00, // x_hot 0
            0x00, 0x00, 0x00, 0x00, // y_hot 0
            0x00, 0x00, 0x00, 0x00, // delay 0
            0x12, 0x34, 0x56, 0x78, // pixel
        ];
        let expected = Image {
            size: 4,
            width: 1,
            height: 1,
            xhot: 0,
            yhot: 0,
            delay: 0,
            pixels_rgba: vec![0x12, 0x34, 0x56, 0x78],
            pixels_argb: vec![0x78, 0x12, 0x34, 0x56],
        };
        assert_eq!(
            Some(vec![expected.clone(), expected.clone(), expected.clone()]),
            parse_xcursor(&data)
        );
    }

    #[test]
    fn test_rgba_to_argb() {
        let initial: [u8; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

        assert_eq!(rgba_to_argb(&initial), [3u8, 0, 1, 2, 7, 4, 5, 6])
    }

    #[test]
    fn test_rgba_to_argb_extra_items() {
        let initial: [u8; 9] = [0, 1, 2, 3, 4, 5, 6, 7, 8];

        assert_eq!(rgba_to_argb(&initial), &[3u8, 0, 1, 2, 7, 4, 5, 6]);
    }

    #[test]
    fn test_rgba_to_argb_no_items() {
        let initial: &[u8] = &[];

        assert_eq!(initial, &rgba_to_argb(initial)[..]);
    }

    fn build_single_image_xcursor(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
        let mut data = Vec::with_capacity(64 + pixels.len());
        data.extend_from_slice(b"Xcur");
        for &v in &[
            16u32,
            1,
            1,
            0xfffd_0002,
            width,
            28,
            0x24,
            0xfffd_0002,
            width,
            1,
            width,
            height,
            0,
            0,
            0,
        ] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        data.extend_from_slice(pixels);
        data
    }

    #[test]
    fn test_truncated_max_dimensions_does_not_overallocate() {
        let empty_pixels = build_single_image_xcursor(0x7fff, 0x7fff, &[]);
        assert_eq!(empty_pixels.len(), 64);

        for _ in 0..512 {
            let err = parse_xcursor_stream(&mut Cursor::new(&empty_pixels)).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::UnexpectedEof);
        }

        let partial_pixels = build_single_image_xcursor(0x7fff, 0x7fff, &[0xaa; 128]);
        assert_eq!(parse_xcursor(&partial_pixels), None);
    }

    struct PartialInterruptReader<'a> {
        data: &'a [u8],
        pos: usize,
        step: usize,
        interrupt_next: bool,
    }

    impl<'a> Read for PartialInterruptReader<'a> {
        fn read(&mut self, buf: &mut [u8]) -> IoResult<usize> {
            if self.interrupt_next {
                self.interrupt_next = false;
                return Err(Error::new(ErrorKind::Interrupted, "interrupted"));
            }
            self.interrupt_next = true;
            let remaining = self.data.len() - self.pos;
            let n = std::cmp::min(std::cmp::min(remaining, buf.len()), self.step);
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    #[test]
    fn test_large_image_and_interrupted_partial_reads() {
        let width = 129u32;
        let height = 128u32;
        let pixel_bytes = (width * height * 4) as usize;
        assert!(pixel_bytes > MAX_PREALLOC_BYTES);

        let mut raw_pixels = Vec::with_capacity(pixel_bytes);
        for i in 0..(width * height) {
            raw_pixels.push((i & 0xff) as u8);
            raw_pixels.push(((i >> 3) & 0xff) as u8);
            raw_pixels.push(((i >> 6) & 0xff) as u8);
            raw_pixels.push(0x80);
        }

        let file = build_single_image_xcursor(width, height, &raw_pixels);
        let parsed = parse_xcursor(&file).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].width, width);
        assert_eq!(parsed[0].height, height);
        assert_eq!(parsed[0].pixels_rgba, raw_pixels);
        assert_eq!(parsed[0].pixels_argb[..4], [0x80, 0x00, 0x00, 0x00]);

        let mut stream_with_trailer = raw_pixels.clone();
        stream_with_trailer.extend_from_slice(b"TAIL");
        let mut reader = PartialInterruptReader {
            data: &stream_with_trailer,
            pos: 0,
            step: 1021,
            interrupt_next: true,
        };
        let read_back = reader.take_bytes(pixel_bytes).unwrap();
        assert_eq!(read_back, raw_pixels);
        assert_eq!(&stream_with_trailer[reader.pos..], b"TAIL");
    }
}
