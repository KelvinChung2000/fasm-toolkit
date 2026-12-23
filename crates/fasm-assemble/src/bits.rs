use crate::placement::Placed;
use fasm_device::{Device, FeatureId, PipId};
use fasm_elaborate::Fault;
use fasm_elaborate::fault::Sources;
use num_bigint::BigUint;
use rustc_hash::FxHashMap;

/// A feature that sets a bit of a tile, and the value that it gives the bit.
struct BitOwner {
    use_index: usize,
    value: bool,
}

/// What each feature of a design gives to the bits of the tiles.
pub(crate) struct Bits<'a> {
    sources: Sources<'a>,
    uses: Vec<Placed<'a, FeatureId>>,
    owners: FxHashMap<(u32, u32), BitOwner>,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(sources: Sources<'a>) -> Self {
        Self {
            sources,
            uses: Vec::new(),
            owners: FxHashMap::default(),
        }
    }

    /// Whether no feature gives a bit another value than `pip` does.
    pub(crate) fn agrees(&self, pip: PipId, device: &Device) -> bool {
        pip_bits(pip, device)
            .all(|(bit, value)| (self.owners.get(&bit)).is_none_or(|owner| owner.value == value))
    }

    /// Gives the bits of `feature` where `value` is set. Returns one fault for each earlier
    /// feature that gives a bit another value.
    pub(crate) fn set(
        &mut self,
        feature: Placed<'a, FeatureId>,
        value: &BigUint,
        device: &Device,
    ) -> Vec<Fault> {
        let FeatureId { tile, .. } = feature.part;
        let mut faults = Vec::new();
        let mut others = Vec::new();
        for bit in &device.feature_data(feature.part).bits {
            if !value.bit(bit.address.into()) {
                continue;
            }
            let owner = self.owners.entry((tile.0, bit.number)).or_insert(BitOwner {
                use_index: self.uses.len(),
                value: bit.value,
            });
            if owner.value == bit.value || others.contains(&owner.use_index) {
                continue;
            }
            others.push(owner.use_index);
            let other = &self.uses[owner.use_index];
            faults.push(Fault::BitConflict {
                feature: device.feature_full_name(feature.part),
                other: device.feature_full_name(other.part),
                other_place: self.sources.place(other.span),
                tile: device.tile_name(tile).to_owned(),
                bit: bit.number,
            });
        }
        self.uses.push(feature);
        faults
    }

    /// Gives the bits of each feature that switches `pip` on, as [`Bits::set`] does.
    pub(crate) fn set_pip(
        &mut self,
        Placed { part: pip, span }: Placed<'a, PipId>,
        device: &Device,
    ) -> Vec<Fault> {
        let one = BigUint::from(1u8);
        (device.pip_features(pip))
            .flat_map(|part| self.set(Placed { part, span }, &one, device))
            .collect()
    }
}

/// The bits that switch `pip` on, each by its tile and its number, and the value of each.
pub(crate) fn pip_bits(pip: PipId, device: &Device) -> impl Iterator<Item = ((u32, u32), bool)> {
    device.pip_features(pip).flat_map(|feature| {
        let bits = device.feature_data(feature).bits.iter();
        bits.filter(|bit| bit.address == 0)
            .map(move |bit| ((feature.tile.0, bit.number), bit.value))
    })
}
