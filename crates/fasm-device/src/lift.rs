use crate::compile::PART_ANNOTATION;
use crate::repr::Repr;
use crate::{
    DesignError, Device, DeviceError, NodeId, PinDirection, PipId, SiteId, SitePin, Target,
    Unsupported, upgrade,
};
use fasm::{
    Annotation, Constant, Design, Header, Instance, InstanceStatement, Item, Line, Net,
    NetStatement, NetStatementKind, Pin, SetFeature, Version,
};
use indexmap::IndexMap;
use std::collections::{BTreeSet, HashMap, HashSet};
use thiserror::Error;

const NET_COMMENT: &str = " routing for net ";

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LiftError {
    #[error("no '#{NET_COMMENT}' comment names a net. Pass FASM that nextpnr wrote")]
    NoNets,
    #[error("the device serves {}. Pass one of them as the part", .parts.join(", "))]
    PartNotGiven { parts: Vec<String> },
    #[error("the device has no part {}. It serves {}", Repr(.part), .parts.join(", "))]
    UnknownPart { part: String, parts: Vec<String> },
    #[error(
        "the FASM is for part {}, not {}. Pass the part of the FASM, or leave it out",
        Repr(.stamped),
        Repr(.wanted)
    )]
    WrongPart { stamped: String, wanted: String },
    #[error(transparent)]
    Device(#[from] DeviceError),
    #[error("the lifted design does not compile. Lift it to version 1 to see it.\n{0}")]
    Design(#[from] DesignError),
}

/// A part of the input that the design leaves as plain FASM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiftWarning {
    /// PIPs of a net that no pin or tie-off drives.
    NoDriver { net: String, pips: usize },
}

/// A lifted design and what it could not express as nets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lifted {
    pub design: Design,
    pub warnings: Vec<LiftWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Source {
    Pin(SitePin),
    Constant(Constant),
}

/// PIPs that one driver reaches. `nodes` starts at the driver.
struct Piece {
    source: Option<Source>,
    nodes: Vec<NodeId>,
    pips: Vec<PipId>,
}

struct Lifter<'d> {
    device: &'d Device,
    features: HashMap<SiteId, Vec<Line>>,
    plain: Vec<Line>,
    nets: Vec<Net>,
    used: HashSet<SiteId>,
    warnings: Vec<LiftWarning>,
}

impl Lifter<'_> {
    /// Gives a feature to the site that it configures, if one does.
    fn place(&mut self, line: Line) {
        let feature = set_feature(&line);
        match self.device.find_site_feature(feature.feature()) {
            None => self.plain.push(line),
            Some(found) => {
                let placed = Line {
                    set_feature: Some(feature.renamed(found.name)),
                    ..line
                };
                self.features.entry(found.site).or_default().push(placed);
            }
        }
    }

    /// The PIPs through sites that `lines` switch on. Removes those lines.
    fn through_pips(
        &self,
        pips: &[PipId],
        lines: &mut Vec<Line>,
    ) -> Result<Vec<PipId>, DeviceError> {
        if lines.is_empty() {
            return Ok(Vec::new());
        }
        let device = self.device;
        let mut features: HashSet<_> = lines
            .iter()
            .map(|line| set_feature(line).feature().to_owned())
            .collect();
        let nodes: HashSet<_> = pips
            .iter()
            .flat_map(|&pip| [device.source_node(pip), device.destination_node(pip)])
            .collect();
        let near: BTreeSet<_> = nodes
            .into_iter()
            .flat_map(|node| {
                let mut pips = device.uphill(node);
                pips.extend(device.downhill(node));
                pips
            })
            .filter(|&pip| device.site_through(pip).is_some())
            .collect();
        let mut through = Vec::new();
        for pip in near {
            let needed: HashSet<String> = match device.configuration(pip) {
                Ok(features) => features.iter().map(|f| f.feature().to_owned()).collect(),
                Err(undocumented @ Unsupported::UndocumentedPip { .. }) => {
                    return Err(undocumented.into());
                }
                Err(_) => continue,
            };
            if needed.is_subset(&features) {
                features.retain(|name| !needed.contains(name));
                lines.retain(|line| !needed.contains(set_feature(line).feature()));
                through.push(pip);
            }
        }
        Ok(through)
    }

    /// The pin or constant on `node` that drives it, if there is one.
    fn driver(&self, node: NodeId) -> Result<Option<Source>, DeviceError> {
        let mut outputs = (self.device.pins(node).into_iter())
            .filter(|pin| pin.direction == PinDirection::Output);
        let (Some(pin), None) = (outputs.next(), outputs.next()) else {
            return Ok(None);
        };
        let wire = self.device.pin(pin.site, &pin.name)?;
        Ok(Some(match self.device.tie_off(wire) {
            Some(constant) => Source::Constant(constant),
            None => Source::Pin(pin),
        }))
    }

    /// `pips`, and the PIPs without bits between them and their drivers. nextpnr
    /// leaves such PIPs out where a net starts.
    fn completed(&self, pips: Vec<PipId>) -> Result<Vec<PipId>, DeviceError> {
        let mut driven: HashSet<_> = (pips.iter())
            .map(|&pip| self.device.destination_node(pip))
            .collect();
        let mut pending = pips.clone();
        let mut result = pips;
        while let Some(pip) = pending.pop() {
            let node = self.device.source_node(pip);
            if driven.contains(&node) || self.driver(node)?.is_some() {
                continue;
            }
            if let Some(way_in) = self.device.only_way_in(node) {
                driven.insert(node);
                result.push(way_in);
                pending.push(way_in);
            }
        }
        Ok(result)
    }

    /// Splits `pips` into one piece per driver, each in order from its driver.
    fn pieces(&self, pips: &[PipId]) -> Result<Vec<Piece>, DeviceError> {
        let mut downhill: IndexMap<NodeId, Vec<PipId>> = IndexMap::new();
        let mut driven = HashSet::new();
        for &pip in pips {
            let source = self.device.source_node(pip);
            downhill.entry(source).or_default().push(pip);
            driven.insert(self.device.destination_node(pip));
        }
        let roots: Vec<_> = (downhill.keys().copied())
            .filter(|node| !driven.contains(node))
            .collect();
        let mut pieces = Vec::new();
        for root in roots {
            let (mut nodes, mut reached, mut pending) = (Vec::new(), Vec::new(), vec![root]);
            while let Some(node) = pending.pop() {
                nodes.push(node);
                for pip in downhill.shift_remove(&node).into_iter().flatten().rev() {
                    pending.push(self.device.destination_node(pip));
                    reached.push(pip);
                }
            }
            pieces.push(Piece {
                source: self.driver(root)?,
                nodes,
                pips: reached,
            });
        }
        let loops: Vec<_> = downhill.into_values().flatten().collect();
        if !loops.is_empty() {
            pieces.push(Piece {
                source: None,
                nodes: Vec::new(),
                pips: loops,
            });
        }
        Ok(pieces)
    }

    fn pin(&mut self, pin: &SitePin) -> Pin {
        self.used.insert(pin.site);
        Pin {
            instance: self.device.site_name(pin.site).to_owned(),
            name: pin.name.clone(),
        }
    }

    fn label(&self, source: &Source) -> String {
        match source {
            Source::Constant(constant) => constant.keyword().to_owned(),
            Source::Pin(pin) => format!("{}.{}", self.device.site_name(pin.site), pin.name),
        }
    }

    /// Lifts one routing group to a net for each of its drivers.
    fn net(&mut self, name: &str, lines: Vec<Line>) -> Result<(), DeviceError> {
        let mut pips = Vec::new();
        let mut others = Vec::new();
        for line in lines {
            let feature = set_feature(&line);
            match self.device.resolve(feature)? {
                Target::TileFeature { .. } => others.push(line),
                Target::Pip(pip) => pips.push(pip),
            }
        }
        let through_pips = self.through_pips(&pips, &mut others)?;
        pips.extend(through_pips);
        for line in others {
            self.place(line);
        }
        let through: HashSet<_> = pips
            .iter()
            .filter_map(|&pip| self.device.site_through(pip))
            .collect();
        let mut groups: IndexMap<Source, Vec<Piece>> = IndexMap::new();
        for piece in self.pieces(&self.completed(pips)?)? {
            match piece.source.clone() {
                None => {
                    self.warnings.push(LiftWarning::NoDriver {
                        net: name.to_owned(),
                        pips: piece.pips.len(),
                    });
                    for &pip in &piece.pips {
                        let configuration =
                            self.device.configuration(pip).map_err(DeviceError::from)?;
                        self.plain.extend(configuration.into_iter().map(Line::from));
                    }
                }
                Some(source) => groups.entry(source).or_default().push(piece),
            }
        }
        let is_only = groups.len() == 1;
        for (source, pieces) in groups {
            let name = match is_only {
                true => name.to_owned(),
                false => format!("{name}@{}", self.label(&source)),
            };
            let net = self.driven_net(name, &source, &pieces, &through);
            self.nets.push(net);
        }
        Ok(())
    }

    /// The net that `source` drives. Its sinks are the inputs on the nodes of `pieces`, except
    /// those of the sites in `through`.
    fn driven_net(
        &mut self,
        name: String,
        source: &Source,
        pieces: &[Piece],
        through: &HashSet<SiteId>,
    ) -> Net {
        let device = self.device;
        let is_sink =
            |pin: &SitePin| pin.direction == PinDirection::Input && !through.contains(&pin.site);
        let sinks: Vec<_> = (pieces.iter().flat_map(|piece| &piece.nodes))
            .flat_map(|&node| device.pins(node))
            .filter(is_sink)
            .map(|pin| self.pin(&pin))
            .collect();
        let (constant, outpin) = match source {
            Source::Constant(constant) => (Some(*constant), None),
            Source::Pin(pin) => (None, Some(self.pin(pin))),
        };
        let pips = (pieces.iter().flat_map(|piece| &piece.pips))
            .map(|&pip| NetStatementKind::Pip(device.pip_name(pip)));
        let statements = (outpin.into_iter().map(NetStatementKind::Outpin))
            .chain(sinks.into_iter().map(NetStatementKind::Inpin))
            .chain(pips)
            .map(|kind| NetStatement {
                kind: Some(kind),
                comment: None,
                span: None,
            });
        Net {
            name,
            constant,
            comment: None,
            statements: statements.collect(),
            closing_comment: None,
            span: None,
        }
    }

    /// The instance on `site`. It takes the features of the site.
    fn instance(&mut self, site: SiteId) -> Instance {
        let lines = self.features.remove(&site).unwrap_or_default();
        let name = self.device.site_name(site).to_owned();
        Instance {
            kind: self.device.site_type(site).to_owned(),
            site: name.clone(),
            name,
            comment: None,
            statements: (lines.into_iter())
                .map(|line| InstanceStatement::Line(line.into()))
                .collect(),
            closing_comment: None,
            span: None,
        }
    }
}

fn set_feature(line: &Line) -> &SetFeature {
    line.set_feature.as_ref().expect("a line with a feature")
}

/// The net that a comment of nextpnr on `line` names.
fn net_name(line: &Line) -> Option<&str> {
    line.comment.as_deref()?.strip_prefix(NET_COMMENT)
}

/// The part that each annotation line `{ part = "..." }` names, as [`compile`](crate::compile)
/// writes it.
fn part_stamps(lines: &[Line]) -> impl Iterator<Item = String> {
    (lines.iter())
        .filter(|line| line.set_feature.is_none())
        .flat_map(|line| &line.annotations)
        .filter(|annotation| annotation.name() == PART_ANNOTATION)
        .map(Annotation::text)
}

fn design_part(
    device: &Device,
    lines: &[Line],
    mut part: Option<String>,
) -> Result<String, LiftError> {
    for stamped in part_stamps(lines) {
        if let Some(wanted) = part.filter(|part| *part != stamped) {
            return Err(LiftError::WrongPart { stamped, wanted });
        }
        part = Some(stamped);
    }
    let parts = device.parts();
    match (part, parts) {
        (Some(part), _) if parts.contains(&part) => Ok(part),
        (Some(part), _) => Err(LiftError::UnknownPart {
            part,
            parts: parts.to_vec(),
        }),
        (None, [only]) => Ok(only.clone()),
        (None, _) => Err(LiftError::PartNotGiven {
            parts: parts.to_vec(),
        }),
    }
}

/// The FASM++ design `name` of `version` that compiles to the bits of `lines`. Version 2 is
/// the [`upgrade`] of version 1.
///
/// nextpnr's `# routing for net` comments name the nets. A net that passes through a
/// LUT becomes one net per driver, called `net@site.pin`. `part` may be `None` if the FASM
/// has the annotation `part`, as [`compile`](crate::compile) writes it for version 2, or if the
/// device serves one part.
pub fn lift(
    lines: &[Line],
    device: &Device,
    name: &str,
    part: Option<&str>,
    version: Version,
) -> Result<Lifted, LiftError> {
    let part = design_part(device, lines, part.map(str::to_owned))?;
    let mut lifter = Lifter {
        device,
        features: HashMap::new(),
        plain: Vec::new(),
        nets: Vec::new(),
        used: HashSet::new(),
        warnings: Vec::new(),
    };
    if !lines.iter().any(|line| net_name(line).is_some()) {
        return Err(LiftError::NoNets);
    }
    let is_feature = |line: &&Line| line.set_feature.is_some() && net_name(line).is_none();
    for group in lines.chunk_by(|_, next| net_name(next).is_none()) {
        let features = group.iter().filter(is_feature).cloned();
        match net_name(&group[0]) {
            None => features.for_each(|line| lifter.place(line)),
            Some(net) => lifter.net(net, features.collect())?,
        }
    }
    let sites: BTreeSet<_> = (lifter.used.iter())
        .chain(lifter.features.keys())
        .copied()
        .collect();
    let mut items: Vec<Item> = (sites.into_iter())
        .map(|site| Item::Instance(lifter.instance(site)))
        .collect();
    items.extend((lifter.plain.into_iter()).map(|line| Item::Line(line.into())));
    items.extend(lifter.nets.into_iter().map(Item::Net));
    let design = Design {
        header: Some(Header {
            version: Version::V1,
            name: name.to_owned(),
            part,
            version_comment: None,
            design_comment: None,
            span: None,
        }),
        items,
        ..Design::default()
    };
    Ok(Lifted {
        design: match version {
            Version::V1 => design,
            Version::V2 => upgrade(&design, device)?,
        },
        warnings: lifter.warnings,
    })
}
