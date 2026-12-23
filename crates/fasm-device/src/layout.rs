use crate::fault::Stop;
use crate::{Device, Fault, SiteId};
use fasm::{Direction, Instance, Place, Steps};
use std::collections::HashMap;

/// The sites that the text gives an instance, one for each copy.
pub(crate) type Sites = Vec<Result<SiteId, Stop>>;

/// Whether the copies of an instance at `place` have an index, as in `u[0]`.
pub(crate) fn is_array(place: &Place) -> bool {
    match place {
        Place::Site(_) => false,
        Place::Sites(_) => true,
        Place::Steps(steps) => steps.count.is_some(),
    }
}

/// The names of the `count` copies of `instance`, or its own name if it is no array.
pub(crate) fn copy_names(instance: &Instance, count: usize) -> Vec<String> {
    if !is_array(&instance.place) {
        return vec![instance.name.clone()];
    }
    (0..count)
        .map(|index| format!("{}[{index}]", instance.name))
        .collect()
}

/// The names of the copies of `instance` that its text asks for.
pub(crate) fn written_copies(instance: &Instance) -> Vec<String> {
    let count = match &instance.place {
        Place::Site(_) => 1,
        Place::Sites(sites) => sites.len(),
        Place::Steps(steps) => steps.count.map_or(1, |count| count.get() as usize),
    };
    copy_names(instance, count)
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

/// The sites of the instances of one file or one macro, in the order of the text.
#[derive(Default)]
pub(crate) struct Layout {
    /// The instances and the copies above the next one. One that is a fault is `None`.
    above: HashMap<String, Option<SiteId>>,
    /// The number of copies of each array above the next instance.
    arrays: HashMap<String, usize>,
}

impl Layout {
    /// The sites of an instance at `place`, which is below those before. The names in its file
    /// start with `prefix`, which the text leaves out.
    pub(crate) fn sites(&self, place: &Place, prefix: &str, device: &Device) -> Sites {
        match place {
            Place::Site(site) => vec![device.site(site).map_err(Stop::from)],
            Place::Sites(sites) => (sites.iter())
                .map(|site| device.site(site).map_err(Stop::from))
                .collect(),
            Place::Steps(steps) => self.steps(steps, prefix, device),
        }
    }

    /// The site of the instance or the copy `name`.
    pub(crate) fn site_of(&self, name: &str) -> Option<SiteId> {
        *self.above.get(name)?
    }

    /// Adds `instance` below those before. Returns its sites.
    pub(crate) fn add(&mut self, instance: &Instance, prefix: &str, device: &Device) -> Sites {
        let sites = self.sites(&instance.place, prefix, device);
        if is_array(&instance.place) {
            self.arrays.insert(instance.name.clone(), sites.len());
        }
        for (name, site) in copy_names(instance, sites.len()).into_iter().zip(&sites) {
            self.above.insert(name, site.as_ref().ok().copied());
        }
        sites
    }

    fn start(&self, start: &str, prefix: &str, device: &Device) -> Result<SiteId, Stop> {
        let name = format!("{prefix}{start}");
        match (self.above.get(&name), device.site(start)) {
            (None, Ok(site)) => Ok(site),
            (Some(None), _) => Err(Stop::Reported),
            (Some(&Some(above)), Ok(site)) if above != site => Err(Fault::AmbiguousStart {
                start: start.to_owned(),
                site: device.site_name(above).to_owned(),
            }
            .into()),
            (Some(&Some(above)), _) => Ok(above),
            (None, Err(_)) => Err(Fault::UnknownStart {
                start: start.to_owned(),
                copies: self.arrays.get(&name).copied().unwrap_or_default(),
            }
            .into()),
        }
    }

    fn steps(&self, steps: &Steps, prefix: &str, device: &Device) -> Sites {
        let Steps {
            count,
            direction,
            distance,
            start,
        } = steps;
        let first = match self.start(start, prefix, device) {
            Ok(first) => first,
            Err(stop) => return self.without_start(stop, steps, device),
        };
        let distance = distance.get();
        let next = |(site, before): (SiteId, u64)| match step(device, site, *direction, distance) {
            Ok(site) => Ok((site, before + u64::from(distance))),
            Err(found) => Err(before + u64::from(found)),
        };
        let too_few = |found| Fault::TooFewSites {
            start: device.site_name(first).to_owned(),
            site_type: device.site_type(first).to_owned(),
            direction: *direction,
            found,
            needed: u64::from(distance) * count.map_or(1, |count| u64::from(count.get()) - 1),
        };
        let Some(count) = count else {
            let site = next((first, 0)).map(|(site, _)| site);
            return vec![site.map_err(|found| too_few(found).into())];
        };
        let count = copies(count.get(), device);
        let mut sites = Vec::with_capacity(count);
        let mut last = (first, 0);
        sites.push(Ok(first));
        while sites.len() < count {
            match next(last) {
                Ok(site) => {
                    last = site;
                    sites.push(Ok(last.0));
                }
                Err(found) => {
                    sites.push(Err(too_few(found).into()));
                    sites.resize_with(count, || Err(Stop::Reported));
                }
            }
        }
        sites
    }

    fn without_start(&self, stop: Stop, steps: &Steps, device: &Device) -> Sites {
        let count = steps.count.map_or(1, |count| copies(count.get(), device));
        let others = (1..count).map(|_| Err(Stop::Reported));
        std::iter::once(Err(stop)).chain(others).collect()
    }
}

/// `count`, or more copies than the device can hold if that is fewer.
fn copies(count: u32, device: &Device) -> usize {
    (count as usize).min(device.sites().count() + 1)
}
