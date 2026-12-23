use crate::device::FeatureId;
use crate::fault::{Faults, Sources};
use crate::route_reader::{Blocked, Hop, Position, hidden_through, read_step, way_in};
use crate::words::{Claim, Words, table};
use crate::{Constant, Device, DeviceError, Fault, PipId, SettingKind, SiteId, WireId};
use fasm::{
    Annotation, Design, Instance, InstanceStatement, Item, Line, Link, Lut, Net, NetStatement,
    NetStatementKind, Pin, PipName, Place, Port, PortPlace, Route, RouteStart, Setting,
    SettingValue, Span, Step, Version, WireName,
};
use num_bigint::BigUint;
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::iter;

/// A part of a design and the statement that it came from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Placed<'a, T> {
    pub(crate) part: T,
    pub(crate) span: Option<&'a Span>,
}

/// The sites of the instances of a design.
#[derive(Debug, Default)]
pub(crate) struct Placement<'a>(HashMap<&'a str, SiteId>);

impl<'a> Placement<'a> {
    /// Returns whether another instance has the same name.
    pub(crate) fn add(&mut self, instance: &'a Instance, site: SiteId) -> bool {
        self.0.insert(&instance.name, site).is_some()
    }

    pub(crate) fn site(&self, instance: &str) -> Option<SiteId> {
        self.0.get(instance).copied()
    }

    pub(crate) fn pin(&self, pin: &Pin, device: &Device) -> Result<WireId, Box<Fault>> {
        let Some(site) = self.site(&pin.instance) else {
            return Err(Fault::UnknownInstance {
                name: pin.instance.clone(),
            }
            .into());
        };
        Ok(device.pin(site, &pin.name)?)
    }
}

/// A design where each net lists its PIPs, and each instance its features.
pub(crate) struct FlatDesign<'a> {
    pub(crate) items: Vec<FlatItem<'a>>,
    pub(crate) words: Words<'a>,
    pub(crate) high_inputs: Vec<HighInput<'a>>,
    pub(crate) annotations: Annotations,
}

/// The annotations of all settings and equations that give each feature.
pub(crate) type Annotations = FxHashMap<FeatureId, Vec<Annotation>>;

/// An input of a LUT that must be high for one of its equations to hold.
pub(crate) struct HighInput<'a> {
    pub(crate) lut: &'a Lut,
    pub(crate) site: SiteId,
    pub(crate) input: &'a str,
}

pub(crate) enum FlatItem<'a> {
    Line(Placed<'a, &'a Line>),
    Instance(Vec<Placed<'a, InstancePart<'a>>>),
    Net(FlatNet<'a>),
}

/// What an instance sets.
pub(crate) enum InstancePart<'a> {
    /// A line of FASM that names its feature in full.
    Line(Cow<'a, Line>),
    Feature(FeatureId),
    /// A feature whose value is in [`FlatDesign::words`].
    Word(FeatureId),
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Driver<'a> {
    /// `wire` is `None` for a pin that is already a fault.
    Pin {
        pin: &'a Pin,
        wire: Option<WireId>,
    },
    Constant(Constant),
    /// The nets outside a macro, which is checked on its own. `wire` is `None` for a port that
    /// is already a fault.
    Port {
        port: &'a Port,
        wire: Option<WireId>,
    },
}

pub(crate) struct FlatNet<'a> {
    pub(crate) name: &'a str,
    pub(crate) driver: Placed<'a, Driver<'a>>,
    pub(crate) sinks: Vec<Placed<'a, &'a Pin>>,
    pub(crate) pips: Vec<Placed<'a, PipId>>,
    /// The start wires of routes that have neither a PIP nor a sink.
    pub(crate) loose_wires: Vec<StartWire<'a>>,
    /// Whether a gap or a fault in version 2 left out a part, so that no check of the paths
    /// helps.
    pub(crate) incomplete: bool,
}

/// The wire that starts a route, and its name in the text.
pub(crate) type StartWire<'a> = Placed<'a, (WireId, &'a WireName)>;

/// Turns routes into PIPs, and settings and LUT equations into features. A statement with a
/// fault is reported and left out.
pub(crate) fn flatten<'a>(
    design: &'a Design,
    device: &'a Device,
    placement: &Placement<'a>,
    faults: &mut Faults<'a>,
) -> FlatDesign<'a> {
    let sources = Sources::of(design);
    let mut flattener = Flattener {
        device,
        placement,
        version: design.version(),
        faults,
        sources,
        words: Words::new(sources),
        features: HashSet::new(),
        high_inputs: Vec::new(),
        annotations: Annotations::default(),
    };
    let items = (design.items.iter())
        .filter_map(|item| flattener.item(item))
        .collect();
    FlatDesign {
        items,
        words: flattener.words,
        high_inputs: flattener.high_inputs,
        annotations: flattener.annotations,
    }
}

struct Flattener<'a, 'f> {
    device: &'a Device,
    placement: &'f Placement<'a>,
    version: Version,
    faults: &'f mut Faults<'a>,
    sources: Sources<'a>,
    words: Words<'a>,
    /// The features that a setting gives. One that two instances share is written once.
    features: HashSet<FeatureId>,
    high_inputs: Vec<HighInput<'a>>,
    annotations: Annotations,
}

/// What a LUT equation gives to the word of its LUT.
struct Equation<'a> {
    lut: &'a Lut,
    feature: FeatureId,
    claim: Claim<'a>,
}

/// The PIPs and sinks that the statements of a net give.
struct NetParts<'a> {
    sinks: Vec<Placed<'a, &'a Pin>>,
    pips: Vec<Placed<'a, PipId>>,
    known: HashSet<PipId>,
    starts: Vec<StartWire<'a>>,
    loose_wires: Vec<StartWire<'a>>,
    /// The gaps of the last route.
    gaps: Vec<Fault>,
}

impl<'a> NetParts<'a> {
    /// Adds `pip` unless another statement gave it.
    fn add(&mut self, pip: PipId, span: Option<&'a Span>) {
        if self.known.insert(pip) {
            self.pips.push(Placed { part: pip, span });
        }
    }
}

const CHECKED: &str = "the names of a route without faults are known";
pub(crate) const ELABORATED: &str =
    "an elaborated design has no macros, and each instance has one site and each path one end";

/// The site of an instance of an elaborated design.
pub(crate) fn site_of(instance: &Instance) -> &str {
    match &instance.place {
        Place::Site(site) => site,
        Place::Sites(_) | Place::Steps(_) => unreachable!("{ELABORATED}"),
    }
}

fn wire(device: &Device, tile: &str, wire: &str) -> Result<WireId, DeviceError> {
    device.wire(device.tile(tile)?, wire)
}

/// The step of a route with its names found in the device. A wire step moves `tile`.
pub(crate) fn read_hop<'a>(
    device: &Device,
    placement: &Placement<'_>,
    step: &'a Step,
    tile: &mut Option<&'a str>,
) -> Result<Hop, Box<Fault>> {
    Ok(match step {
        Step::Ends(_) => unreachable!("{ELABORATED}"),
        Step::Pin(pin) => Hop::Pin(placement.pin(pin, device)?),
        Step::Wire { tile: named, wire } => {
            *tile = named.as_deref().or(*tile);
            let Some(tile) = *tile else {
                return Err(Fault::StepWithoutTile { wire: wire.clone() }.into());
            };
            Hop::Wire(self::wire(device, tile, wire)?)
        }
        Step::Through { site, entry, exit } => {
            let site = device.site(site)?;
            let from = device.pin(site, entry)?;
            let to = device.pin(site, exit)?;
            let pip =
                (device.pip(from, to).ok()).filter(|&pip| device.site_through(pip) == Some(site));
            Hop::Through(pip.ok_or_else(|| Fault::NoPathThrough {
                through: crate::Through {
                    site: device.site_name(site).to_owned(),
                    entry: entry.clone(),
                    exit: exit.clone(),
                },
                known: device.paths_through(site),
            })?)
        }
    })
}

/// The wires where a route is before and after each of its hops, or the constant at its start.
/// The route has no faults.
pub(crate) fn way_points(
    device: &Device,
    placement: &Placement<'_>,
    route: &Route,
) -> (Position, Vec<Hop>) {
    let (start, mut tile) = match &route.start {
        RouteStart::Pin(pin) => {
            let wire = placement.pin(pin, device).expect(CHECKED);
            (Position::Wire(wire), None)
        }
        RouteStart::Constant(constant) => (Position::Constant(*constant), None),
        RouteStart::Wire(name) => {
            let wire = wire(device, &name.tile, &name.wire).expect(CHECKED);
            (Position::Wire(wire), Some(name.tile.as_str()))
        }
    };
    let hops = (route.hops.iter())
        .map(|hop| read_hop(device, placement, &hop.step, &mut tile).expect(CHECKED));
    (start, hops.collect())
}

/// The names of the start of a route, for a fault.
pub(crate) fn start_name(start: &RouteStart) -> String {
    match start {
        RouteStart::Pin(pin) => pin.to_string(),
        RouteStart::Wire(wire) => wire.to_string(),
        RouteStart::Constant(constant) => constant.to_string(),
    }
}

/// The names of a step, for a fault.
pub(crate) fn step_name(step: &Step, tile: Option<&str>) -> String {
    match step {
        Step::Pin(pin) => pin.to_string(),
        Step::Wire { wire, .. } => format!("{}/{wire}", tile.unwrap_or_default()),
        Step::Through { site, entry, .. } => format!("{site} {entry}"),
        Step::Ends(_) => step.to_string(),
    }
}

/// The names of a step as the start of the next one, for a fault.
pub(crate) fn exit_name(step: &Step, tile: Option<&str>) -> String {
    match step {
        Step::Through { site, exit, .. } => format!("{site} {exit}"),
        step => step_name(step, tile),
    }
}

impl<'a> Flattener<'a, '_> {
    fn item(&mut self, item: &'a Item) -> Option<FlatItem<'a>> {
        match item {
            Item::Line(statement) => Some(FlatItem::Line(Placed {
                part: &statement.line,
                span: statement.span.as_ref(),
            })),
            Item::Instance(instance) => self.instance(instance).map(FlatItem::Instance),
            Item::Net(net) => self.net(net).map(FlatItem::Net),
            Item::Reserve(reserve) => {
                self.has("reserve", reserve.span.as_ref());
                None
            }
            Item::Prohibit(prohibit) => {
                self.has("prohibit(...)", prohibit.span.as_ref());
                None
            }
            Item::Import(_) | Item::Macro(_) => {
                unreachable!("{ELABORATED}")
            }
        }
    }

    /// Whether the version of the design has `statement`. Reports a fault if not.
    fn has(&mut self, statement: &'static str, span: Option<&Span>) -> bool {
        if self.version == Version::V1 {
            self.faults.report(Fault::NeedsVersion2 { statement }, span);
        }
        self.version == Version::V2
    }

    fn instance(&mut self, instance: &'a Instance) -> Option<Vec<Placed<'a, InstancePart<'a>>>> {
        let site = self.placement.site(&instance.name)?;
        let mut parts = Vec::with_capacity(instance.statements.len());
        let mut settings: HashMap<&str, &Setting> = HashMap::new();
        let mut equations = self.equations(instance, site).into_iter().peekable();
        for statement in &instance.statements {
            match statement {
                InstanceStatement::Line(statement) => {
                    let span = statement.span.as_ref().or(instance.span.as_ref());
                    let line = self.full_line(&statement.line, site);
                    if let Some(line) = self.faults.reporting(span, line) {
                        let part = InstancePart::Line(line);
                        parts.push(Placed { part, span });
                    }
                }
                InstanceStatement::Setting(setting) => {
                    let span = setting.span.as_ref();
                    if !self.has("SETTING: VALUE", span) {
                        continue;
                    }
                    let other = settings.entry(&setting.name).or_insert(setting);
                    if !same_value(&setting.value, &other.value) {
                        let fault = Fault::SettingTwice {
                            instance: instance.name.clone(),
                            setting: setting.name.clone(),
                            value: setting.value.clone(),
                            other: other.value.clone(),
                            other_place: (other.span.as_ref())
                                .map(|span| self.sources.locate(span)),
                        };
                        self.faults.report(fault, span);
                        continue;
                    }
                    let found = self.setting(setting, site);
                    let found = self.faults.reporting(span, found).unwrap_or_default();
                    parts.extend(found.into_iter().map(|part| Placed { part, span }));
                }
                InstanceStatement::Lut(lut) => {
                    let is_equation = |equation: &Equation<'_>| std::ptr::eq(equation.lut, lut);
                    let Some(Equation { feature, claim, .. }) = equations.next_if(is_equation)
                    else {
                        continue;
                    };
                    let span = lut.span.as_ref();
                    let is_first = self.words.add(feature, claim, None, self.device);
                    if self.faults.reporting(span, is_first) == Some(true) {
                        let part = InstancePart::Word(feature);
                        parts.push(Placed { part, span });
                    }
                    self.annotate(feature, &lut.annotations);
                }
            }
        }
        Some(parts)
    }

    /// `line` with the full name of its feature, which it calls by its name in `site`.
    fn full_line(&self, line: &'a Line, site: SiteId) -> Result<Cow<'a, Line>, DeviceError> {
        let Some(feature) = &line.set_feature else {
            return Ok(Cow::Borrowed(line));
        };
        let name = self.device.site_feature(site, feature.feature())?;
        Ok(Cow::Owned(Line {
            set_feature: Some(feature.renamed(name)),
            ..line.clone()
        }))
    }

    fn setting(
        &mut self,
        setting: &'a Setting,
        site: SiteId,
    ) -> Result<Vec<InstancePart<'a>>, Box<Fault>> {
        let device = self.device;
        let site_name = || device.site_name(site).to_owned();
        let found = device.setting(site, &setting.name)?;
        match (&found.value, &setting.value) {
            (SettingKind::Options(options), value) => {
                let named = |(name, _): &&(String, _)| matches!(value, SettingValue::Option(option) if option == name);
                let Some((_, features)) = options.iter().find(named) else {
                    let known = options.iter().map(|(name, _)| name.clone());
                    return Err(Fault::UnknownOption {
                        site: site_name(),
                        setting: setting.name.clone(),
                        option: value.clone(),
                        known: known.map(SettingValue::Option).collect(),
                    }
                    .into());
                };
                let mut parts = Vec::with_capacity(features.len());
                for &index in features {
                    let feature = device.site_feature_id(site, index);
                    self.annotate(feature, &setting.annotations);
                    if self.features.insert(feature) {
                        parts.push(InstancePart::Feature(feature));
                    }
                }
                Ok(parts)
            }
            (&SettingKind::Word(index), value) => {
                let feature = device.site_feature_id(site, index);
                let width = device.feature_data(feature).width;
                let number = match value {
                    SettingValue::Number(number) => number,
                    SettingValue::Option(_) => {
                        return Err(Fault::OptionForNumber {
                            site: site_name(),
                            setting: setting.name.clone(),
                            option: value.clone(),
                            width,
                        }
                        .into());
                    }
                };
                let bits = number.value().bits.bits();
                if bits.max(number.width().unwrap_or(0)) > width.into() {
                    return Err(Fault::NumberTooWide {
                        site: site_name(),
                        setting: setting.name.clone(),
                        value: value.clone(),
                        width,
                    }
                    .into());
                }
                let number = number.value();
                let claim = Claim::setting(&setting.name, number, width, setting.span.as_ref());
                let is_first = (self.words).add(feature, claim, Some(number.format), device)?;
                self.annotate(feature, &setting.annotations);
                Ok(is_first
                    .then_some(InstancePart::Word(feature))
                    .into_iter()
                    .collect())
            }
        }
    }

    /// Adds `annotations` to those of `feature`, each once.
    fn annotate(&mut self, feature: FeatureId, annotations: &[Annotation]) {
        for annotation in annotations {
            let known = self.annotations.entry(feature).or_default();
            if !known.contains(annotation) {
                known.push(annotation.clone());
            }
        }
    }

    /// The equations of `instance` that have no fault. One that does not depend on an input
    /// leaves the entries where it is low to the output that has only those.
    fn equations(&mut self, instance: &'a Instance, site: SiteId) -> Vec<Equation<'a>> {
        let luts = (instance.statements.iter()).filter_map(|statement| match statement {
            InstanceStatement::Lut(lut) => Some(lut),
            InstanceStatement::Line(_) | InstanceStatement::Setting(_) => None,
        });
        let mut equations: Vec<_> = luts.filter_map(|lut| self.equation(lut, site)).collect();
        let mut left = vec![BigUint::ZERO; equations.len()];
        for (Equation { lut, claim, .. }, left) in iter::zip(&equations, &mut left) {
            let mut high = Vec::new();
            for Equation { claim: other, .. } in &equations {
                let Some(inputs) = claim.inputs_above(other) else {
                    continue;
                };
                *left |= &other.given;
                if claim.first_difference(other).is_some() {
                    high.extend(inputs);
                }
            }
            high.sort_unstable();
            high.dedup();
            let high = high.into_iter().map(|input| HighInput { lut, site, input });
            self.high_inputs.extend(high);
        }
        for (Equation { claim, .. }, left) in iter::zip(&mut equations, &left) {
            claim.leave(left);
        }
        equations
    }

    fn equation(&mut self, lut: &'a Lut, site: SiteId) -> Option<Equation<'a>> {
        let device = self.device;
        let span = lut.span.as_ref();
        if !self.has("LUT.OUTPUT = FUNCTION", span) {
            return None;
        }
        let found = self.faults.reporting(span, device.lut(site, &lut.name))?;
        let output = (found.outputs.iter()).find(|output| output.name == lut.output);
        let output = output.ok_or_else(|| Fault::UnknownLutOutput {
            site: device.site_name(site).to_owned(),
            lut: lut.name.clone(),
            output: lut.output.clone(),
            known: (found.outputs.iter())
                .map(|output| output.name.clone())
                .collect(),
        });
        let output = self.faults.reporting(span, output)?;
        let table = match table(&lut.function, &output.inputs) {
            Ok(table) => table,
            Err(unknown) => {
                for input in unknown {
                    let fault = Fault::UnknownLutInput {
                        site: device.site_name(site).to_owned(),
                        lut: lut.name.clone(),
                        output: lut.output.clone(),
                        input: input.to_owned(),
                        known: output.inputs.clone(),
                    };
                    self.faults.report(fault, span);
                }
                return None;
            }
        };
        Some(Equation {
            lut,
            feature: device.site_feature_id(site, found.init),
            claim: Claim::equation(&lut.name, output, table, span),
        })
    }

    fn net(&mut self, net: &'a Net) -> Option<FlatNet<'a>> {
        for statement in &net.statements {
            if let Some(NetStatementKind::Route(_)) = &statement.kind {
                let span = statement.span.as_ref();
                self.has("START -> STEP", span);
            }
        }
        let driver = self.driver(net)?;
        let mut parts = NetParts {
            sinks: Vec::new(),
            pips: Vec::with_capacity(net.statements.len()),
            known: HashSet::new(),
            starts: Vec::new(),
            loose_wires: Vec::new(),
            gaps: Vec::new(),
        };
        let start = match driver.part {
            Driver::Pin { wire, .. } | Driver::Port { wire, .. } => wire.map(Position::Wire),
            Driver::Constant(constant) => Some(Position::Constant(constant)),
        };
        let mut incomplete = self.version == Version::V2 && start.is_none();
        for statement in &net.statements {
            let span = statement.span.as_ref();
            match &statement.kind {
                None | Some(NetStatementKind::Outpin(_)) => {}
                Some(NetStatementKind::Inpin(pin)) => parts.sinks.push(Placed { part: pin, span }),
                Some(NetStatementKind::Pip(name)) => {
                    let pip = self.pip(name);
                    let Some(pip) = self.faults.reporting(span, pip) else {
                        continue;
                    };
                    match self.version {
                        Version::V1 => parts.pips.push(Placed { part: pip, span }),
                        Version::V2 => {
                            self.reject_hidden_through(&[pip], span);
                            parts.add(pip, span);
                        }
                    }
                }
                Some(NetStatementKind::Route(_)) if self.version == Version::V1 => {}
                Some(NetStatementKind::Route(route)) => {
                    let read = self.route(route, start, span, &mut parts);
                    let gaps = std::mem::take(&mut parts.gaps);
                    incomplete |= !gaps.is_empty();
                    for gap in gaps {
                        self.faults.report(gap, span);
                    }
                    incomplete |= self.faults.reporting(span, read).is_none();
                }
            }
        }
        self.join_starts(&mut parts, driver.part);
        Some(FlatNet {
            name: &net.name,
            driver,
            loose_wires: parts.loose_wires,
            sinks: parts.sinks,
            pips: parts.pips,
            incomplete,
        })
    }

    /// The one driver of `net`. In version 2 the start of a route names it too, but its place is
    /// that of an `outpin` if there is one.
    fn driver(&mut self, net: &'a Net) -> Option<Placed<'a, Driver<'a>>> {
        let span = net.span.as_ref();
        let constant = net
            .constant
            .map(|constant| (DriverName::Constant(constant), span));
        let is_outpin =
            |statement: &&NetStatement| matches!(statement.kind, Some(NetStatementKind::Outpin(_)));
        let outpins = net.statements.iter().filter(is_outpin);
        let others = (net.statements.iter()).filter(|statement| !is_outpin(statement));
        let named = outpins.chain(others).filter_map(|statement| {
            let name = match &statement.kind {
                Some(NetStatementKind::Outpin(pin)) => DriverName::Pin(pin),
                Some(NetStatementKind::Route(route)) if self.version == Version::V2 => {
                    match &route.start {
                        RouteStart::Pin(pin) => DriverName::Pin(pin),
                        RouteStart::Constant(constant) => DriverName::Constant(*constant),
                        RouteStart::Wire(_) => return None,
                    }
                }
                _ => return None,
            };
            Some((name, statement.span.as_ref()))
        });
        let mut drivers: Vec<(DriverName<'a>, _)> = Vec::new();
        for (name, span) in constant.into_iter().chain(named) {
            let is_new = drivers.iter().all(|(other, _)| *other != name);
            if self.version == Version::V1 || is_new {
                drivers.push((name, span));
            }
        }
        if let (Some(port), []) = (&net.port, drivers.as_slice()) {
            let wire = match &port.at {
                PortPlace::Wire(name) => {
                    wire(self.device, &name.tile, &name.wire).map_err(Box::from)
                }
                PortPlace::Pin(pin) => self.placement.pin(pin, self.device),
            };
            let wire = self.faults.reporting(span, wire);
            let part = Driver::Port { port, wire };
            return Some(Placed { part, span });
        }
        let &[(name, driver_span)] = drivers.as_slice() else {
            let has = |constant| {
                (drivers.iter()).any(|(name, _)| *name == DriverName::Constant(constant))
            };
            let fault = match has(Constant::Gnd) && has(Constant::Vcc) {
                true => Fault::TwoConstants(net.name.clone()),
                false => Fault::NotOneDriver {
                    net: net.name.clone(),
                    drivers: drivers.len(),
                },
            };
            self.faults.report(fault, span);
            return None;
        };
        let part = match name {
            DriverName::Constant(constant) => Driver::Constant(constant),
            DriverName::Pin(pin) => {
                let wire = self.placement.pin(pin, self.device);
                let wire = self.faults.reporting(driver_span, wire);
                Driver::Pin { pin, wire }
            }
        };
        Some(Placed {
            part,
            span: driver_span,
        })
    }

    fn pip(&self, name: &PipName) -> Result<PipId, DeviceError> {
        let tile = self.device.tile(&name.tile)?;
        let source = self.device.wire(tile, &name.source)?;
        let destination = self.device.wire(tile, &name.destination)?;
        self.device.pip(source, destination)
    }

    fn hidden_through(&self, pip: PipId) -> Fault {
        Fault::HiddenThrough {
            pip: self.device.pip_name(pip),
            through: (self.device.path_through(pip)).expect("the PIP passes through a site"),
        }
    }

    fn reject_hidden_through(&mut self, pips: &[PipId], span: Option<&Span>) {
        if let Some(pip) = hidden_through(self.device, pips) {
            let fault = self.hidden_through(pip);
            self.faults.report(fault, span);
        }
    }

    /// Adds the PIPs and sinks of `route` up to its first fault. A pin or a constant at its
    /// start is the driver of the net, which is at `driver`.
    fn route(
        &self,
        route: &'a Route,
        driver: Option<Position>,
        span: Option<&'a Span>,
        net: &mut NetParts<'a>,
    ) -> Result<(), Box<Fault>> {
        let (start, mut tile) = match &route.start {
            RouteStart::Pin(_) | RouteStart::Constant(_) => (None, None),
            RouteStart::Wire(name) => {
                let part = (wire(self.device, &name.tile, &name.wire)?, name);
                (Some(Placed { part, span }), Some(name.tile.as_str()))
            }
        };
        net.starts.extend(start);
        let position = start.map(|start| Position::Wire(start.part.0));
        let Some(mut position) = position.or(driver) else {
            return Ok(());
        };
        let mut is_loose = true;
        let mut from = None;
        for fasm::Hop { link, step } in &route.hops {
            let hop = read_hop(self.device, self.placement, step, &mut tile)?;
            let before = from.replace((step, tile));
            if *link == Link::Gap && !position.is_at(hop.entry(self.device), self.device) {
                let from = before.map_or_else(
                    || start_name(&route.start),
                    |(step, tile)| exit_name(step, tile),
                );
                let to = step_name(step, tile);
                net.gaps.push(Fault::OpenGap { from, to });
                position = Position::Wire(hop.entry(self.device));
            }
            let reached = read_step(self.device, position, hop)
                .map_err(|blocked| self.blocked(blocked, position, step_name(step, tile)))?;
            is_loose &= reached.pips.is_empty();
            for pip in reached.pips {
                net.add(pip, span);
            }
            if let Step::Pin(pin) = step {
                is_loose = false;
                net.sinks.push(Placed { part: pin, span });
            }
            position = reached.position;
        }
        net.loose_wires.extend(start.filter(|_| is_loose));
        Ok(())
    }

    fn blocked(&self, blocked: Blocked, from: Position, to: String) -> Fault {
        let from = match from {
            Position::Wire(wire) => self.device.wire_name(wire).to_string(),
            Position::Constant(constant) => constant.to_string(),
        };
        let names = |pips: Vec<PipId>| {
            (pips.into_iter())
                .map(|pip| self.device.pip_name(pip))
                .collect()
        };
        match blocked {
            Blocked::NoPip { drivers } => Fault::NoPipForStep {
                from,
                to,
                drivers: names(drivers),
            },
            Blocked::SeveralPips(pips) => Fault::SeveralPipsForStep {
                from,
                to,
                candidates: names(pips),
            },
            Blocked::HiddenThrough(pip) => self.hidden_through(pip),
        }
    }

    /// Joins each start that no PIP of the net drives to the rest of the net.
    fn join_starts(&mut self, net: &mut NetParts<'a>, driver: Driver<'a>) {
        let device = self.device;
        let destination = |pip| device.node(device.endpoints(pip).1);
        let mut driven: HashSet<_> = net.pips.iter().map(|pip| destination(pip.part)).collect();
        if let Driver::Pin { wire, .. } | Driver::Port { wire, .. } = driver {
            driven.extend(wire.map(|wire| device.node(wire)));
        }
        let ties = |wire| match driver {
            Driver::Constant(constant) => device.tie_off(wire) == Some(constant),
            Driver::Pin { .. } | Driver::Port { .. } => false,
        };
        for Placed { part, span } in std::mem::take(&mut net.starts) {
            let is_reached = |wire| ties(wire) || driven.contains(&device.node(wire));
            for pip in way_in(device, part.0, is_reached).into_iter().flatten() {
                driven.insert(destination(pip));
                self.reject_hidden_through(&[pip], span);
                net.add(pip, span);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DriverName<'a> {
    Pin(&'a Pin),
    Constant(Constant),
}

/// `8'h0F` and `15` are the same value.
pub(crate) fn same_value(left: &SettingValue, right: &SettingValue) -> bool {
    match (left, right) {
        (SettingValue::Number(left), SettingValue::Number(right)) => {
            left.value().bits == right.value().bits
        }
        _ => left == right,
    }
}
