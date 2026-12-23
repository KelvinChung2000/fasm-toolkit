use crate::{Device, SiteId};
use fasm::{Direction, Instance, Place, Steps};
use std::collections::HashMap;

/// The sites that the text gives an instance, one for each copy. A fault is `None`.
pub(crate) type Sites = Vec<Option<SiteId>>;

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

/// The sites of the instances of one file or one macro, in the order of the text.
#[derive(Default)]
pub(crate) struct Layout(HashMap<String, Option<SiteId>>);

impl Layout {
    /// The sites of an instance at `place`, which is below those before. The names in its file
    /// start with `prefix`, which the text leaves out.
    pub(crate) fn sites(&self, place: &Place, prefix: &str, device: &Device) -> Sites {
        match place {
            Place::Site(site) => vec![device.site(site).ok()],
            Place::Sites(sites) => sites.iter().map(|site| device.site(site).ok()).collect(),
            Place::Steps(steps) => self.steps(steps, prefix, device),
        }
    }

    /// The site of the instance or the copy `name`.
    pub(crate) fn site_of(&self, name: &str) -> Option<SiteId> {
        *self.0.get(name)?
    }

    /// Adds `instance` below those before. Returns its sites.
    pub(crate) fn add(&mut self, instance: &Instance, prefix: &str, device: &Device) -> Sites {
        let sites = self.sites(&instance.place, prefix, device);
        let is_array = match &instance.place {
            Place::Site(_) => false,
            Place::Sites(_) => true,
            Place::Steps(steps) => steps.count.is_some(),
        };
        for (index, site) in sites.iter().enumerate() {
            let name = match is_array {
                true => format!("{}[{index}]", instance.name),
                false => instance.name.clone(),
            };
            self.0.insert(name, *site);
        }
        sites
    }

    fn steps(&self, steps: &Steps, prefix: &str, device: &Device) -> Sites {
        let above = self.0.get(&format!("{prefix}{}", steps.start));
        let first = match (above, device.site(&steps.start).ok()) {
            (None, site) => site,
            (Some(&Some(above)), Some(site)) if above != site => None,
            (Some(above), _) => *above,
        };
        let distance = steps.distance.get();
        let next = |site: &Option<SiteId>| {
            Some((*site).and_then(|site| step(device, site, steps.direction, distance).ok()))
        };
        match steps.count {
            None => next(&first).into_iter().collect(),
            Some(count) => std::iter::successors(Some(first), next)
                .take((count.get() as usize).min(device.sites().count() + 1))
                .collect(),
        }
    }
}
