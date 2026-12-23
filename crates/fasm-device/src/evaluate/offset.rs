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

    /// The tile at the offset from `tile`. A fault calls the start of the move `from`.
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

    /// The twin of `bel` in the tile at the offset from its own.
    pub(super) fn bel_from(self, device: &Device, bel: SiteId) -> Result<SiteId, ProgramFault> {
        let tile = self.tile_from(device, device.site_tile(bel), device.site_name(bel))?;
        twin_in(device, tile, bel).ok_or_else(|| ProgramFault::NoBelAtOffset {
            bel: device.site_name(bel).to_owned(),
            site_type: device.site_type(bel).to_owned(),
            offset: self,
            tile: device.tile_name(tile).to_owned(),
        })
    }

    /// The Bel that `~+` gives. Each step goes to the next tile that has a twin of `bel`.
    pub(super) fn next_bel(self, device: &Device, bel: SiteId) -> Result<SiteId, ProgramFault> {
        let steps = match (self.columns, self.rows) {
            (0, count) | (count, 0) => count.unsigned_abs(),
            _ => return Err(ProgramFault::TwoDirections { offset: self }),
        };
        let [right, down] = [self.columns, self.rows].map(|count| count.signum() as i32);
        let (column, row) = device.grid_place(device.site_tile(bel));
        let tiles =
            (1..).map_while(|away| device.tile_at(column + away * right, row + away * down));
        let mut twins = tiles.filter_map(|tile| twin_in(device, tile, bel));
        let mut last = bel;
        for found in 0..steps {
            last = twins.next().ok_or_else(|| ProgramFault::TooFewBels {
                bel: device.site_name(bel).to_owned(),
                site_type: device.site_type(bel).to_owned(),
                offset: self,
                found,
            })?;
        }
        Ok(last)
    }
}

/// The Bel of `tile` with the type of `bel` and the same place in its tile.
fn twin_in(device: &Device, tile: TileId, bel: SiteId) -> Option<SiteId> {
    let (_, index) = device.site_place(bel);
    let twin = device.site_in(tile, index)?;
    (device.site_type(twin) == device.site_type(bel)).then_some(twin)
}
