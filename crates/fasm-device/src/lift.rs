use crate::{DeviceError, PinDirection, PipKind, Repr, SitePin, Sites, Target, Unsupported};
use fasm::{Constant, Design, Driver, Header, Instance, Item, Line, Net, Pin, Pip};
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
    #[error(transparent)]
    Device(#[from] DeviceError),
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
enum Source<S> {
    Pin(SitePin<S>),
    Constant(Constant),
}

/// PIPs that one driver reaches. `nodes` starts at the driver.
struct Piece<D: Sites> {
    source: Option<Source<D::Site>>,
    nodes: Vec<D::Node>,
    pips: Vec<D::Pip>,
}

struct Lifter<'d, D: Sites> {
    device: &'d D,
    features: HashMap<D::Site, Vec<Line>>,
    plain: Vec<Line>,
    nets: Vec<Net>,
    used: HashSet<D::Site>,
    warnings: Vec<LiftWarning>,
}

impl<D: Sites> Lifter<'_, D> {
    /// Gives a feature to the site that it configures, if one does.
    fn place(&mut self, line: Line) {
        let feature = line.set_feature.as_ref().expect("a line with a feature");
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

    fn ends(&self, pip: D::Pip) -> (D::Node, D::Node) {
        let (source, destination) = self.device.endpoints(pip);
        (self.device.node(source), self.device.node(destination))
    }

    /// The PIPs through sites that `features` switch on. Removes those features.
    fn through_pips(
        &self,
        pips: &[D::Pip],
        features: &mut IndexMap<String, Line>,
    ) -> Result<Vec<D::Pip>, DeviceError> {
        if features.is_empty() {
            return Ok(Vec::new());
        }
        let nodes: HashSet<_> = pips
            .iter()
            .flat_map(|&pip| <[_; 2]>::from(self.ends(pip)))
            .collect();
        let near: BTreeSet<_> = nodes
            .into_iter()
            .flat_map(|node| {
                let mut pips = self.device.uphill(node);
                pips.extend(self.device.downhill(node));
                pips
            })
            .filter(|&pip| self.device.site_through(pip).is_some())
            .collect();
        let mut through = Vec::new();
        for pip in near {
            let needed: HashSet<String> = match self.device.configuration(pip) {
                Ok(features) => features.iter().map(|f| f.feature().to_owned()).collect(),
                Err(Unsupported::UndocumentedPip { name }) => {
                    return Err(Unsupported::UndocumentedPip { name }.into());
                }
                Err(_) => continue,
            };
            if needed.iter().all(|name| features.contains_key(name)) {
                for name in &needed {
                    features.shift_remove(name);
                }
                through.push(pip);
            }
        }
        Ok(through)
    }

    /// The PIP without bits that must drive `node`, if there is one.
    fn only_way_in(&self, node: D::Node) -> Option<D::Pip> {
        let uphill = self.device.uphill(node);
        let kinds: Vec<_> = uphill.iter().map(|&pip| self.device.kind(pip)).collect();
        let defaults: Vec<_> = (0..kinds.len())
            .filter(|&index| kinds[index] == PipKind::Default)
            .collect();
        match (defaults.as_slice(), kinds.as_slice()) {
            ([index], _) => Some(uphill[*index]),
            (_, [PipKind::Always]) => Some(uphill[0]),
            _ => None,
        }
    }

    /// The pin or constant on `node` that drives it, if there is one.
    fn driver(&self, node: D::Node) -> Result<Option<Source<D::Site>>, DeviceError> {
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
    fn completed(&self, pips: Vec<D::Pip>) -> Result<Vec<D::Pip>, DeviceError> {
        let mut driven: HashSet<_> = pips.iter().map(|&pip| self.ends(pip).1).collect();
        let mut pending = pips.clone();
        let mut result = pips;
        while let Some(pip) = pending.pop() {
            let (node, _) = self.ends(pip);
            if driven.contains(&node) || self.driver(node)?.is_some() {
                continue;
            }
            if let Some(way_in) = self.only_way_in(node) {
                driven.insert(node);
                result.push(way_in);
                pending.push(way_in);
            }
        }
        Ok(result)
    }

    /// Splits `pips` into one piece per driver, each in order from its driver.
    fn pieces(&self, pips: &[D::Pip]) -> Result<Vec<Piece<D>>, DeviceError> {
        let mut downhill: IndexMap<D::Node, Vec<D::Pip>> = IndexMap::new();
        let mut driven = HashSet::new();
        for &pip in pips {
            let (source, destination) = self.ends(pip);
            downhill.entry(source).or_default().push(pip);
            driven.insert(destination);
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
                    pending.push(self.ends(pip).1);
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

    fn pin(&mut self, pin: &SitePin<D::Site>) -> Pin {
        self.used.insert(pin.site);
        Pin {
            instance: self.device.site_name(pin.site).to_owned(),
            name: pin.name.clone(),
            span: None,
        }
    }

    fn label(&self, source: &Source<D::Site>) -> String {
        match source {
            Source::Constant(constant) => constant.keyword().to_owned(),
            Source::Pin(pin) => format!("{}.{}", self.device.site_name(pin.site), pin.name),
        }
    }

    /// Lifts one routing group to a net for each of its drivers.
    fn net(&mut self, name: &str, lines: Vec<Line>) -> Result<(), DeviceError> {
        let mut pips = Vec::new();
        let mut others = IndexMap::new();
        for line in lines {
            let feature = line.set_feature.as_ref().expect("a line with a feature");
            match self.device.resolve(feature)? {
                Target::TileFeature { .. } => {
                    others.insert(feature.feature().to_owned(), line);
                }
                Target::Pip(pip) => pips.push(pip),
            }
        }
        let through_pips = self.through_pips(&pips, &mut others)?;
        pips.extend(through_pips);
        for line in others.into_values() {
            self.place(line);
        }
        let through: HashSet<_> = pips
            .iter()
            .map(|&pip| self.device.site_through(pip))
            .collect();
        let mut groups: IndexMap<Source<D::Site>, Vec<Piece<D>>> = IndexMap::new();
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
        let single = groups.len() == 1;
        for (source, group) in groups {
            let mut sinks = Vec::new();
            for piece in &group {
                for &node in &piece.nodes {
                    for pin in self.device.pins(node) {
                        if pin.direction == PinDirection::Input
                            && !through.contains(&Some(pin.site))
                        {
                            sinks.push(self.pin(&pin));
                        }
                    }
                }
            }
            let net_name = if single {
                name.to_owned()
            } else {
                format!("{name}@{}", self.label(&source))
            };
            let driver = match &source {
                Source::Constant(constant) => Driver::Constant(*constant),
                Source::Pin(pin) => Driver::Pin(self.pin(pin)),
            };
            let pips = (group.iter())
                .flat_map(|piece| &piece.pips)
                .map(|&pip| Pip {
                    name: self.device.pip_name(pip),
                    span: None,
                })
                .collect();
            self.nets.push(Net {
                name: net_name,
                driver,
                sinks,
                pips,
                span: None,
            });
        }
        Ok(())
    }
}

fn design_part<D: Sites>(device: &D, part: Option<&str>) -> Result<String, LiftError> {
    let parts = device.parts();
    match (part, parts) {
        (Some(part), _) if parts.iter().any(|served| served == part) => Ok(part.to_owned()),
        (Some(part), _) => Err(LiftError::UnknownPart {
            part: part.to_owned(),
            parts: parts.to_vec(),
        }),
        (None, [only]) => Ok(only.clone()),
        (None, _) => Err(LiftError::PartNotGiven {
            parts: parts.to_vec(),
        }),
    }
}

/// The FASM++ design `name` that compiles to the bits of `lines`.
///
/// nextpnr's `# routing for net` comments name the nets. A net that passes through a
/// LUT becomes one net per driver, called `net@site.pin`. `part` may be `None` only if
/// the device serves one part.
pub fn lift<D: Sites>(
    lines: &[Line],
    device: &D,
    name: &str,
    part: Option<&str>,
) -> Result<Lifted, LiftError> {
    let part = design_part(device, part)?;
    let mut lifter = Lifter {
        device,
        features: HashMap::new(),
        plain: Vec::new(),
        nets: Vec::new(),
        used: HashSet::new(),
        warnings: Vec::new(),
    };
    let mut groups: Vec<(&str, Vec<Line>)> = Vec::new();
    for line in lines {
        let net = line
            .comment
            .as_deref()
            .and_then(|c| c.strip_prefix(NET_COMMENT));
        match (net, &line.set_feature, groups.last_mut()) {
            (Some(net), _, _) => groups.push((net, Vec::new())),
            (None, Some(_), Some((_, group))) => group.push(line.clone()),
            (None, Some(_), None) => lifter.place(line.clone()),
            (None, None, _) => {}
        }
    }
    if groups.is_empty() {
        return Err(LiftError::NoNets);
    }
    for (net, lines) in groups {
        lifter.net(net, lines)?;
    }
    let sites: BTreeSet<_> = (lifter.used.iter())
        .chain(lifter.features.keys())
        .copied()
        .collect();
    let mut items: Vec<Item> = (sites.into_iter())
        .map(|site| {
            let name = device.site_name(site).to_owned();
            Item::Instance(Instance {
                site_type: device.site_type(site).to_owned(),
                site: name.clone(),
                name,
                lines: lifter.features.remove(&site).unwrap_or_default(),
                span: None,
            })
        })
        .collect();
    items.extend(lifter.plain.into_iter().map(Item::Line));
    items.extend(lifter.nets.into_iter().map(Item::Net));
    Ok(Lifted {
        design: Design {
            header: Some(Header {
                name: name.to_owned(),
                part,
            }),
            items,
        },
        warnings: lifter.warnings,
    })
}
