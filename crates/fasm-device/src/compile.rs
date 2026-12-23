use crate::device::FeatureId;
use crate::elaborate::{Elaborated, expand};
use crate::fault::{Faults, Sources, settled, settled_but_open};
use crate::flat::{
    Annotations, Driver, FlatItem, FlatNet, HighInput, InstancePart, Placed, Placement, StartWire,
    flatten, site_of,
};
use crate::reserve::{Bound, Reservations, file_of};
use crate::words::{Claim, Words};
use crate::{
    Constant, DesignError, Device, DeviceError, Diagnostic, Fault, NodeId, PipId, PipKind, Repr,
    SiteId, WireDriver, WireId,
};
use fasm::{Annotation, Design, Instance, Item, Line, Pin, PipName, SetFeature, Span, Version};
use num_bigint::BigUint;
use rustc_hash::FxHashMap;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

/// The annotation that names the part of a FASM file.
pub(crate) const PART_ANNOTATION: &str = "part";

/// What a design uses of a device. A new one is empty.
///
/// `drivers` and `sites` name the user of each node and site. `reached` holds the
/// nodes of each net by the node of its outpin. What the design reserves is not free.
pub struct Occupancy<'d> {
    pub device: &'d Device,
    pub drivers: HashMap<NodeId, WireDriver>,
    pub sites: HashMap<SiteId, String>,
    pub reached: HashMap<NodeId, HashSet<NodeId>>,
    pub(crate) reservations: Reservations,
}

impl<'d> Occupancy<'d> {
    pub fn new(device: &'d Device) -> Self {
        Self {
            device,
            drivers: HashMap::new(),
            sites: HashMap::new(),
            reached: HashMap::new(),
            reservations: Reservations::default(),
        }
    }

    /// Whether a `reserve` or a `prohibit` keeps `node` free.
    pub fn is_reserved(&self, node: NodeId) -> bool {
        (self.reservations.of_node(node, Bound::New, self.device)).is_some()
    }

    /// Whether a `reserve` or a `prohibit` keeps `site` free.
    pub fn is_site_reserved(&self, site: SiteId) -> bool {
        (self.reservations.of_site(site, Bound::New, self.device)).is_some()
    }

    /// Whether a net could add `pip` without a new fault.
    pub fn is_free(&self, pip: PipId) -> bool {
        let (_, destination) = self.device.endpoints(pip);
        let node = self.device.node(destination);
        if self.drivers.contains_key(&node)
            || self.is_reserved(node)
            || self.reservations.of_pip(pip).is_some()
        {
            return false;
        }
        let is_taken = |site| self.sites.contains_key(&site) || self.is_site_reserved(site);
        if self.device.site_through(pip).is_some_and(is_taken) {
            return false;
        }
        self.device.kind(pip) != PipKind::Undocumented
    }
}

pub(crate) struct Arc<'a> {
    pub(crate) pip: Placed<'a, PipId>,
    pub(crate) source: NodeId,
    pub(crate) destination: NodeId,
}

pub(crate) struct RoutedNet<'a> {
    pub(crate) net: &'a str,
    pub(crate) driver: Driver<'a>,
    pub(crate) sinks: Vec<Placed<'a, &'a Pin>>,
    pub(crate) loose_wires: Vec<StartWire<'a>>,
    roots: HashSet<NodeId>,
    pub(crate) arcs: Vec<Arc<'a>>,
    /// Whether a part is a fault or a gap, so that no check of the paths helps.
    incomplete: bool,
}

/// A design without faults other than gaps. It has one net for each net of the design.
pub(crate) struct Checked<'a> {
    pub(crate) placement: Placement<'a>,
    pub(crate) nets: Vec<RoutedNet<'a>>,
    pub(crate) occupancy: Occupancy<'a>,
    /// `None` in version 1.
    pub(crate) bits: Option<Bits<'a>>,
    pub(crate) open: Vec<Diagnostic>,
}

impl Checked<'_> {
    /// Fails if there is a gap.
    pub(crate) fn closed(self) -> Result<Self, DesignError> {
        settled(self.open)?;
        Ok(Self {
            open: Vec::new(),
            ..self
        })
    }
}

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
    fn new(sources: Sources<'a>) -> Self {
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
                other_place: other.span.map(|span| self.sources.locate(span)),
                tile: device.tile_name(tile).to_owned(),
                bit: bit.number,
            });
        }
        self.uses.push(feature);
        faults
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

struct Compiler<'a, 'd> {
    device: &'d Device,
    version: Version,
    faults: Faults<'a>,
    placement: Placement<'a>,
    words: Words<'a>,
    annotations: Annotations,
    occupancy: Occupancy<'d>,
    /// `None` in version 1, which does not compare bits.
    bits: Option<Bits<'a>>,
    nets: Vec<RoutedNet<'a>>,
}

/// Fails if `site`, which is for `instance`, has another type than the text says.
pub(crate) fn check_site_type(
    instance: &Instance,
    site: SiteId,
    device: &Device,
) -> Result<(), Box<Fault>> {
    let actual = device.site_type(site);
    if actual == instance.kind {
        return Ok(());
    }
    Err(Fault::WrongSiteType {
        site: device.site_name(site).to_owned(),
        actual: actual.to_owned(),
        expected: instance.kind.clone(),
    }
    .into())
}

/// The nets and instances that a statement at `span` belongs to.
fn bound(span: Option<&Span>) -> Bound {
    match span.is_some_and(|span| span.via.is_some()) {
        true => Bound::Copy,
        false => Bound::File(file_of(span)),
    }
}

/// The line that names the part of the FASM, and is not a feature.
fn part_stamp(part: &str) -> Line {
    Line {
        annotations: vec![Annotation::from_text(PART_ANNOTATION, part)],
        ..Line::default()
    }
}

fn reachable(roots: &HashSet<NodeId>, arcs: &[Arc<'_>]) -> HashSet<NodeId> {
    let mut downhill: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for arc in arcs {
        downhill
            .entry(arc.source)
            .or_default()
            .push(arc.destination);
    }
    let mut reached = roots.clone();
    let mut pending: Vec<_> = roots.iter().copied().collect();
    while let Some(node) = pending.pop() {
        for &next in downhill.get(&node).into_iter().flatten() {
            if reached.insert(next) {
                pending.push(next);
            }
        }
    }
    reached
}

impl<'a, 'd: 'a> Compiler<'a, 'd> {
    fn place(&mut self, instance: &'a Instance) {
        let span = instance.span.as_ref();
        let found = self.device.site(site_of(instance));
        let Some(site) = self.faults.reporting(span, found) else {
            return;
        };
        let has_type = check_site_type(instance, site, self.device);
        self.faults.reporting(span, has_type);
        if self.placement.add(instance, site) {
            let fault = Fault::PlacedTwice {
                instance: instance.name.clone(),
            };
            self.faults.report(fault, span);
        }
        if let Some(holder) = self.occupancy.sites.get(&site) {
            let fault = Fault::SiteTaken {
                site: site_of(instance).to_owned(),
                holder: holder.clone(),
            };
            self.faults.report(fault, span);
        }
        self.occupancy.sites.insert(site, instance.name.clone());
        let user = || format!("instance {}", Repr(&instance.name));
        self.check_reserved_site(site, user, span);
    }

    /// Reports `site` if its user is not free to use it.
    fn check_reserved_site(
        &mut self,
        site: SiteId,
        user: impl Fn() -> String,
        span: Option<&Span>,
    ) {
        let reservations = &self.occupancy.reservations;
        if let Some(keep) = reservations.of_site(site, bound(span), self.device) {
            let fault = Fault::ReservedSite {
                site: self.device.site_name(site).to_owned(),
                user: user(),
                keeper: keep.keeper,
                place: (keep.span.as_ref()).map(|span| self.faults.sources.locate(span)),
            };
            self.faults.report(fault, span);
        }
    }

    /// Reports `node` and returns true if `net` is not free to use it.
    fn is_reserved_for(
        &mut self,
        node: NodeId,
        net: &str,
        bound: Bound,
        span: Option<&Span>,
    ) -> bool {
        let reservations = &self.occupancy.reservations;
        let Some((keep, wire)) = reservations.of_node(node, bound, self.device) else {
            return false;
        };
        let fault = Fault::ReservedWire {
            net: net.to_owned(),
            wire: self.device.wire_name(wire),
            keeper: keep.keeper,
            place: (keep.span.as_ref()).map(|span| self.faults.sources.locate(span)),
        };
        self.faults.report(fault, span);
        true
    }

    /// Reports the first node of each statement of `net` that is kept free, each prohibited PIP
    /// and each site kept free that it passes through. Only a `prohibit` is about the sinks.
    fn check_reserved(&mut self, net: &FlatNet<'a>) {
        let device = self.device;
        let Placed { part: driver, span } = net.driver;
        let mut reported = None;
        if let Driver::Pin {
            wire: Some(wire), ..
        } = driver
            && self.is_reserved_for(device.node(wire), net.name, bound(span), span)
        {
            reported = Some(span);
        }
        for &Placed { part: pip, span } in &net.pips {
            let (source, destination) = device.endpoints(pip);
            let is_root = matches!(driver, Driver::Constant(constant)
                if device.tie_off(source) == Some(constant));
            for wire in is_root.then_some(source).into_iter().chain([destination]) {
                if reported != Some(span)
                    && self.is_reserved_for(device.node(wire), net.name, bound(span), span)
                {
                    reported = Some(span);
                }
            }
            if let Some(keep) = self.occupancy.reservations.of_pip(pip) {
                let fault = Fault::ProhibitedPip {
                    net: net.name.to_owned(),
                    pip: device.pip_name(pip),
                    place: (keep.span.as_ref()).map(|span| self.faults.sources.locate(span)),
                };
                self.faults.report(fault, span);
            }
            if let Some(site) = device.site_through(pip) {
                self.check_reserved_site(site, || format!("PIP {}", device.pip_name(pip)), span);
            }
        }
        for &Placed { part: pin, span } in &net.sinks {
            if reported != Some(span)
                && let Ok(wire) = self.placement.pin(pin, device)
                && self.is_reserved_for(device.node(wire), net.name, Bound::Copy, span)
            {
                reported = Some(span);
            }
        }
    }

    /// Returns whether nothing else drives `node`.
    fn drive(&mut self, node: NodeId, driver: WireDriver, span: Option<&Span>) -> bool {
        match self.occupancy.drivers.entry(node) {
            Entry::Vacant(entry) => {
                entry.insert(driver);
                true
            }
            Entry::Occupied(entry) => {
                let other = entry.get().clone();
                self.faults
                    .report(Fault::SecondDriver { driver, other }, span);
                false
            }
        }
    }

    fn set_bits(&mut self, feature: FeatureId, value: &BigUint, span: Option<&'a Span>) {
        if let Some(bits) = &mut self.bits {
            let part = feature;
            for fault in bits.set(Placed { part, span }, value, self.device) {
                self.faults.report(fault, span);
            }
        }
    }

    /// The feature of a line, which must agree with the settings and LUT equations.
    fn line_feature(&mut self, feature: &SetFeature, span: Option<&'a Span>) -> Option<FeatureId> {
        let found = self.device.find_feature(feature);
        let found = self.faults.reporting(span, found)?;
        if self.bits.is_some() {
            let claim = Claim::line(feature, span);
            let agrees = self.words.check(found, &claim, self.device);
            self.faults.reporting(span, agrees)?;
        }
        Some(found)
    }

    fn set_line_bits(&mut self, id: FeatureId, feature: &SetFeature, span: Option<&'a Span>) {
        if self.bits.is_some() {
            self.set_bits(id, &Claim::line(feature, span).value, span);
        }
    }

    fn plain_line(&mut self, Placed { part: line, span }: Placed<'a, &Line>) {
        let Some(feature) = &line.set_feature else {
            return;
        };
        let Some(id) = self.line_feature(feature, span) else {
            return;
        };
        let is_only_driver = self.device.pip_of(id).is_none_or(|pip| {
            let (_, destination) = self.device.endpoints(pip);
            let driver = WireDriver::Feature(feature.feature().to_owned());
            self.drive(self.device.node(destination), driver, span)
        });
        if is_only_driver {
            self.set_line_bits(id, feature, span);
        }
    }

    fn instance_part(&mut self, Placed { part, span }: Placed<'a, InstancePart<'a>>) -> Line {
        match part {
            InstancePart::Line(line) => {
                if let Some(feature) = &line.set_feature
                    && let Some(id) = self.line_feature(feature, span)
                {
                    self.set_line_bits(id, feature, span);
                }
                line.into_owned()
            }
            InstancePart::Feature(feature) => {
                self.set_bits(feature, &BigUint::from(1u8), span);
                self.annotated(feature, self.device.enabled(feature))
            }
            InstancePart::Word(feature) => {
                let word = self.words.set_feature(feature, self.device);
                let value = self.words.value(feature).clone();
                self.set_bits(feature, &value, span);
                self.annotated(feature, word)
            }
        }
    }

    /// The one line of a feature that settings and equations give, with their annotations.
    fn annotated(&mut self, feature: FeatureId, set_feature: SetFeature) -> Line {
        Line {
            annotations: self.annotations.remove(&feature).unwrap_or_default(),
            ..set_feature.into()
        }
    }

    fn net(&mut self, net: FlatNet<'a>) -> Vec<Line> {
        if !self.occupancy.reservations.is_empty() {
            self.check_reserved(&net);
        }
        let mut lines = vec![Line {
            comment: Some(format!(" net {}", net.name)),
            ..Line::default()
        }];
        let mut roots = HashSet::new();
        let mut arcs = Vec::with_capacity(net.pips.len());
        let Placed { part: driver, span } = net.driver;
        if let Driver::Pin {
            pin,
            wire: Some(wire),
        } = driver
        {
            let root = self.device.node(wire);
            roots.insert(root);
            let driver = WireDriver::Outpin {
                pin: pin.clone(),
                version: self.version,
            };
            self.drive(root, driver, span);
        }
        if let Driver::Port {
            port,
            wire: Some(wire),
        } = driver
        {
            let root = self.device.node(wire);
            roots.insert(root);
            self.drive(root, WireDriver::Port(port.name.clone()), span);
        }
        for placed in net.pips {
            let Placed { part: pip, span } = placed;
            let (source_wire, destination_wire) = self.device.endpoints(pip);
            let (source, destination) = (
                self.device.node(source_wire),
                self.device.node(destination_wire),
            );
            arcs.push(Arc {
                pip: placed,
                source,
                destination,
            });
            if let Driver::Constant(constant) = driver
                && self.device.tie_off(source_wire) == Some(constant)
            {
                roots.insert(source);
            }
            let driver = WireDriver::Pip {
                pip: self.device.pip_name(pip),
                net: net.name.to_owned(),
                version: self.version,
            };
            let is_only_driver = self.drive(destination, driver, span);
            if let Some(through) = self.device.site_through(pip)
                && let Some(holder) = self.occupancy.sites.get(&through)
            {
                let fault = Fault::ThroughUsedSite {
                    pip: self.device.pip_name(pip),
                    holder: holder.clone(),
                    version: self.version,
                };
                self.faults.report(fault, span);
            }
            let configuration = self.device.configuration(pip).map_err(DeviceError::from);
            if let Some(features) = self.faults.reporting(span, configuration) {
                lines.extend(features.into_iter().map(Line::from));
                if self.bits.is_some() && is_only_driver {
                    for feature in self.device.pip_features(pip) {
                        self.set_bits(feature, &BigUint::from(1u8), span);
                    }
                }
            }
        }
        self.nets.push(RoutedNet {
            net: net.name,
            driver,
            sinks: net.sinks,
            loose_wires: net.loose_wires,
            roots,
            arcs,
            incomplete: net.incomplete,
        });
        lines
    }

    fn lines(&mut self, item: FlatItem<'a>) -> Vec<Line> {
        match item {
            FlatItem::Line(placed) => {
                self.plain_line(placed);
                vec![placed.part.clone()]
            }
            FlatItem::Instance(parts) => (parts.into_iter())
                .map(|part| self.instance_part(part))
                .collect(),
            FlatItem::Net(net) => self.net(net),
        }
    }

    fn joining(&self, node: NodeId, driver: Driver<'_>, reached: &HashSet<NodeId>) -> Vec<PipName> {
        let starts = |source| match driver {
            Driver::Constant(constant) => self.device.tie_off(source) == Some(constant),
            Driver::Pin { .. } | Driver::Port { .. } => false,
        };
        self.device
            .uphill(node)
            .into_iter()
            .filter(|&pip| {
                let (source, _) = self.device.endpoints(pip);
                (starts(source) || reached.contains(&self.device.node(source)))
                    && self.occupancy.is_free(pip)
            })
            .map(|pip| self.device.pip_name(pip))
            .collect()
    }

    /// Reports where the net breaks, but not the PIPs beyond each break.
    fn check_routing(&mut self, route: &RoutedNet<'a>) {
        let reached = reachable(&route.roots, &route.arcs);
        let driven: HashSet<_> = route.arcs.iter().map(|arc| arc.destination).collect();
        let unreached: Vec<_> = (route.arcs.iter())
            .filter(|arc| !reached.contains(&arc.source))
            .collect();
        let breaks: Vec<_> = (unreached.iter().copied())
            .filter(|arc| !driven.contains(&arc.source))
            .collect();
        for arc in if breaks.is_empty() { unreached } else { breaks } {
            let fault = Fault::UnreachedPip {
                net: route.net.to_owned(),
                pip: self.device.pip_name(arc.pip.part),
                version: self.version,
                suggestions: self.joining(arc.source, route.driver, &reached),
            };
            self.faults.report(fault, arc.pip.span);
        }
        for &sink in &route.sinks {
            let wire = self.placement.pin(sink.part, self.device);
            let wire = self.faults.reporting(sink.span, wire);
            if let Some(node) = wire.map(|wire| self.device.node(wire))
                && !reached.contains(&node)
                && !driven.contains(&node)
            {
                let fault = Fault::UnreachedSink {
                    net: route.net.to_owned(),
                    pin: sink.part.clone(),
                    version: self.version,
                    suggestions: self.joining(node, route.driver, &reached),
                };
                self.faults.report(fault, sink.span);
            }
        }
        for &Placed {
            part: (wire, name),
            span,
        } in &route.loose_wires
        {
            let node = self.device.node(wire);
            if !reached.contains(&node) && !driven.contains(&node) {
                let fault = Fault::UnreachedWire {
                    net: route.net.to_owned(),
                    wire: name.clone(),
                    suggestions: self.joining(node, route.driver, &reached),
                };
                self.faults.report(fault, span);
            }
        }
    }

    /// Runs the checks of version `checks`, but not those of the paths. Gives each line of
    /// the FASM to `write`. `ports` has the wires of the ports of copies.
    fn start(
        design: &'a Design,
        ports: &[WireId],
        device: &'d Device,
        checks: Version,
        write: impl FnMut(Line),
    ) -> Self {
        let sources = Sources::of(design);
        let mut compiler = Self {
            device,
            version: design.version(),
            faults: Faults::new(sources),
            placement: Placement::default(),
            words: Words::new(sources),
            annotations: Annotations::default(),
            occupancy: Occupancy::new(device),
            bits: (checks == Version::V2).then(|| Bits::new(sources)),
            nets: Vec::new(),
        };
        compiler.occupancy.reservations =
            Reservations::read(design, ports, device, &mut compiler.faults);
        for item in &design.items {
            if let Item::Instance(instance) = item {
                compiler.place(instance);
            }
        }
        let flat = flatten(design, device, &compiler.placement, &mut compiler.faults);
        compiler.words = flat.words;
        compiler.annotations = flat.annotations;
        let stamp = (design.header.as_ref())
            .filter(|header| header.version == Version::V2)
            .map(|header| part_stamp(&header.part));
        (stamp.into_iter())
            .chain((flat.items.into_iter()).flat_map(|item| compiler.lines(item)))
            .for_each(write);
        compiler.check_high_inputs(&flat.high_inputs);
        compiler
    }

    /// Reports a net that uses one of `inputs`, unless it is a net of `1'b1`. The net of a port may
    /// be part of one.
    fn check_high_inputs(&mut self, inputs: &[HighInput<'_>]) {
        let device = self.device;
        let node = |input: &HighInput<'_>| {
            let wire = device.pin(input.site, input.input);
            device.node(wire.expect("an input of a LUT is a pin of its site"))
        };
        let nodes: HashSet<_> = inputs.iter().map(node).collect();
        if nodes.is_empty() {
            return;
        }
        let mut users: HashMap<NodeId, &str> = HashMap::new();
        for net in &self.nets {
            if matches!(
                net.driver,
                Driver::Constant(Constant::Vcc) | Driver::Port { .. }
            ) {
                continue;
            }
            let sinks = (net.sinks.iter())
                .filter_map(|sink| self.placement.pin(sink.part, device).ok())
                .map(|wire| device.node(wire));
            let used = (net.roots.iter().copied())
                .chain(net.arcs.iter().map(|arc| arc.destination))
                .chain(sinks);
            for node in used.filter(|node| nodes.contains(node)) {
                users.entry(node).or_insert(net.net);
            }
        }
        for high in inputs {
            if let Some(&net) = users.get(&node(high)) {
                let fault = Fault::LutInputNotHigh {
                    site: device.site_name(high.site).to_owned(),
                    lut: high.lut.name.clone(),
                    output: high.lut.output.clone(),
                    input: high.input.to_owned(),
                    net: net.to_owned(),
                };
                self.faults.report(fault, high.lut.span.as_ref());
            }
        }
    }
}

/// The FASM of `design`, with macros written out as [`elaborate`](crate::elaborate) does. The
/// FASM of version 2 starts with an annotation that names the part.
///
/// Fails with every fault, such as an unknown name, a site used twice or a pin that its net
/// does not reach. A macro that nothing places is checked where it is written.
pub fn compile(design: &Design, device: &Device) -> Result<Vec<Line>, DesignError> {
    let mut lines = Vec::new();
    compile_to(design, device, |line| lines.push(line))?;
    Ok(lines)
}

fn compile_to(
    design: &Design,
    device: &Device,
    write: impl FnMut(Line),
) -> Result<(), DesignError> {
    let elaborated = expand(design, device)?;
    check(&elaborated, device, design.version(), write)?.closed()?;
    Ok(())
}

/// The faults that [`compile`] fails with, sorted as in [`DesignError`].
///
/// A design without a header is plain FASM, so it is a fault if it has more than lines.
pub fn diagnose(design: &Design, device: &Device) -> Vec<Diagnostic> {
    let is_plain = design
        .items
        .iter()
        .all(|item| matches!(item, Item::Line(_)));
    if design.header.is_none() && !is_plain {
        return DesignError::from(Fault::NoHeader).diagnostics;
    }
    match compile_to(design, device, drop) {
        Ok(()) => Vec::new(),
        Err(DesignError { diagnostics }) => diagnostics,
    }
}

/// Fails with the faults that [`compile`] finds by the rules of version `checks`, unless they
/// are all gaps. Gives each line of the FASM to `write`.
pub(crate) fn check<'a>(
    elaborated: &'a Elaborated<'a>,
    device: &'a Device,
    checks: Version,
    write: impl FnMut(Line),
) -> Result<Checked<'a>, DesignError> {
    let checked = |design, ports, checks, write: &mut dyn FnMut(Line)| {
        let mut compiler = Compiler::start(design, ports, device, checks, write);
        let nets = std::mem::take(&mut compiler.nets);
        for net in nets.iter().filter(|net| !net.incomplete) {
            compiler.check_routing(net);
        }
        compiler.nets = nets;
        compiler
    };
    let mut write = write;
    let Compiler {
        placement,
        nets,
        occupancy,
        bits,
        faults,
        ..
    } = checked(&elaborated.design, &elaborated.ports, checks, &mut write);
    let of_unplaced = (elaborated.unplaced.iter())
        .flat_map(|source| checked(source, &[], Version::V2, &mut drop).faults.found);
    let open = settled_but_open(faults.found.into_iter().chain(of_unplaced).collect())?;
    Ok(Checked {
        placement,
        nets,
        occupancy,
        bits,
        open,
    })
}

/// What `design` uses of `device`. Its nets may be incomplete, but every other fault
/// fails as [`compile`] fails.
pub fn occupy<'d>(design: &Design, device: &'d Device) -> Result<Occupancy<'d>, DesignError> {
    let elaborated = expand(design, device)?;
    let Elaborated { design, ports, .. } = &elaborated;
    let compiler = Compiler::start(design, ports, device, design.version(), drop);
    let of_unplaced = (elaborated.unplaced.iter()).flat_map(|source| {
        Compiler::start(source, &[], device, Version::V2, drop)
            .faults
            .found
    });
    let found: Vec<Diagnostic> = compiler
        .faults
        .found
        .into_iter()
        .chain(of_unplaced)
        .collect();
    settled_but_open(found)?;
    let mut occupancy = compiler.occupancy;
    for net in &compiler.nets {
        if let Driver::Pin {
            wire: Some(wire), ..
        } = net.driver
        {
            let reached = reachable(&net.roots, &net.arcs);
            occupancy.reached.insert(device.node(wire), reached);
        }
    }
    Ok(occupancy)
}
