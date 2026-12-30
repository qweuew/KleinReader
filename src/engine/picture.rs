//! Rendered pixels, put away tightly while they are not on screen.
//!
//! The caches hold many more tiles than a view shows, and most of a page is
//! paper. Packing loses nothing and takes a fraction of the time rendering
//! does.

use std::cell::RefCell;
use std::iter::repeat_n;

use iced::advanced::image::{Handle, Id};

use super::Bitmap;

pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Nothing if packing would not at least halve the pixels, as with
    /// photographs: then they stay in `shown`.
    packed: Option<Packed>,
    /// The pixels as they were rendered, for as long as they are of use.
    shown: RefCell<Option<Handle>>,
    /// Every handle made is the same image to the renderer, which may have
    /// it still.
    id: Id,
}

impl From<Bitmap> for Picture {
    /// More often than not the picture is about to be drawn, so the pixels
    /// stay at hand until [`Picture::put_away`].
    fn from(bitmap: Bitmap) -> Self {
        let packed = Packed::new(&bitmap.rgba);
        let handle = Handle::from_rgba(bitmap.width, bitmap.height, bitmap.rgba);

        Self {
            width: bitmap.width,
            height: bitmap.height,
            packed,
            id: handle.id(),
            shown: RefCell::new(Some(handle)),
        }
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

impl Picture {
    pub fn id(&self) -> Id {
        self.id
    }

    /// What to have the renderer draw. If it is known to have the picture
    /// `on_device`, the name is all it needs, and no second copy is kept.
    pub fn handle(&self, on_device: bool) -> Handle {
        let of = |pixels: Vec<u8>| Handle::Rgba {
            id: self.id,
            width: self.width,
            height: self.height,
            pixels: pixels.into(),
        };

        if on_device {
            self.put_away();
            return of(Vec::new());
        }

        self.shown
            .borrow_mut()
            .get_or_insert_with(|| {
                let count = self.width as usize * self.height as usize;

                of(self
                    .packed
                    .as_ref()
                    .map(|packed| packed.unpack(count))
                    .unwrap_or_default())
            })
            .clone()
    }

    /// Lets go of the pixels as they were rendered, now that the picture is
    /// not being drawn. Drawing it brings them back.
    pub fn put_away(&self) {
        if self.packed.is_some() {
            self.shown.take();
        }
    }

    /// Bytes of memory the pixels take up as things are.
    pub fn held(&self) -> usize {
        let shown = self
            .shown
            .borrow()
            .as_ref()
            .map_or(0, |_| self.width as usize * self.height as usize * 4);

        shown + self.packed.as_ref().map_or(0, |packed| packed.data.len())
    }

    #[cfg(test)]
    pub fn rgba(&self) -> Vec<u8> {
        match self.handle(false) {
            Handle::Rgba { pixels, .. } => pixels.to_vec(),
            _ => Vec::new(),
        }
    }
}

/// A sequence of stretches, each a length of two bytes and then pixels: one
/// that repeats if the length has the bit [`RUN`], and otherwise as many as
/// it says. A pixel is one byte if all of them are opaque greys, else four.
struct Packed {
    grey: bool,
    data: Box<[u8]>,
}

const RUN: u16 = 1 << 15;
/// The most a stretch counts.
const LONGEST: usize = RUN as usize - 1;
/// Fewer equal pixels than this are not worth a stretch of their own.
const SHORTEST: usize = 4;

impl Packed {
    fn new(rgba: &[u8]) -> Option<Self> {
        let pixels = rgba.as_chunks::<4>().0;
        let grey = pixels
            .iter()
            .all(|&[r, g, b, a]| (r == g) & (g == b) & (a == u8::MAX));

        let data = if grey {
            let greys: Vec<u8> = pixels.iter().map(|pixel| pixel[0]).collect();

            stretches(&greys, rgba.len() / 2, |out, greys| out.extend(greys))
        } else {
            stretches(pixels, rgba.len() / 2, |out, pixels| {
                out.extend(pixels.as_flattened());
            })
        }?;

        Some(Self {
            grey,
            data: data.into(),
        })
    }

    fn unpack(&self, count: usize) -> Vec<u8> {
        let mut out: Vec<[u8; 4]> = Vec::with_capacity(count);
        let mut rest = &self.data[..];
        let size = if self.grey { 1 } else { 4 };

        while let Some((length, after)) = rest.split_first_chunk() {
            let length = u16::from_le_bytes(*length);
            let count = (length & !RUN) as usize;
            let run = length & RUN != 0;
            let (stretch, after) = after.split_at(if run { size } else { count * size });

            match (run, self.grey) {
                (true, true) => out.extend(repeat_n(opaque(&stretch[0]), count)),
                (true, false) => out.extend(repeat_n(stretch.as_chunks().0[0], count)),
                (false, true) => out.extend(stretch.iter().map(opaque)),
                (false, false) => out.extend(stretch.as_chunks().0),
            }

            rest = after;
        }

        out.into_flattened()
    }
}

fn opaque(grey: &u8) -> [u8; 4] {
    [*grey, *grey, *grey, u8::MAX]
}

/// Nothing if it would take more than `limit` bytes.
fn stretches<P: PartialEq + Copy>(
    pixels: &[P],
    limit: usize,
    write: impl Fn(&mut Vec<u8>, &[P]),
) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = pixels;

    while !rest.is_empty() {
        let run = run(rest, LONGEST);

        let length = if run >= SHORTEST {
            out.extend((run as u16 | RUN).to_le_bytes());
            write(&mut out, &rest[..1]);
            run
        } else {
            // Up to where a run worth having starts.
            let mut length = run;

            while length + SHORTEST <= LONGEST && length < rest.len() {
                let run = self::run(&rest[length..], SHORTEST);

                if run == SHORTEST {
                    break;
                }

                length += run;
            }

            out.extend((length as u16).to_le_bytes());
            write(&mut out, &rest[..length]);
            length
        };

        if out.len() > limit {
            return None;
        }

        rest = &rest[length..];
    }

    Some(out)
}

/// How many pixels at the start are the same, counting no further than `most`.
fn run<P: PartialEq>(pixels: &[P], most: usize) -> usize {
    pixels
        .iter()
        .take(most)
        .take_while(|pixel| **pixel == pixels[0])
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_lost_in_packing() {
        let mut seed = 1u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };

        // Stretches of every length round the ones that are treated apart,
        // of greys and of colours, and some longer than a length can say.
        for colour in [false, true] {
            let mut rgba = Vec::new();

            for length in (1..12).chain([LONGEST - 1, LONGEST, LONGEST + 1, 3 * LONGEST]) {
                for repeated in [true, false, true, true] {
                    let mut pixel = opaque(&noise());

                    for _ in 0..length.min(if repeated { usize::MAX } else { 40 }) {
                        if !repeated {
                            pixel = opaque(&noise());
                        }

                        if colour {
                            pixel[1] = pixel[0].wrapping_add(9);
                            pixel[3] = pixel[0] | 1;
                        }

                        rgba.extend(pixel);
                    }
                }
            }

            let packed = Packed::new(&rgba).expect("mostly runs");

            assert_eq!(packed.grey, !colour);
            assert!(packed.data.len() < rgba.len() / 50);
            assert!(packed.unpack(rgba.len() / 4) == rgba);
        }

        // More single pixels than a length can say.
        let greys: Vec<u8> = (0..3 * LONGEST).flat_map(|_| opaque(&noise())).collect();

        assert!(Packed::new(&greys).unwrap().unpack(0) == greys);
        assert!(Packed::new(&[]).unwrap().unpack(0).is_empty());
    }

    #[test]
    fn a_picture_comes_back_as_the_same_image() {
        let rgba = vec![200; 64 * 64 * 4];
        let paper = Picture::from(Bitmap {
            width: 64,
            height: 64,
            rgba: rgba.clone(),
        });
        let id = paper.handle(false).id();

        assert_eq!(paper.handle(true).id(), id);
        assert!(paper.held() < 100, "the renderer has it");
        assert_eq!(paper.handle(false).id(), id);
        assert!(paper.rgba() == rgba);

        // What cannot be packed is not lost for being put away.
        let rgba: Vec<u8> = (0..64 * 64 * 4).map(|i| (i * i % 251) as u8).collect();
        let photo = Picture::from(Bitmap {
            width: 64,
            height: 64,
            rgba: rgba.clone(),
        });

        photo.handle(true);
        assert_eq!(photo.held(), rgba.len());
        assert!(photo.rgba() == rgba);
    }
}
