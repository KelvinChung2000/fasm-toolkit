use crate::{Device, PipId, SiteId, TileId, WireId};

/// The place in the grid where a tile would be, which has no tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OutsideGrid {
    pub(crate) column: i32,
    pub(crate) row: i32,
}

/// Why a site cannot move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SiteMisfit {
    Outside(OutsideGrid),
    Missing {
        tile: TileId,
    },
    OtherType {
        moved: SiteId,
    },
    /// `site`, which is for the anchor, has another place in its tile. `same_place` has the
    /// right one.
    NotTheAnchor {
        site: SiteId,
        same_place: Option<SiteId>,
    },
}

/// Why a wire cannot move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WireMisfit {
    Outside(OutsideGrid),
    Missing { tile: TileId },
}

/// The distance from the place where a macro is written to a copy of it. Every tile that the
/// macro names moves by it. A site or a wire moves to the same one of the new tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Relocation {
    columns: i32,
    rows: i32,
}

impl Relocation {
    /// The macro stays where it is written.
    pub(crate) const NONE: Self = Self {
        columns: 0,
        rows: 0,
    };

    /// The distance from the site of an anchor to `site`, where the anchor must fit.
    pub(crate) fn between(
        anchor: SiteId,
        site: SiteId,
        device: &Device,
    ) -> Result<Self, SiteMisfit> {
        let ((from, index), (to, new_index)) = (device.site_place(anchor), device.site_place(site));
        if index != new_index {
            let same_place = device.site_in(to, index);
            return Err(SiteMisfit::NotTheAnchor {
                site,
                same_place: same_place
                    .filter(|&found| device.site_type(found) == device.site_type(anchor)),
            });
        }
        let ((from_column, from_row), (column, row)) =
            (device.grid_place(from), device.grid_place(to));
        let relocation = Self {
            columns: column - from_column,
            rows: row - from_row,
        };
        relocation.site(anchor, device)?;
        Ok(relocation)
    }

    pub(crate) fn tile(self, tile: TileId, device: &Device) -> Result<TileId, OutsideGrid> {
        let (column, row) = device.grid_place(tile);
        let (column, row) = (column + self.columns, row + self.rows);
        (device.tile_at(column, row)).ok_or(OutsideGrid { column, row })
    }

    pub(crate) fn site(self, site: SiteId, device: &Device) -> Result<SiteId, SiteMisfit> {
        let (tile, index) = device.site_place(site);
        let tile = self.tile(tile, device).map_err(SiteMisfit::Outside)?;
        let moved = (device.site_in(tile, index)).ok_or(SiteMisfit::Missing { tile })?;
        if device.site_type(moved) != device.site_type(site) {
            return Err(SiteMisfit::OtherType { moved });
        }
        Ok(moved)
    }

    pub(crate) fn wire(self, wire: WireId, device: &Device) -> Result<WireId, WireMisfit> {
        let tile = (self.tile(device.tile_of(wire), device)).map_err(WireMisfit::Outside)?;
        (device.same_wire(wire, tile)).ok_or(WireMisfit::Missing { tile })
    }

    /// The PIP between the wires where those of `pip` move to, if there is one.
    pub(crate) fn pip(self, pip: PipId, device: &Device) -> Option<PipId> {
        let tile = self.tile(device.tile_of_pip(pip), device).ok()?;
        device.same_pip(pip, tile)
    }
}
