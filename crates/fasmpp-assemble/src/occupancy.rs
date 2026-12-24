use crate::prohibit::Prohibited;
use fasmpp_elaborate::WireDriver;
use himbaechel_device::{
    Device, NodeId, PipId, PipKind, RouteSearch, SearchError, SearchSpace, SiteId,
};
use std::collections::{HashMap, HashSet};
use thiserror::Error;

/// Why no route joins a net to a sink.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Unroutable {
    #[error("{driver} already drives the sink")]
    AlreadyDriven { driver: WireDriver },
    #[error("the sink is prohibited. Choose another sink, or change the `prohibit`")]
    Prohibited,
    #[error(transparent)]
    Search(#[from] SearchError),
}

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

    /// The nodes that the net of `source` reaches, where a route to `sink` can start. Fails if
    /// `sink` is not free.
    pub fn route_start(&self, source: NodeId, sink: NodeId) -> Result<Vec<NodeId>, Unroutable> {
        let mut start = (self.reached.get(&source))
            .map_or_else(|| vec![source], |nodes| nodes.iter().copied().collect());
        if start.contains(&sink) {
            return Err(SearchError::AlreadyReached.into());
        }
        if let Some(driver) = self.drivers.get(&sink) {
            return Err(Unroutable::AlreadyDriven {
                driver: driver.clone(),
            });
        }
        if self.is_prohibited(sink) {
            return Err(Unroutable::Prohibited);
        }
        start.sort_unstable();
        Ok(start)
    }

    /// Searches every route with the fewest PIPs from the net of `source` to `sink`. A route can
    /// start anywhere that the net reaches.
    pub fn search(
        &self,
        source: NodeId,
        sink: NodeId,
        max_pips: usize,
    ) -> Result<RouteSearch<&Self>, Unroutable> {
        let start = self.route_start(source, sink)?;
        Ok(RouteSearch::new(self, &start, sink, max_pips)?)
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

impl SearchSpace for &Occupancy<'_> {
    fn device(&self) -> &Device {
        self.device
    }

    fn is_free(&self, pip: PipId) -> bool {
        Occupancy::is_free(self, pip)
    }
}
