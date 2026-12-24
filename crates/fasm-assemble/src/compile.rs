use crate::bits::Bits;
use crate::flat::{
    Annotations, Driver, FlatItem, FlatNet, HighInput, InstancePart, StartWire, flatten,
};
use crate::occupancy::Occupancy;
use crate::placement::{Placed, Placement};
use crate::prepare::prepared;
use crate::prohibit::Prohibited;
use crate::words::{Claim, Words, enabled, feature_bits};
use crate::{NetDriver, PhysicalNet};
use fasm::{Annotation, Line, SetFeature};
use fasm_device::{
    Constant, Device, DeviceError, FeatureId, NodeId, PipId, PipName, SiteId, WireId,
};
use fasm_elaborate::fault::{Code, Faults, Sources, settled, settled_but_open};
use fasm_elaborate::{DesignError, Diagnostic, Fault, WireDriver};
use fasmpp::{Design, Instance, Item, Pin, Span};
use num_bigint::BigUint;
use rustc_hash::FxHashMap;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

/// The annotation that names the part of a FASM file.
pub(crate) const PART_ANNOTATION: &str = "part";

/// A PIP of a net and the nodes at its ends.
pub(crate) struct RoutedPip<'a> {
    pub(crate) pip: Placed<'a, PipId>,
    pub(crate) source: NodeId,
    pub(crate) destination: NodeId,
}

impl<'a> RoutedPip<'a> {
    pub(crate) fn new(pip: Placed<'a, PipId>, device: &Device) -> Self {
        Self {
            pip,
            source: device.source_node(pip.part),
            destination: device.destination_node(pip.part),
        }
    }
}

pub(crate) struct RoutedNet<'a> {
    pub(crate) net: &'a str,
    pub(crate) driver: Driver<'a>,
    pub(crate) sinks: Vec<Placed<'a, &'a Pin>>,
    pub(crate) loose_wires: Vec<StartWire<'a>>,
    /// The wire of the driver, or the tie-offs of the constant, by their nodes.
    pub(crate) roots: FxHashMap<NodeId, WireId>,
    pub(crate) pips: Vec<RoutedPip<'a>>,
    /// Whether a part is a fault or a gap, so that no check of the paths helps.
    incomplete: bool,
}

/// A design without faults other than gaps. It has one net for each net of the design.
pub(crate) struct Checked<'a> {
    pub(crate) placement: Placement<'a>,
    pub(crate) nets: Vec<RoutedNet<'a>>,
    pub(crate) occupancy: Occupancy<'a>,
    pub(crate) bits: Bits<'a>,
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

struct Compiler<'a, 'd> {
    device: &'d Device,
    faults: Faults<'a>,
    placement: Placement<'a>,
    words: Words<'a>,
    annotations: Annotations,
    occupancy: Occupancy<'d>,
    bits: Bits<'a>,
    nets: Vec<RoutedNet<'a>>,
}

/// The line that names the part of the FASM, and is not a feature.
fn part_stamp(part: &str) -> Line {
    Line {
        annotations: vec![Annotation::from_text(PART_ANNOTATION, part)],
        ..Line::default()
    }
}

fn reachable(roots: &FxHashMap<NodeId, WireId>, pips: &[RoutedPip<'_>]) -> HashSet<NodeId> {
    let mut downhill: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    for routed in pips {
        downhill
            .entry(routed.source)
            .or_default()
            .push(routed.destination);
    }
    let mut reached: HashSet<_> = roots.keys().copied().collect();
    let mut pending: Vec<_> = roots.keys().copied().collect();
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
        let found = self.device.site(&instance.site);
        let Some(site) = self.faults.reporting(span, found) else {
            return;
        };
        let actual = self.device.site_type(site);
        if actual != instance.kind {
            let fault = Fault::WrongSiteType {
                site: self.device.site_name(site).to_owned(),
                actual: actual.to_owned(),
                expected: instance.kind.clone(),
            };
            self.faults.report(fault, span);
        }
        if self.placement.add(instance, site) {
            let fault = Fault::PlacedTwice {
                instance: instance.name.clone(),
            };
            self.faults.report(fault, span);
        }
        if let Some(holder) = self.occupancy.sites.get(&site) {
            let fault = Fault::SiteTaken {
                site: instance.site.clone(),
                holder: holder.clone(),
            };
            self.faults.report(fault, span);
        }
        self.occupancy.sites.insert(site, instance.name.clone());
        let user = || format!("cell {}", Code(&instance.name));
        self.check_site(site, user, span);
    }

    /// Reports `site` if it is prohibited.
    fn check_site(&mut self, site: SiteId, user: impl Fn() -> String, span: Option<&Span>) {
        if let Some(prohibition) = self.occupancy.prohibited.of_site(site, self.device) {
            let fault = Fault::ProhibitedSite {
                site: self.device.site_name(site).to_owned(),
                user: user(),
                place: self.faults.sources.place(prohibition.span.as_ref()),
            };
            self.faults.report(fault, span);
        }
    }

    /// Reports `node` and returns true if it is prohibited.
    fn reject_node(&mut self, node: NodeId, net: &str, span: Option<&Span>) -> bool {
        let found = self.occupancy.prohibited.of_node(node, self.device);
        let Some((prohibition, wire)) = found else {
            return false;
        };
        let fault = Fault::ProhibitedWire {
            net: net.to_owned(),
            wire: self.device.wire_name(wire),
            place: self.faults.sources.place(prohibition.span.as_ref()),
        };
        self.faults.report(fault, span);
        true
    }

    /// Reports the first prohibited node of each statement of `net`, each prohibited PIP and each
    /// prohibited site that it passes through.
    fn check_prohibited(&mut self, net: &FlatNet<'a>) {
        let device = self.device;
        let Placed { part: driver, span } = net.driver;
        let mut reported = None;
        if let Driver::Pin {
            wire: Some(wire), ..
        } = driver
            && self.reject_node(device.node(wire), net.name, span)
        {
            reported = Some(span);
        }
        for &Placed { part: pip, span } in &net.pips {
            let (source, destination) = device.endpoints(pip);
            let is_root = driver.ties(source, device);
            for wire in is_root.then_some(source).into_iter().chain([destination]) {
                if reported != Some(span) && self.reject_node(device.node(wire), net.name, span) {
                    reported = Some(span);
                }
            }
            if let Some(prohibition) = self.occupancy.prohibited.of_pip(pip) {
                let fault = Fault::ProhibitedPip {
                    net: net.name.to_owned(),
                    pip: device.pip_name(pip),
                    place: self.faults.sources.place(prohibition.span.as_ref()),
                };
                self.faults.report(fault, span);
            }
            if let Some(site) = device.site_through(pip) {
                self.check_site(site, || format!("PIP {}", device.pip_name(pip)), span);
            }
        }
        for &Placed { part: pin, span } in &net.sinks {
            if reported != Some(span)
                && let Ok(wire) = self.placement.pin(pin, device)
                && self.reject_node(device.node(wire), net.name, span)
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
        let part = feature;
        for fault in (self.bits).set(Placed { part, span }, value, self.device) {
            self.faults.report(fault, span);
        }
    }

    /// The feature of a line, which must agree with the settings and LUT equations.
    fn line_feature(&mut self, feature: &SetFeature, span: Option<&'a Span>) -> Option<FeatureId> {
        let found = self.device.find_feature(feature_bits(feature));
        let found = self.faults.reporting(span, found)?;
        let claim = Claim::line(feature, span);
        let agrees = self.words.check(found, &claim, self.device);
        self.faults.reporting(span, agrees)?;
        Some(found)
    }

    fn set_line_bits(&mut self, id: FeatureId, feature: &SetFeature, span: Option<&'a Span>) {
        self.set_bits(id, &Claim::line(feature, span).value, span);
    }

    fn plain_line(&mut self, Placed { part: line, span }: Placed<'a, &Line>) {
        let Some(feature) = &line.set_feature else {
            return;
        };
        let Some(id) = self.line_feature(feature, span) else {
            return;
        };
        let is_only_driver = self.device.pip_of(id).is_none_or(|pip| {
            let driver = WireDriver::Feature(feature.feature().to_owned());
            self.drive(self.device.destination_node(pip), driver, span)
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
                self.annotated(feature, enabled(self.device.feature_full_name(feature)))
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

    /// `net` with the wire of its driver. Reports a driver without one.
    fn flat_net(&mut self, net: &'a PhysicalNet) -> FlatNet<'a> {
        fn unplaced<T>(part: T) -> Placed<'static, T> {
            Placed { part, span: None }
        }
        let driver = match &net.driver {
            NetDriver::Constant(constant) => Driver::Constant(*constant),
            NetDriver::Pin(pin) => {
                let wire = self.placement.pin(pin, self.device);
                let wire = self.faults.reporting(None, wire);
                Driver::Pin { pin, wire }
            }
        };
        FlatNet {
            name: &net.name,
            driver: unplaced(driver),
            sinks: net.sinks.iter().map(unplaced).collect(),
            pips: net.pips.iter().copied().map(unplaced).collect(),
            loose_wires: Vec::new(),
            incomplete: matches!(driver, Driver::Pin { wire: None, .. }),
        }
    }

    fn net(&mut self, net: FlatNet<'a>) -> Vec<Line> {
        if !self.occupancy.prohibited.is_empty() {
            self.check_prohibited(&net);
        }
        for sink in &net.sinks {
            let wire = self.placement.pin(sink.part, self.device);
            self.faults.reporting(sink.span, wire);
        }
        let mut lines = vec![Line {
            comment: Some(format!(" net {}", net.name)),
            ..Line::default()
        }];
        let mut roots = FxHashMap::default();
        let mut pips = Vec::with_capacity(net.pips.len());
        let Placed { part: driver, span } = net.driver;
        if let Driver::Pin {
            pin,
            wire: Some(wire),
        } = driver
        {
            let root = self.device.node(wire);
            roots.insert(root, wire);
            self.drive(root, WireDriver::Outpin(pin.clone()), span);
        }
        for placed in net.pips {
            let routed = RoutedPip::new(placed, self.device);
            let (source, _) = self.device.endpoints(placed.part);
            if driver.ties(source, self.device) {
                roots.insert(routed.source, source);
            }
            let features = self.pip(&routed, net.name);
            lines.extend(features.into_iter().map(Line::from));
            pips.push(routed);
        }
        self.nets.push(RoutedNet {
            net: net.name,
            driver,
            sinks: net.sinks,
            loose_wires: net.loose_wires,
            roots,
            pips,
            incomplete: net.incomplete,
        });
        lines
    }

    /// Drives the end of `routed` and sets its bits. Returns the features that switch it on.
    fn pip(&mut self, routed: &RoutedPip<'a>, net: &str) -> Vec<SetFeature> {
        let device = self.device;
        let Placed { part: pip, span } = routed.pip;
        let driver = WireDriver::Pip {
            pip: device.pip_name(pip),
            net: net.to_owned(),
        };
        let is_only_driver = self.drive(routed.destination, driver, span);
        if let Some(through) = device.site_through(pip)
            && let Some(holder) = self.occupancy.sites.get(&through)
        {
            let fault = Fault::ThroughUsedSite {
                pip: device.pip_name(pip),
                holder: holder.clone(),
            };
            self.faults.report(fault, span);
        }
        let configuration = device.configuration(pip).map_err(DeviceError::from);
        let Some(features) = self.faults.reporting(span, configuration) else {
            return Vec::new();
        };
        if is_only_driver {
            for fault in self.bits.set_pip(routed.pip, device) {
                self.faults.report(fault, span);
            }
        }
        features.into_iter().map(enabled).collect()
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
        self.device
            .uphill(node)
            .into_iter()
            .filter(|&pip| {
                let (source, _) = self.device.endpoints(pip);
                (driver.ties(source, self.device) || reached.contains(&self.device.node(source)))
                    && self.occupancy.is_free(pip)
            })
            .map(|pip| self.device.pip_name(pip))
            .collect()
    }

    /// Reports where the net breaks, but not the PIPs beyond each break.
    fn check_routing(&mut self, route: &RoutedNet<'a>) {
        let reached = reachable(&route.roots, &route.pips);
        let driven: HashSet<_> = route.pips.iter().map(|routed| routed.destination).collect();
        let unreached: Vec<_> = (route.pips.iter())
            .filter(|routed| !reached.contains(&routed.source))
            .collect();
        let breaks: Vec<_> = (unreached.iter().copied())
            .filter(|routed| !driven.contains(&routed.source))
            .collect();
        for routed in if breaks.is_empty() { unreached } else { breaks } {
            let fault = Fault::UnreachedPip {
                net: route.net.to_owned(),
                pip: self.device.pip_name(routed.pip.part),
                suggestions: self.joining(routed.source, route.driver, &reached),
            };
            self.faults.report(fault, routed.pip.span);
        }
        for &sink in &route.sinks {
            let wire = self.placement.pin(sink.part, self.device).ok();
            if let Some(node) = wire.map(|wire| self.device.node(wire))
                && !reached.contains(&node)
                && !driven.contains(&node)
            {
                let fault = Fault::UnreachedSink {
                    net: route.net.to_owned(),
                    pin: sink.part.clone(),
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

    /// Runs the checks on `design` with `nets`, but not those of the paths. Gives each line of
    /// the FASM to `write`.
    fn start(
        design: &'a Design,
        nets: &'a [PhysicalNet],
        device: &'d Device,
        write: impl FnMut(Line),
    ) -> Self {
        let sources = Sources::of(design);
        let mut compiler = Self {
            device,
            faults: Faults::new(sources),
            placement: Placement::default(),
            words: Words::new(sources),
            annotations: Annotations::default(),
            occupancy: Occupancy::new(device),
            bits: Bits::new(sources),
            nets: Vec::new(),
        };
        compiler.occupancy.prohibited = Prohibited::read(design, device, &mut compiler.faults);
        for item in &design.items {
            if let Item::Instance(instance) = item {
                compiler.place(instance);
            }
        }
        let nets: Vec<_> = (nets.iter())
            .map(|net| FlatItem::Net(compiler.flat_net(net)))
            .collect();
        let flat = flatten(design, device, &compiler.placement, &mut compiler.faults);
        compiler.words = flat.words;
        compiler.annotations = flat.annotations;
        let stamp = (design.header.as_ref()).map(|header| part_stamp(&header.part));
        (stamp.into_iter())
            .chain((flat.items.into_iter().chain(nets)).flat_map(|item| compiler.lines(item)))
            .for_each(write);
        compiler.check_high_inputs(&flat.high_inputs);
        compiler
    }

    /// Reports a net that uses one of `inputs`, unless it is a net of `1'b1`.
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
            if matches!(net.driver, Driver::Constant(Constant::Vcc)) {
                continue;
            }
            let sinks = (net.sinks.iter())
                .filter_map(|sink| self.placement.pin(sink.part, device).ok())
                .map(|wire| device.node(wire));
            let used = (net.roots.keys().copied())
                .chain(net.pips.iter().map(|routed| routed.destination))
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

/// The FASM of `design`. That of a program starts with an annotation that names the part.
///
/// Fails with every fault, such as an unknown name, a site used twice or a pin that its net
/// does not reach.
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
    let design = prepared(design, device)?;
    check(&design, device, write)?.closed()?;
    Ok(())
}

/// The faults that [`compile`] fails with, sorted as in [`DesignError`].
pub fn diagnose(design: &Design, device: &Device) -> Vec<Diagnostic> {
    match compile_to(design, device, drop) {
        Ok(()) => Vec::new(),
        Err(DesignError { diagnostics }) => diagnostics,
    }
}

/// Gives each line of the FASM of the prepared `design` to `write`. Fails with the faults that
/// [`compile`] finds, unless they are all gaps.
pub(crate) fn check<'a>(
    design: &'a Design,
    device: &'a Device,
    write: impl FnMut(Line),
) -> Result<Checked<'a>, DesignError> {
    check_nets(design, &[], device, write)
}

/// [`check`] for a `design` that has `nets` too.
pub(crate) fn check_nets<'a>(
    design: &'a Design,
    nets: &'a [PhysicalNet],
    device: &'a Device,
    write: impl FnMut(Line),
) -> Result<Checked<'a>, DesignError> {
    let mut compiler = Compiler::start(design, nets, device, write);
    let nets = std::mem::take(&mut compiler.nets);
    for net in nets.iter().filter(|net| !net.incomplete) {
        compiler.check_routing(net);
    }
    let Compiler {
        placement,
        occupancy,
        bits,
        faults,
        ..
    } = compiler;
    let open = settled_but_open(faults.found)?;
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
    let design = prepared(design, device)?;
    let compiler = Compiler::start(&design, &[], device, drop);
    settled_but_open(compiler.faults.found)?;
    let mut occupancy = compiler.occupancy;
    for net in &compiler.nets {
        if let Driver::Pin {
            wire: Some(wire), ..
        } = net.driver
        {
            let reached = reachable(&net.roots, &net.pips);
            occupancy.reached.insert(device.node(wire), reached);
        }
    }
    Ok(occupancy)
}
