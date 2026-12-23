use super::fault::ProgramFault;
use crate::{Device, SiteId, TileId};
use std::fmt::{self, Display, Formatter};

/// A move in the grid of tiles. Rows count down, so a negative `rows` goes up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Offset {
    pub columns: i64,
    pub rows: i64,
}

impl Display for Offset {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "({}, {})", self.columns, self.rows)
    }
}

impl Offset {
    /// `None` if a number does not fit.
    pub(super) fn join(
        self,
        other: Self,
        calculate: impl Fn(i64, i64) -> Option<i64>,
    ) -> Option<Self> {
        Some(Self {
            columns: calculate(self.columns, other.columns)?,
            rows: calculate(self.rows, other.rows)?,
        })
    }

    /// `None` if a number does not fit.
    pub(super) fn times(self, count: i64) -> Option<Self> {
        Some(Self {
            columns: self.columns.checked_mul(count)?,
            rows: self.rows.checked_mul(count)?,
        })
    }

    pub(super) fn tile_from(
        self,
        device: &Device,
        tile: TileId,
        from: &str,
    ) -> Result<TileId, ProgramFault> {
        let place = device.grid_place(tile);
        let column = i128::from(place.0) + i128::from(self.columns);
        let row = i128::from(place.1) + i128::from(self.rows);
        let found = match (i32::try_from(column), i32::try_from(row)) {
            (Ok(column), Ok(row)) => device.tile_at(column, row),
            _ => None,
        };
        found.ok_or_else(|| {
            let (columns, rows) = device.grid_size();
            ProgramFault::OutsideDevice {
                from: from.to_owned(),
                offset: self,
                column,
                row,
                last: [columns - 1, rows - 1],
            }
        })
    }

    /// The Bel of the same type at the same place of the other tile.
    pub(super) fn bel_from(self, device: &Device, bel: SiteId) -> Result<SiteId, ProgramFault> {
        let (tile, index) = device.site_place(bel);
        let tile = self.tile_from(device, tile, device.site_name(bel))?;
        let site_type = device.site_type(bel);
        let found = device.site_in(tile, index);
        let found = found.filter(|&found| device.site_type(found) == site_type);
        found.ok_or_else(|| ProgramFault::NoBelAtOffset {
            bel: device.site_name(bel).to_owned(),
            site_type: site_type.to_owned(),
            offset: self,
            tile: device.tile_name(tile).to_owned(),
        })
    }
    /// The Bel that `~+` gives. A step goes to the next tile that has a Bel of the same type at
    /// the same place.
    pub(super) fn next_bel(self, device: &Device, bel: SiteId) -> Result<SiteId, ProgramFault> {
        let needed = match (self.columns, self.rows) {
            (0, count) | (count, 0) => count.unsigned_abs(),
            _ => return Err(ProgramFault::TwoDirections { offset: self }),
        };
        let (tile, index) = device.site_place(bel);
        let site_type = device.site_type(bel);
        let (mut column, mut row) = device.grid_place(tile);
        let mut last = bel;
        for found in 0..needed {
            last = loop {
                column += self.columns.signum() as i32;
                row += self.rows.signum() as i32;
                let tile = device
                    .tile_at(column, row)
                    .ok_or_else(|| ProgramFault::TooFewBels {
                        bel: device.site_name(bel).to_owned(),
                        site_type: site_type.to_owned(),
                        offset: self,
                        found,
                    })?;
                let next = device.site_in(tile, index);
                if let Some(next) = next.filter(|&next| device.site_type(next) == site_type) {
                    break next;
                }
            };
        }
        Ok(last)
    }
}
