use crate::{Device, DeviceError, NodeId, PipId, Repr, SiteId, Target};
use fasm::{
    Constant, Design, Instance, InstanceStatement, Item, Line, Net, NetStatementKind, Pin, PipName,
    Span, Version,
};
use std::collections::{HashMap, HashSet};
use std::fmt::{self, Display, Formatter};
use thiserror::Error;

/// What drives a wire in a design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireDriver {
    /// A plain FASM line that switches on a PIP.
    Feature(String),
    Outpin {
        instance: String,
        pin: String,
    },
    Pip {
        pip: PipName,
        net: String,
    },
}

impl Display for WireDriver {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Feature(feature) => f.write_str(feature),
            Self::Outpin { instance, pin } => write!(f, "outpin \"{instance}\" {pin}"),
            Self::Pip { pip, net } => write!(f, "PIP {pip} of net {}", Repr(net)),
        }
    }
}

fn served(parts: &[String]) -> String {
    match parts {
        [part] => format!("is {part}"),
        _ => format!("serves {}", parts.join(", ")),
    }
}

/// One fault in a design. The text matches fasm-toolkit's Python messages.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Fault {
    #[error(
        "FASM++ {} does not compile yet. Write the design as FASM++ {}, with `outpin`, `inpin` \
         and `pip` in nets and FASM features in instances",
        Version::V2,
        Version::V1
    )]
    UnsupportedVersion,
    #[error("the design targets {design}, but the device {}", served(.parts))]
    WrongPart { design: String, parts: Vec<String> },
    #[error(transparent)]
    Device(#[from] DeviceError),
    #[error("site {site} is a {actual}, not a {expected}")]
    WrongSiteType {
        site: String,
        actual: String,
        expected: String,
    },
    #[error("instance {} is placed twice", Repr(.instance))]
    PlacedTwice { instance: String },
    #[error("site {site} already holds {}", Repr(.holder))]
    SiteTaken { site: String, holder: String },
    #[error(
        "net {} has {drivers} drivers. Give it one outpin, or make it a gnd or vcc net",
        Repr(.net)
    )]
    NotOneDriver { net: String, drivers: usize },
    #[error("{driver} drives a wire that {other} already drives")]
    SecondDriver {
        driver: WireDriver,
        other: WireDriver,
    },
    #[error("no instance is called {}", Repr(.name))]
    UnknownInstance { name: String },
    #[error("PIP {pip} passes through the site of {}", Repr(.holder))]
    ThroughUsedSite { pip: PipName, holder: String },
    #[error("net {} does not reach PIP {pip}", Repr(.net))]
    UnreachedPip {
        net: String,
        pip: PipName,
        suggestions: Vec<PipName>,
    },
    #[error("net {} does not reach inpin \"{instance}\" {pin}", Repr(.net))]
    UnreachedSink {
        net: String,
        instance: String,
        pin: String,
        suggestions: Vec<PipName>,
    },
}

impl Fault {
    /// The PIPs that each join the net at this fault.
    pub fn suggestions(&self) -> &[PipName] {
        match self {
            Self::UnreachedPip { suggestions, .. } | Self::UnreachedSink { suggestions, .. } => {
                suggestions
            }
            _ => &[],
        }
    }
}

/// A fault and the statement it is about. `span` is `None` when only a feature is
/// known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub fault: Fault,
    pub span: Option<Span>,
}

impl Diagnostic {
    pub fn line(&self) -> Option<usize> {
        self.span.as_ref().map(|span| span.line)
    }
}

/// The fault, then the PIPs that would join its net.
impl Display for Diagnostic {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.fault)?;
        if let Some((first, rest)) = self.fault.suggestions().split_first() {
            write!(f, ". To connect it, add pip {first}")?;
            for pip in rest {
                write!(f, " or pip {pip}")?;
            }
        }
        Ok(())
    }
}

/// Every fault found in a design, sorted by line. Faults without a line come first.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub struct DesignError {
    pub diagnostics: Vec<Diagnostic>,
}

impl Display for DesignError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (index, diagnostic) in self.diagnostics.iter().enumerate() {
            if index > 0 {
                f.write_str("\n")?;
            }
            match diagnostic.line() {
                Some(line) => write!(f, "line {line}: {diagnostic}")?,
                None => write!(f, "{diagnostic}")?,
            }
        }
        Ok(())
    }
}

/// What a design uses of a device. A new one is empty.
///
/// `drivers` and `sites` name the user of each node and site. `reached` holds the
/// nodes of each net by the node of its outpin.
pub struct Occupancy<'d> {
    pub device: &'d Device,
    pub drivers: HashMap<NodeId, WireDriver>,
    pub sites: HashMap<SiteId, String>,
    pub reached: HashMap<NodeId, HashSet<NodeId>>,
}

impl<'d> Occupancy<'d> {
    pub fn new(device: &'d Device) -> Self {
        Self {
            device,
            drivers: HashMap::new(),
            sites: HashMap::new(),
            reached: HashMap::new(),
        }
    }

    /// Whether a net could add `pip` without a new fault.
    pub fn is_free(&self, pip: PipId) -> bool {
        let (_, destination) = self.device.endpoints(pip);
        if self.drivers.contains_key(&self.device.node(destination)) {
            return false;
        }
        let through = self.device.site_through(pip);
        if through.is_some_and(|site| self.sites.contains_key(&site)) {
            return false;
        }
        self.device.configuration(pip).is_ok()
    }
}

#[derive(Clone, Copy)]
struct Placed<'a, T> {
    part: T,
    span: Option<&'a Span>,
}

#[derive(Clone, Copy)]
enum Driver<'a> {
    Pin(Placed<'a, &'a Pin>),
    Constant(Constant),
}

struct Arc<'a> {
    pip: Placed<'a, &'a PipName>,
    source: NodeId,
    destination: NodeId,
}

struct Route<'a> {
    net: &'a str,
    driver: Driver<'a>,
    sinks: Vec<Placed<'a, &'a Pin>>,
    roots: HashSet<NodeId>,
    arcs: Vec<Arc<'a>>,
}

struct Compiler<'a, 'd> {
    device: &'d Device,
    diagnostics: Vec<Diagnostic>,
    sites: HashMap<&'a str, SiteId>,
    occupancy: Occupancy<'d>,
    routes: Vec<Route<'a>>,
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

impl<'a, 'd> Compiler<'a, 'd> {
    fn report(&mut self, fault: impl Into<Fault>, span: Option<&Span>) {
        self.diagnostics.push(Diagnostic {
            fault: fault.into(),
            span: span.cloned(),
        });
    }

    fn reporting<T>(&mut self, span: Option<&Span>, result: Result<T, DeviceError>) -> Option<T> {
        result.map_err(|error| self.report(error, span)).ok()
    }

    fn place(&mut self, instance: &'a Instance) {
        let span = instance.span.as_ref();
        let Some(site) = self.reporting(span, self.device.site(&instance.site)) else {
            return;
        };
        let actual = self.device.site_type(site);
        if actual != instance.site_type {
            let fault = Fault::WrongSiteType {
                site: instance.site.clone(),
                actual: actual.to_owned(),
                expected: instance.site_type.clone(),
            };
            self.report(fault, span);
        }
        if self.sites.contains_key(instance.name.as_str()) {
            let fault = Fault::PlacedTwice {
                instance: instance.name.clone(),
            };
            self.report(fault, span);
        }
        if let Some(holder) = self.occupancy.sites.get(&site) {
            let fault = Fault::SiteTaken {
                site: instance.site.clone(),
                holder: holder.clone(),
            };
            self.report(fault, span);
        }
        self.sites.insert(&instance.name, site);
        self.occupancy.sites.insert(site, instance.name.clone());
    }

    fn drive(&mut self, node: NodeId, driver: WireDriver, span: Option<&Span>) {
        if let Some(other) = self.occupancy.drivers.get(&node) {
            let fault = Fault::SecondDriver {
                driver: driver.clone(),
                other: other.clone(),
            };
            self.report(fault, span);
        }
        self.occupancy.drivers.entry(node).or_insert(driver);
    }

    fn plain_line(&mut self, line: &Line) -> Line {
        if let Some(feature) = &line.set_feature
            && let Some(Target::Pip(pip)) = self.reporting(None, self.device.resolve(feature))
        {
            let (_, destination) = self.device.endpoints(pip);
            let driver = WireDriver::Feature(feature.feature().to_owned());
            self.drive(self.device.node(destination), driver, None);
        }
        line.clone()
    }

    fn instance_lines(&mut self, instance: &Instance) -> Vec<Line> {
        let mut lines = Vec::new();
        for statement in &instance.statements {
            match statement {
                InstanceStatement::Line(statement) => {
                    lines.push(self.instance_line(&statement.line, instance));
                }
                InstanceStatement::Setting(setting) => {
                    self.report(Fault::UnsupportedVersion, setting.span.as_ref());
                }
                InstanceStatement::Lut(lut) => {
                    self.report(Fault::UnsupportedVersion, lut.span.as_ref());
                }
            }
        }
        lines
    }

    fn instance_line(&mut self, line: &Line, instance: &Instance) -> Line {
        let (Some(feature), Some(&site)) =
            (&line.set_feature, self.sites.get(instance.name.as_str()))
        else {
            return line.clone();
        };
        let placed = self
            .device
            .site_feature(site, feature.feature())
            .map_err(DeviceError::from)
            .map(|name| feature.renamed(name))
            .and_then(|placed| self.device.resolve(&placed).map(|_| placed));
        match self.reporting(instance.span.as_ref(), placed) {
            Some(placed) => Line {
                set_feature: Some(placed),
                ..line.clone()
            },
            None => line.clone(),
        }
    }

    fn pin_node(&mut self, Placed { part: pin, span }: Placed<'_, &Pin>) -> Option<NodeId> {
        let Some(&site) = self.sites.get(pin.instance.as_str()) else {
            let fault = Fault::UnknownInstance {
                name: pin.instance.clone(),
            };
            self.report(fault, span);
            return None;
        };
        let wire = self.reporting(span, self.device.pin(site, &pin.name))?;
        Some(self.device.node(wire))
    }

    fn pip_id(&self, pip: &PipName) -> Result<PipId, DeviceError> {
        let tile = self.device.tile(&pip.tile)?;
        let source = self.device.wire(tile, &pip.source)?;
        let destination = self.device.wire(tile, &pip.destination)?;
        self.device.pip(source, destination)
    }

    fn net(&mut self, net: &'a Net) -> Vec<Line> {
        let mut lines = vec![Line {
            comment: Some(format!(" net {}", net.name)),
            ..Line::default()
        }];
        let mut outpins = Vec::new();
        let mut sinks = Vec::new();
        let mut pips = Vec::new();
        for statement in &net.statements {
            let span = statement.span.as_ref();
            match &statement.kind {
                Some(NetStatementKind::Outpin(part)) => outpins.push(Placed { part, span }),
                Some(NetStatementKind::Inpin(part)) => sinks.push(Placed { part, span }),
                Some(NetStatementKind::Pip(part)) => pips.push(Placed { part, span }),
                Some(NetStatementKind::Route(_)) => self.report(Fault::UnsupportedVersion, span),
                None => {}
            }
        }
        let driver = match (net.constant, outpins.as_slice()) {
            (None, &[pin]) => Driver::Pin(pin),
            (Some(constant), []) => Driver::Constant(constant),
            (constant, outpins) => {
                let fault = Fault::NotOneDriver {
                    net: net.name.clone(),
                    drivers: outpins.len() + usize::from(constant.is_some()),
                };
                self.report(fault, net.span.as_ref());
                return lines;
            }
        };
        let mut roots = HashSet::new();
        let mut arcs = Vec::new();
        if let Driver::Pin(pin) = driver
            && let Some(root) = self.pin_node(pin)
        {
            roots.insert(root);
            let driver = WireDriver::Outpin {
                instance: pin.part.instance.clone(),
                pin: pin.part.name.clone(),
            };
            self.drive(root, driver, pin.span);
        }
        for placed in pips {
            let Placed { part: name, span } = placed;
            let Some(pip) = self.reporting(span, self.pip_id(name)) else {
                continue;
            };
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
                pip: name.clone(),
                net: net.name.clone(),
            };
            self.drive(destination, driver, span);
            if let Some(through) = self.device.site_through(pip)
                && let Some(holder) = self.occupancy.sites.get(&through)
            {
                let fault = Fault::ThroughUsedSite {
                    pip: name.clone(),
                    holder: holder.clone(),
                };
                self.report(fault, span);
            }
            let configuration = self.device.configuration(pip).map_err(DeviceError::from);
            if let Some(features) = self.reporting(span, configuration) {
                lines.extend(features.into_iter().map(Line::from));
            }
        }
        self.routes.push(Route {
            net: &net.name,
            driver,
            sinks,
            roots,
            arcs,
        });
        lines
    }

    fn lines(&mut self, item: &'a Item) -> Vec<Line> {
        match item {
            Item::Line(statement) => vec![self.plain_line(&statement.line)],
            Item::Instance(instance) => self.instance_lines(instance),
            Item::Net(net) => self.net(net),
        }
    }

    fn joining(&self, node: NodeId, driver: Driver<'_>, reached: &HashSet<NodeId>) -> Vec<PipName> {
        let starts = |source| match driver {
            Driver::Constant(constant) => self.device.tie_off(source) == Some(constant),
            Driver::Pin(_) => false,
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
    fn check_routing(&mut self, route: &Route<'a>) {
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
                pip: arc.pip.part.clone(),
                suggestions: self.joining(arc.source, route.driver, &reached),
            };
            self.report(fault, arc.pip.span);
        }
        for &sink in &route.sinks {
            if let Some(node) = self.pin_node(sink)
                && !reached.contains(&node)
                && !driven.contains(&node)
            {
                let fault = Fault::UnreachedSink {
                    net: route.net.to_owned(),
                    instance: sink.part.instance.clone(),
                    pin: sink.part.name.clone(),
                    suggestions: self.joining(node, route.driver, &reached),
                };
                self.report(fault, sink.span);
            }
        }
    }

    fn start(design: &'a Design, device: &'d Device) -> Result<(Self, Vec<Line>), DesignError> {
        if design.version() == Version::V2 {
            let fault = Fault::UnsupportedVersion;
            return Err(DesignError {
                diagnostics: vec![Diagnostic { fault, span: None }],
            });
        }
        if let Some(header) = &design.header
            && !device.parts().contains(&header.part)
        {
            let fault = Fault::WrongPart {
                design: header.part.clone(),
                parts: device.parts().to_vec(),
            };
            return Err(DesignError {
                diagnostics: vec![Diagnostic { fault, span: None }],
            });
        }
        let mut compiler = Self {
            device,
            diagnostics: Vec::new(),
            sites: HashMap::new(),
            occupancy: Occupancy::new(device),
            routes: Vec::new(),
        };
        for item in &design.items {
            if let Item::Instance(instance) = item {
                compiler.place(instance);
            }
        }
        let lines = (design.items.iter())
            .flat_map(|item| compiler.lines(item))
            .collect();
        Ok((compiler, lines))
    }

    fn faults(&mut self) -> Result<(), DesignError> {
        if self.diagnostics.is_empty() {
            return Ok(());
        }
        let mut diagnostics = std::mem::take(&mut self.diagnostics);
        diagnostics.sort_by_key(|diagnostic| diagnostic.line().unwrap_or(0));
        Err(DesignError { diagnostics })
    }
}

/// The FASM of `design`. Fails with every fault: an unknown name, a site used twice,
/// a wire with two drivers or a pin that its net does not reach.
pub fn compile(design: &Design, device: &Device) -> Result<Vec<Line>, DesignError> {
    let (mut compiler, lines) = Compiler::start(design, device)?;
    for route in std::mem::take(&mut compiler.routes) {
        compiler.check_routing(&route);
    }
    compiler.faults()?;
    Ok(lines)
}

/// What `design` uses of `device`. Its nets may be incomplete, but every other fault
/// fails as [`compile`] fails.
pub fn occupy<'d>(design: &Design, device: &'d Device) -> Result<Occupancy<'d>, DesignError> {
    let (mut compiler, _) = Compiler::start(design, device)?;
    compiler.faults()?;
    for route in &compiler.routes {
        if let Driver::Pin(_) = route.driver {
            let root = *route
                .roots
                .iter()
                .next()
                .expect("an outpin without a fault has a node");
            compiler
                .occupancy
                .reached
                .insert(root, reachable(&route.roots, &route.arcs));
        }
    }
    Ok(compiler.occupancy)
}
