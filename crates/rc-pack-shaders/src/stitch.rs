//! Where the game puts the images of an atlas. A shader reads the size of the atlas and compares texture coordinates:
//! every image has to be at the very place it has in the game.

/// An image to place.
#[derive(Clone, Copy, Debug)]
pub struct Piece<'a> {
    /// `<namespace>:<path>`.
    pub name: &'a str,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub width: u32,
    pub height: u32,
    /// Around every image, on its four sides.
    pub margin: u32,
    /// Rank of the piece, column and row of its corner, margin included. In the order of the game: of two pieces with
    /// the same name, it keeps the last one.
    pub places: Vec<(usize, u32, u32)>,
}

/// Places `pieces` for an atlas reduced `levels` times (each side of an image divisible by 2 as many times).
/// `anisotropy`: exponent of the anisotropic filtering, 0 without. `Err`: rank of the first piece without room in an
/// atlas of `max_size`, a power of two, on each side.
pub fn stitch(pieces: &[Piece<'_>], levels: u32, anisotropy: u32, max_size: u32) -> Result<Placement, usize> {
    let margin = 1 << levels << anisotropy.saturating_sub(1).min(4);
    let side = |length: u32| (length + 2 * margin).next_multiple_of(1 << levels);
    let mut order: Vec<(usize, [u32; 2])> =
        pieces.iter().enumerate().map(|(rank, p)| (rank, [side(p.width), side(p.height)])).collect();
    order.sort_by_key(|&(rank, [width, height])| {
        let (namespace, path) = rc_assets::source::split_id(pieces[rank].name);
        (std::cmp::Reverse((height, width)), path, namespace)
    });
    let mut sheet = Sheet { size: [0, 0], zones: Vec::new() };
    for (rank, size) in order {
        if !sheet.zones.iter_mut().any(|zone| zone.put(rank, size)) && !sheet.grow(rank, size, max_size) {
            return Err(rank);
        }
    }
    let mut places = Vec::with_capacity(pieces.len());
    sheet.zones.iter().for_each(|zone| zone.list(&mut places));
    let [width, height] = sheet.size;
    Ok(Placement { width, height, margin, places })
}

struct Sheet {
    size: [u32; 2],
    /// One more each time the sheet grows.
    zones: Vec<Zone>,
}

impl Sheet {
    /// Grows to the next power of two that has room for the piece, to the right or downwards.
    fn grow(&mut self, rank: usize, piece: [u32; 2], max_size: u32) -> bool {
        // Of nothing, nothing.
        let power = |length: u32| if length == 0 { 0 } else { length.next_power_of_two() };
        let now = self.size.map(power);
        let new = [power(self.size[0] + piece[0]), power(self.size[1] + piece[1])];
        let can = new.map(|length| length <= max_size);
        if can == [false, false] {
            return false;
        }
        // The side that has to grow if there is only one, otherwise the shorter one, the width first.
        let must = [can[0] && now[0] != new[0], can[1] && now[1] != new[1]];
        let wider = if must[0] != must[1] { must[0] } else { can[0] && now[0] <= now[1] };
        let [width, height] = self.size;
        let mut zone = if wider {
            self.size = [new[0], if height == 0 { new[1] } else { height }];
            Zone::new(width, 0, [new[0] - width, self.size[1]])
        } else {
            self.size[1] = new[1];
            Zone::new(0, height, [width, new[1] - height])
        };
        // Without room for it, the game goes on all the same, and the piece is missing.
        zone.put(rank, piece);
        self.zones.push(zone);
        true
    }
}

struct Zone {
    x: u32,
    y: u32,
    size: [u32; 2],
    piece: Option<usize>,
    /// Once something is in there: the place of the first piece, then what was left.
    parts: Vec<Zone>,
}

impl Zone {
    fn new(x: u32, y: u32, size: [u32; 2]) -> Zone {
        Zone { x, y, size, piece: None, parts: Vec::new() }
    }

    /// Puts the piece in the first part with room for it.
    fn put(&mut self, rank: usize, piece: [u32; 2]) -> bool {
        let ([width, height], [w, h]) = (self.size, piece);
        if self.piece.is_some() || w > width || h > height {
            return false;
        }
        if piece == self.size {
            self.piece = Some(rank);
            return true;
        }
        if self.parts.is_empty() {
            let (x, y) = (self.x, self.y);
            let (right, below) = (width - w, height - h);
            // The corner common to both remainders goes to the right one or to the lower one. Nothing fits in an empty one.
            let rest = if height.max(right) >= width.max(below) {
                [Zone::new(x, y + h, [w, below]), Zone::new(x + w, y, [right, height])]
            } else {
                [Zone::new(x + w, y, [right, h]), Zone::new(x, y + h, [width, below])]
            };
            self.parts.push(Zone::new(x, y, piece));
            self.parts.extend(rest);
        }
        self.parts.iter_mut().any(|part| part.put(rank, piece))
    }

    fn list(&self, places: &mut Vec<(usize, u32, u32)>) {
        places.extend(self.piece.map(|rank| (rank, self.x, self.y)));
        self.parts.iter().for_each(|part| part.list(places));
    }
}
