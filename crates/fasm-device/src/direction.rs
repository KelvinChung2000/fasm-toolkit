use crate::{Device, SiteId};
use std::fmt::{self, Display, Formatter};

/// A direction in the grid of tiles. `Up` goes to the smaller rows, `Left` to the smaller columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Display for Direction {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        })
    }
}

/// The column and the row of the next tile in `direction`, from those of a tile.
pub(crate) fn offset(direction: Direction) -> (i32, i32) {
    match direction {
        Direction::Up => (0, -1),
        Direction::Down => (0, 1),
        Direction::Left => (-1, 0),
        Direction::Right => (1, 0),
    }
}

/// The site `distance` steps from `site`, or the number of sites in that direction if there are
/// fewer. A step goes to the next site of the same type that has the same place in its tile.
pub(crate) fn step(
    device: &Device,
    site: SiteId,
    direction: Direction,
    distance: u32,
) -> Result<SiteId, u32> {
    let (tile, index) = device.site_place(site);
    let (mut column, mut row) = device.grid_place(tile);
    let (columns, rows) = offset(direction);
    let mut found = 0;
    loop {
        (column, row) = (column + columns, row + rows);
        let tile = device.tile_at(column, row).ok_or(found)?;
        let same = (device.site_in(tile, index))
            .filter(|&next| device.site_type(next) == device.site_type(site));
        found += u32::from(same.is_some());
        if let Some(next) = same.filter(|_| found == distance) {
            return Ok(next);
        }
    }
}
