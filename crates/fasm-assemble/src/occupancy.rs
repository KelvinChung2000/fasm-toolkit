use crate::prohibit::Prohibited;
use fasm_device::{Device, NodeId, PipId, PipKind, SiteId};
use fasm_elaborate::WireDriver;
use std::collections::{HashMap, HashSet};

/// What a design uses of a device. A new one is empty.
///
/// `drivers` and `sites` name the user of each node and site. `reached` holds the
/// nodes of each net by the node of its outpin. What the design prohibits is not free.
pub struct Occupancy<'d> {
    pub device: &'d Device,
    pub drivers: HashMap<NodeId, WireDriver>,
    pub sites: HashMap<SiteId, String>,
    pub reached: HashMap<NodeId, HashSet<NodeId>>,
    pub(crate) prohibited: Prohibited,
}

impl<'d> Occupancy<'d> {
    pub fn new(device: &'d Device) -> Self {
        Self {
            device,
            drivers: HashMap::new(),
            sites: HashMap::new(),
            reached: HashMap::new(),
            prohibited: Prohibited::default(),
        }
    }

    /// Whether a `prohibit` keeps `node` free.
    pub fn is_prohibited(&self, node: NodeId) -> bool {
        self.prohibited.of_node(node, self.device).is_some()
    }

    /// Whether a `prohibit` keeps `site` free.
    pub fn is_site_prohibited(&self, site: SiteId) -> bool {
        self.prohibited.of_site(site, self.device).is_some()
    }

    /// Whether a net could add `pip` without a new fault.
    pub fn is_free(&self, pip: PipId) -> bool {
        let node = self.device.destination_node(pip);
        if self.drivers.contains_key(&node)
            || self.is_prohibited(node)
            || self.prohibited.of_pip(pip).is_some()
        {
            return false;
        }
        let is_taken = |site| self.sites.contains_key(&site) || self.is_site_prohibited(site);
        if self.device.site_through(pip).is_some_and(is_taken) {
            return false;
        }
        self.device.kind(pip) != PipKind::Undocumented
    }
}
